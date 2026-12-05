//! The New Project dialog.

use anyhow::Result;
use futures::StreamExt as _;
use gleipnir_core::{PackageToolchain, ToolchainEvent, Toolchains};
use gleipnir_packages::dirs::expand_home;
use gleipnir_packages::env::{Env, user_env};
use gleipnir_packages::sdk::{Sdk, SdkSource};
use gleipnir_packages::sdk_install::{self, SdkRelease};
use gleipnir_packages::templates::{
    self, OptionKind, OptionValue, Options, ProjectRequest, Template, check_target,
};
use gleipnir_ui::{ContextMenu, MenuDismissed, TextInput, TextInputEvent, Theme};
use gleipnir_workspace::{ModalView, open_project_window};
use gpui::{
    AnyElement, App, ClickEvent, Context, DismissEvent, Entity, EventEmitter, FocusHandle,
    Focusable, PathPromptOptions, Pixels, Point, SharedString, Subscription, Window, actions,
    anchored, deferred, div, prelude::*, px,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

actions!(new_project, [Create, Cancel, FocusNext, FocusPrevious]);

/// Lists the SDK versions there are to download. Swappable, so tests needn't use the network.
pub type ReleaseLister = Arc<dyn Fn(&str) -> Result<Vec<SdkRelease>> + Send + Sync>;
/// Downloads and installs an SDK, returning its root.
pub type SdkInstaller =
    Arc<dyn Fn(&str, &SdkRelease, &dyn Fn(&str)) -> Result<PathBuf> + Send + Sync>;
/// Opens what was created.
pub type ProjectOpener = Rc<dyn Fn(Opened, &mut App)>;

/// A project that was just created, to open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opened {
    pub root: PathBuf,
    /// The SDK chosen for it, by kind, which the new window uses rather than its own default.
    pub sdk: Option<(String, PathBuf)>,
    /// What didn't work but didn't stop it, like `npm install` offline.
    pub warnings: Vec<String>,
}

/// Opens a created project in a window of its own, with the SDK it was created with.
pub fn open_created(opened: Opened, cx: &mut App) {
    let window = open_project_window(Some(opened.root), true, cx);
    window
        .update(cx, |workspace, _, cx| {
            if let Some((kind, root)) = opened.sdk {
                workspace
                    .toolchains()
                    .update(cx, |t, cx| t.choose_sdk(&kind, root, cx));
            }
            if !opened.warnings.is_empty() {
                workspace.show_error(opened.warnings.join(" "), cx);
            }
        })
        .ok();
}

/// An SDK download under way, from asking which versions there are to it being installed.
enum Download {
    Listing { kind: String },
    Installing { kind: String, progress: String },
}

impl Download {
    fn kind(&self) -> &str {
        match self {
            Self::Listing { kind } | Self::Installing { kind, .. } => kind,
        }
    }
}

pub struct NewProjectView {
    focus_handle: FocusHandle,
    toolchains: Entity<Toolchains>,
    templates: Vec<Template>,
    selected: usize,
    name: Entity<TextInput>,
    location: Entity<TextInput>,
    /// Each kind's options, kept while switching between kinds.
    options: BTreeMap<&'static str, Options>,
    /// The SDK chosen here, by kind. Without one, the window's own choice is offered.
    sdk_choices: BTreeMap<String, PathBuf>,
    git: bool,
    download: Option<Download>,
    /// What went wrong with the last SDK download or folder added, by kind.
    sdk_problem: Option<(String, SharedString)>,
    /// What creating is doing, while it is.
    creating: Option<SharedString>,
    /// Why the last attempt to create failed.
    error: Option<SharedString>,
    menu: Option<(Entity<ContextMenu>, Point<Pixels>, Subscription)>,
    /// Where the SDK chooser was clicked, for showing the versions to download there too.
    sdk_menu_position: Point<Pixels>,
    /// The environment tools run in. The user's shell environment if not set.
    env: Option<Env>,
    lister: ReleaseLister,
    installer: SdkInstaller,
    opener: ProjectOpener,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<DismissEvent> for NewProjectView {}
impl ModalView for NewProjectView {}

/// Opening the dialog puts the cursor in the name, as IntelliJ does.
impl Focusable for NewProjectView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.name.read(cx).focus_handle(cx)
    }
}

/// Where new projects go when there's nothing better: `~/dev` if there is one, else home.
pub(crate) fn default_location(beside: Option<&Path>) -> PathBuf {
    if let Some(folder) = beside {
        return folder.to_path_buf();
    }
    let dev = expand_home("~/dev");
    if dev.is_dir() { dev } else { expand_home("~") }
}

/// `untitled`, or `untitled1` and so on if that's taken, as IntelliJ names new projects.
fn default_name(location: &Path) -> String {
    (0..)
        .map(|n| match n {
            0 => "untitled".to_string(),
            n => format!("untitled{n}"),
        })
        .find(|name| !location.join(name).exists())
        .expect("some name is free")
}

/// A path as people write it, with `~` for home.
fn shown_path(path: &Path) -> String {
    let home = expand_home("~");
    match path.strip_prefix(&home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

impl NewProjectView {
    pub fn new(
        toolchains: Entity<Toolchains>,
        location: PathBuf,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| {
            let mut input = TextInput::new("Project name", cx);
            input.set_text(&default_name(&location), cx);
            input
        });
        let location_input = cx.new(|cx| {
            let mut input = TextInput::new("Folder the project goes in", cx);
            input.set_text(&shown_path(&location), cx);
            input
        });
        let subscriptions = vec![
            cx.subscribe(&name, |this, _, _: &TextInputEvent, cx| this.edited(cx)),
            cx.subscribe(&location_input, |this, _, _: &TextInputEvent, cx| {
                this.edited(cx)
            }),
            cx.subscribe(&toolchains, |_, _, _: &ToolchainEvent, cx| cx.notify()),
        ];
        let templates = templates::templates();
        let options = templates
            .iter()
            .map(|t| (t.id, t.default_options()))
            .collect();
        Self {
            focus_handle: cx.focus_handle(),
            toolchains,
            templates,
            selected: 0,
            name,
            location: location_input,
            options,
            sdk_choices: BTreeMap::new(),
            git: false,
            download: None,
            sdk_problem: None,
            creating: None,
            error: None,
            menu: None,
            sdk_menu_position: Point::default(),
            env: None,
            lister: Arc::new(sdk_install::available_releases),
            installer: Arc::new(sdk_install::install_sdk),
            opener: Rc::new(open_created),
            _subscriptions: subscriptions,
        }
    }

    pub fn set_env(&mut self, env: Env) {
        self.env = Some(env);
    }

    pub fn set_lister(&mut self, lister: ReleaseLister) {
        self.lister = lister;
    }

    pub fn set_installer(&mut self, installer: SdkInstaller) {
        self.installer = installer;
    }

    pub fn set_opener(&mut self, opener: ProjectOpener) {
        self.opener = opener;
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        cx.notify();
    }

    pub fn template(&self) -> &Template {
        &self.templates[self.selected]
    }

    pub fn select_template(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(index) = self.templates.iter().position(|t| t.id == id) {
            self.selected = index;
            self.error = None;
            cx.notify();
        }
    }

    pub fn set_name(&mut self, name: &str, cx: &mut Context<Self>) {
        self.name.update(cx, |input, cx| input.set_text(name, cx));
    }

    pub fn set_location(&mut self, location: &str, cx: &mut Context<Self>) {
        self.location
            .update(cx, |input, cx| input.set_text(location, cx));
    }

    pub fn name_input(&self) -> &Entity<TextInput> {
        &self.name
    }

    pub fn location_input(&self) -> &Entity<TextInput> {
        &self.location
    }

    fn name_text(&self, cx: &App) -> String {
        self.name.read(cx).text()
    }

    /// The folder the project goes in, as typed, with `~` expanded.
    fn location_path(&self, cx: &App) -> PathBuf {
        expand_home(self.location.read(cx).text().trim())
    }

    /// Where the project will be.
    pub fn target(&self, cx: &App) -> PathBuf {
        self.location_path(cx).join(self.name_text(cx))
    }

    /// The current kind's options.
    pub fn options(&self) -> &Options {
        &self.options[self.template().id]
    }

    pub fn set_option(&mut self, id: &str, value: OptionValue, cx: &mut Context<Self>) {
        let template = self.template().id;
        if let Some(options) = self.options.get_mut(template) {
            options.insert(id.to_string(), value);
        }
        cx.notify();
    }

    pub fn git(&self) -> bool {
        self.git
    }

    pub fn set_git(&mut self, on: bool, cx: &mut Context<Self>) {
        self.git = on;
        cx.notify();
    }

    /// The language's SDKs, as the window found them, if the kind of project has one.
    fn toolchain<'a>(&self, cx: &'a App) -> Option<&'a PackageToolchain> {
        let package = self.template().package_id?;
        self.toolchains.read(cx).package(package)
    }

    /// The SDKs there are to choose from for the current kind of project.
    pub fn sdk_candidates(&self, cx: &App) -> Vec<Sdk> {
        self.toolchain(cx)
            .map(|t| t.candidates.clone())
            .unwrap_or_default()
    }

    /// The SDK the project will be created with: the one chosen here, or else the window's.
    pub fn chosen_sdk(&self, cx: &App) -> Option<Sdk> {
        let kind = self.template().sdk_kind?;
        let toolchain = self.toolchain(cx)?;
        self.sdk_choices
            .get(kind)
            .and_then(|root| toolchain.candidates.iter().find(|c| &c.root == root))
            .or(toolchain.chosen.as_ref())
            .cloned()
    }

    pub fn choose_sdk(&mut self, kind: &str, root: PathBuf, cx: &mut Context<Self>) {
        self.sdk_choices.insert(kind.to_string(), root);
        self.sdk_problem = None;
        cx.notify();
    }

    pub fn is_downloading(&self) -> bool {
        self.download.is_some()
    }

    pub fn is_creating(&self) -> bool {
        self.creating.is_some()
    }

    /// What the open menu offers, for tests and the driver. Empty when no menu is open.
    pub fn menu_labels(&self, cx: &App) -> Vec<String> {
        self.menu
            .as_ref()
            .map(|(menu, _, _)| menu.read(cx).labels())
            .unwrap_or_default()
    }

    /// What went wrong with the last SDK download or added folder.
    pub fn sdk_problem(&self) -> Option<&str> {
        self.sdk_problem.as_ref().map(|(_, p)| p.as_ref())
    }

    /// Why the project can't be created as things are, which is shown in place of the Create
    /// button's action.
    pub fn problem(&self, cx: &App) -> Option<String> {
        let template = self.template();
        if let Err(problem) = template.check_name(&self.name_text(cx)) {
            return Some(problem);
        }
        let location = self.location.read(cx).text();
        if location.trim().is_empty() {
            return Some("Choose where the project goes".into());
        }
        if !self.location_path(cx).is_absolute() {
            return Some("The location has to be a full path, like ~/dev".into());
        }
        if let Err(problem) = check_target(&self.target(cx)) {
            return Some(problem);
        }
        let kind = template.sdk_kind?;
        if self.download.as_ref().is_some_and(|d| d.kind() == kind) {
            return Some("Wait for the SDK download to finish".into());
        }
        let toolchains = self.toolchains.read(cx);
        if toolchains.is_detecting() && toolchains.packages().is_empty() {
            return Some("Looking for SDKs…".into());
        }
        if self.chosen_sdk(cx).is_none() {
            let name = self
                .toolchain(cx)
                .and_then(|t| t.sdk_name.clone())
                .unwrap_or_else(|| format!("{kind} SDK"));
            return Some(if sdk_install::can_install(kind) {
                format!("Choose a {name}, or download one")
            } else {
                format!("Choose a {name}")
            });
        }
        None
    }

    /// Creates the project off the UI thread, then opens it and closes the dialog. If something's
    /// missing, says what instead.
    pub fn create(&mut self, cx: &mut Context<Self>) {
        if self.creating.is_some() {
            return;
        }
        if let Some(problem) = self.problem(cx) {
            self.error = Some(problem.into());
            cx.notify();
            return;
        }
        let template = self.template().clone();
        let sdk = self.chosen_sdk(cx);
        let request = ProjectRequest {
            options: self.options().clone(),
            name: self.name_text(cx),
            location: self.location_path(cx),
            sdk: sdk.clone(),
            git: self.git,
            env: self.env.clone().unwrap_or_default(),
            template,
        };
        let fixed_env = self.env.is_some();
        let sdk = sdk.map(|s| (s.kind, s.root));
        self.creating = Some("Creating the project…".into());
        self.error = None;
        cx.notify();
        let (sender, mut messages) = futures::channel::mpsc::unbounded::<String>();
        let work = cx.background_spawn(async move {
            let mut request = request;
            if !fixed_env {
                request.env = user_env();
            }
            templates::generate(&request, &|message| {
                sender.unbounded_send(message.to_string()).ok();
            })
        });
        cx.spawn(async move |this, cx| {
            while let Some(message) = messages.next().await {
                this.update(cx, |this, cx| {
                    this.creating = Some(message.into());
                    cx.notify();
                })
                .ok();
            }
            let result = work.await;
            let opener = this.update(cx, |this, cx| match result {
                Ok(created) => {
                    cx.emit(DismissEvent);
                    Some((this.opener.clone(), created))
                }
                Err(error) => {
                    this.creating = None;
                    this.error = Some(format!("{error:#}").into());
                    cx.notify();
                    None
                }
            });
            if let Ok(Some((opener, created))) = opener {
                cx.update(|cx| {
                    opener(
                        Opened {
                            root: created.root,
                            sdk,
                            warnings: created.warnings,
                        },
                        cx,
                    )
                });
            }
        })
        .detach();
    }

    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = prompt.await else {
                return;
            };
            if let Some(folder) = paths.into_iter().next() {
                this.update(cx, |this, cx| this.set_location(&shown_path(&folder), cx))
                    .ok();
            }
        })
        .detach();
    }

    fn focus_field(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let fields = [&self.name, &self.location];
        let focused = fields
            .iter()
            .position(|f| f.read(cx).focus_handle(cx).is_focused(window));
        let next = match (focused, forward) {
            (Some(i), true) => (i + 1) % fields.len(),
            (Some(i), false) => (i + fields.len() - 1) % fields.len(),
            (None, _) => 0,
        };
        fields[next].read(cx).focus_handle(cx).focus(window, cx);
    }

    // SDKs.

    fn open_sdk_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(kind) = self.template().sdk_kind.map(String::from) else {
            return;
        };
        self.sdk_menu_position = position;
        let view = cx.weak_entity();
        let candidates = self.sdk_candidates(cx);
        let downloading = self.download.is_some();
        let menu = cx.new(|cx| {
            let mut menu = ContextMenu::new(cx);
            for sdk in candidates {
                let (view, kind, root) = (view.clone(), kind.clone(), sdk.root.clone());
                menu = menu.item(
                    sdk_label(&sdk),
                    Some(source_hint(&sdk).into()),
                    move |_, cx| {
                        view.update(cx, |this, cx| this.choose_sdk(&kind, root.clone(), cx))
                            .ok();
                    },
                );
            }
            menu = menu.separator();
            if sdk_install::can_install(&kind) && !downloading {
                let (view, kind) = (view.clone(), kind.clone());
                menu = menu.item("Download…", None, move |window, cx| {
                    view.update(cx, |this, cx| this.list_releases(kind.clone(), window, cx))
                        .ok();
                });
            }
            menu.item("Add SDK from disk…", None, move |window, cx| {
                view.update(cx, |this, cx| this.add_from_disk(kind.clone(), window, cx))
                    .ok();
            })
        });
        self.show_menu(menu, position, window, cx);
    }

    fn show_menu(
        &mut self,
        menu: Entity<ContextMenu>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&menu.read(cx).focus_handle(cx), cx);
        let subscription =
            cx.subscribe_in(&menu, window, |this, _, _: &MenuDismissed, window, cx| {
                this.menu = None;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            });
        self.menu = Some((menu, position, subscription));
        cx.notify();
    }

    /// Asks which versions there are to download, then offers them where the SDK chooser is.
    pub fn list_releases(&mut self, kind: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.download.is_some() {
            return;
        }
        self.download = Some(Download::Listing { kind: kind.clone() });
        self.sdk_problem = None;
        cx.notify();
        let lister = self.lister.clone();
        let work = cx.background_spawn({
            let kind = kind.clone();
            async move { lister(&kind) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            this.update_in(cx, |this, window, cx| {
                this.download = None;
                match result {
                    Ok(releases) => this.offer_releases(releases, window, cx),
                    Err(error) => {
                        this.sdk_problem = Some((
                            kind,
                            format!("Couldn't list the downloads: {error:#}").into(),
                        ));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn offer_releases(
        &mut self,
        releases: Vec<SdkRelease>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.weak_entity();
        let menu = cx.new(|cx| {
            releases
                .into_iter()
                .fold(ContextMenu::new(cx), |menu, release| {
                    let view = view.clone();
                    menu.item(release.label.clone(), None, move |_, cx| {
                        view.update(cx, |this, cx| this.download(release.clone(), cx))
                            .ok();
                    })
                })
        });
        self.show_menu(menu, self.sdk_menu_position, window, cx);
    }

    /// Downloads and installs an SDK in the background, then adds it for every project and
    /// chooses it here. It's added even if the dialog has been closed meanwhile.
    pub fn download(&mut self, release: SdkRelease, cx: &mut Context<Self>) {
        if self.download.is_some() {
            return;
        }
        let kind = release.kind.clone();
        self.download = Some(Download::Installing {
            kind: kind.clone(),
            progress: format!("Getting {}…", release.label),
        });
        self.sdk_problem = None;
        cx.notify();
        let installer = self.installer.clone();
        let toolchains = self.toolchains.clone();
        let (sender, mut messages) = futures::channel::mpsc::unbounded::<String>();
        let work = cx.background_spawn(async move {
            installer(&release.kind, &release, &|message| {
                sender.unbounded_send(message.to_string()).ok();
            })
        });
        cx.spawn(async move |this, cx| {
            while let Some(message) = messages.next().await {
                this.update(cx, |this, cx| {
                    if let Some(Download::Installing { progress, .. }) = &mut this.download {
                        *progress = message;
                    }
                    cx.notify();
                })
                .ok();
            }
            let added = work.await.and_then(|root| {
                toolchains
                    .update(cx, |t, cx| {
                        add_sdk_keeping_choice(t, &kind, root.clone(), cx)
                    })
                    .map(|()| root)
            });
            this.update(cx, |this, cx| {
                this.download = None;
                match added {
                    Ok(root) => this.choose_sdk(&kind, root, cx),
                    Err(error) => {
                        this.sdk_problem =
                            Some((kind, format!("The download failed: {error:#}").into()));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn add_from_disk(&mut self, kind: String, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Use as SDK".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = prompt.await else {
                return;
            };
            let Some(root) = paths.into_iter().next() else {
                return;
            };
            this.update(cx, |this, cx| this.add_sdk(&kind, root, cx))
                .ok();
        })
        .detach();
    }

    /// Adds a folder as an SDK, for every project, and chooses it here, or says why it isn't one.
    pub fn add_sdk(&mut self, kind: &str, root: PathBuf, cx: &mut Context<Self>) {
        let result = self.toolchains.update(cx, |t, cx| {
            add_sdk_keeping_choice(t, kind, root.clone(), cx)
        });
        match result {
            Ok(()) => self.choose_sdk(kind, root, cx),
            Err(error) => {
                self.sdk_problem = Some((kind.to_string(), format!("{error:#}").into()));
                cx.notify();
            }
        }
    }
}

/// Adds an SDK for every project without changing the one this window's project uses: added SDKs
/// come first among the defaults, so the project's current one is pinned as its choice.
fn add_sdk_keeping_choice(
    toolchains: &mut Toolchains,
    kind: &str,
    root: PathBuf,
    cx: &mut Context<Toolchains>,
) -> Result<()> {
    let current = toolchains
        .packages()
        .iter()
        .find(|p| p.sdk_kind.as_deref() == Some(kind))
        .and_then(|p| p.chosen.as_ref())
        .map(|sdk| sdk.root.clone());
    toolchains.add_sdk(kind, root, cx)?;
    if let Some(current) = current {
        toolchains.choose_sdk(kind, current, cx);
    }
    Ok(())
}

fn sdk_label(sdk: &Sdk) -> String {
    format!(
        "{} · {}",
        sdk.version.as_deref().unwrap_or("unknown version"),
        shown_path(&sdk.root)
    )
}

fn source_hint(sdk: &Sdk) -> String {
    match &sdk.source {
        SdkSource::User => "added by you".into(),
        SdkSource::EnvVar(var) => format!("${var}"),
        SdkSource::Path => "on PATH".into(),
        SdkSource::Known => String::new(),
    }
}

// Drawing.

fn label(text: impl Into<SharedString>, theme: &Theme) -> gpui::Div {
    div()
        .w(px(110.))
        .flex_none()
        .text_color(theme.text_muted)
        .child(text.into())
}

fn row(theme: &Theme, name: impl Into<SharedString>, control: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.))
        .child(label(name, theme))
        .child(div().flex_1().min_w_0().child(control))
}

fn field(theme: &Theme, input: Entity<TextInput>) -> gpui::Div {
    div()
        .px(px(8.))
        .py(px(4.))
        .rounded(px(5.))
        .border_1()
        .border_color(theme.border)
        .bg(theme.background)
        .child(input)
}

fn button(
    id: impl Into<SharedString>,
    text: &'static str,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    let id = id.into();
    div()
        .id(gpui::ElementId::Name(id.clone()))
        .debug_selector(move || id.to_string())
        .flex_none()
        .px(px(12.))
        .py(px(4.))
        .rounded(px(5.))
        .border_1()
        .border_color(theme.border)
        .bg(theme.surface)
        .cursor_pointer()
        .hover(|s| s.bg(theme.hover))
        .child(text)
}

fn checkbox(
    id: impl Into<SharedString>,
    text: &'static str,
    on: bool,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    let id = id.into();
    div()
        .id(gpui::ElementId::Name(id.clone()))
        .debug_selector(move || id.to_string())
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .cursor_pointer()
        .child(
            div()
                .size(px(14.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(3.))
                .border_1()
                .border_color(if on { theme.accent } else { theme.text_muted })
                .when(on, |b| b.bg(theme.accent).text_color(theme.background))
                .text_size(px(10.))
                .child(if on { "✓" } else { "" }),
        )
        .child(text)
}

impl NewProjectView {
    fn render_templates(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        div()
            .w(px(180.))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(2.))
            .p(px(8.))
            .border_r_1()
            .border_color(theme.border)
            .bg(theme.surface)
            .children(self.templates.iter().enumerate().map(|(index, template)| {
                let selected = index == self.selected;
                let id = template.id;
                div()
                    .id(SharedString::from(format!("template-{id}")))
                    .debug_selector(move || format!("template-{id}"))
                    .px(px(10.))
                    .py(px(5.))
                    .rounded(px(5.))
                    .cursor_pointer()
                    .when(selected, |d| d.bg(theme.selection))
                    .when(!selected, |d| d.hover(|s| s.bg(theme.hover)))
                    .child(template.name)
                    .on_click(cx.listener(move |this, _, _, cx| this.select_template(id, cx)))
            }))
            .into_any_element()
    }

    fn render_options(&self, theme: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let values = self.options().clone();
        self.template()
            .options
            .iter()
            .map(|option| {
                let id = option.id;
                match &option.kind {
                    OptionKind::Choice(choices) => {
                        let current = match values.get(id) {
                            Some(OptionValue::Choice(value)) => value.clone(),
                            _ => String::new(),
                        };
                        let buttons =
                            div()
                                .flex()
                                .flex_row()
                                .children(choices.iter().enumerate().map(
                                    |(index, (value, text))| {
                                        let on = current == *value;
                                        let value = value.to_string();
                                        div()
                                            .id(SharedString::from(format!("option-{id}-{value}")))
                                            .debug_selector({
                                                let value = value.clone();
                                                move || format!("option-{id}-{value}")
                                            })
                                            .px(px(12.))
                                            .py(px(3.))
                                            .border_1()
                                            .border_color(theme.border)
                                            .when(index == 0, |b| b.rounded_l(px(5.)))
                                            .when(index + 1 == choices.len(), |b| {
                                                b.rounded_r(px(5.))
                                            })
                                            .when(on, |b| b.bg(theme.selection))
                                            .when(!on, |b| {
                                                b.bg(theme.surface).hover(|s| s.bg(theme.hover))
                                            })
                                            .cursor_pointer()
                                            .child(*text)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.set_option(
                                                    id,
                                                    OptionValue::Choice(value.clone()),
                                                    cx,
                                                )
                                            }))
                                    },
                                ));
                        row(theme, option.label, buttons).into_any_element()
                    }
                    OptionKind::Toggle(_) => {
                        let on = values.get(id) == Some(&OptionValue::Toggle(true));
                        row(
                            theme,
                            "",
                            checkbox(format!("option-{id}"), option.label, on, theme).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.set_option(id, OptionValue::Toggle(!on), cx)
                                }),
                            ),
                        )
                        .into_any_element()
                    }
                }
            })
            .collect()
    }

    fn render_sdk(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let kind = self.template().sdk_kind?;
        let toolchain = self.toolchain(cx);
        let name = toolchain
            .and_then(|t| t.sdk_name.clone())
            .unwrap_or_else(|| "SDK".into());
        let shown = match self.chosen_sdk(cx) {
            Some(sdk) => sdk_label(&sdk),
            None if self.toolchains.read(cx).is_detecting() && toolchain.is_none() => {
                "Looking for SDKs…".into()
            }
            None => "None found".into(),
        };
        let chooser = div()
            .id("new-project-sdk")
            .debug_selector(|| "new-project-sdk".into())
            .px(px(10.))
            .py(px(4.))
            .rounded(px(5.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.surface)
            .cursor_pointer()
            .hover(|s| s.bg(theme.hover))
            .flex()
            .flex_row()
            .justify_between()
            .gap(px(8.))
            .child(div().min_w_0().truncate().child(shown))
            .child(div().text_color(theme.text_muted).child("▾"))
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                this.open_sdk_menu(event.position(), window, cx)
            }));
        let status = match &self.download {
            Some(download) if download.kind() == kind => Some((
                match download {
                    Download::Listing { .. } => "Finding versions to download…".to_string(),
                    Download::Installing { progress, .. } => progress.clone(),
                },
                theme.accent,
            )),
            _ => self
                .sdk_problem
                .as_ref()
                .filter(|(k, _)| k == kind)
                .map(|(_, problem)| (problem.to_string(), theme.error)),
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(row(theme, name, chooser))
                .children(status.map(|(text, color)| {
                    div()
                        .pl(px(120.))
                        .text_size(px(12.))
                        .text_color(color)
                        .child(text)
                }))
                .into_any_element(),
        )
    }
}

impl Render for NewProjectView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let problem = self.problem(cx);
        let can_create = problem.is_none() && self.creating.is_none();
        let target = self.target(cx);
        let options = self.render_options(&theme, cx);
        let sdk = self.render_sdk(&theme, cx);
        let template = self.template().clone();
        // What's shown beside the buttons: progress, then a failure, then why Create can't be used.
        let (message, color) = match (&self.creating, &self.error, &problem) {
            (Some(progress), _, _) => (Some(progress.clone()), theme.accent),
            (None, Some(error), _) => (Some(error.clone()), theme.error),
            (None, None, Some(problem)) => (Some(problem.clone().into()), theme.text_muted),
            _ => (None, theme.text_muted),
        };
        let menu = self.menu.as_ref().map(|(menu, position, _)| {
            deferred(anchored().position(*position).child(menu.clone())).with_priority(3)
        });
        let size = window.viewport_size();
        div()
            .key_context("NewProject")
            .track_focus(&self.focus_handle)
            .occlude()
            .w(px(780.).min(size.width - px(40.)))
            .h(px(500.).min(size.height - px(100.)))
            .flex()
            .flex_col()
            .bg(theme.surface_raised)
            .border_1()
            .border_color(theme.border)
            .rounded(px(8.))
            .shadow_lg()
            .overflow_hidden()
            .text_size(px(13.))
            .text_color(theme.text)
            .on_action(cx.listener(|this, _: &Create, _, cx| this.create(cx)))
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(DismissEvent)))
            .on_action(
                cx.listener(|this, _: &FocusNext, window, cx| this.focus_field(true, window, cx)),
            )
            .on_action(cx.listener(|this, _: &FocusPrevious, window, cx| {
                this.focus_field(false, window, cx)
            }))
            .child(
                div()
                    .px(px(16.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(theme.border)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("New Project"),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_row()
                    .child(self.render_templates(&theme, cx))
                    .child(
                        div()
                            .id("new-project-form")
                            .flex_1()
                            .min_w_0()
                            .overflow_y_scroll()
                            .p(px(16.))
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(theme.text_muted)
                                    .child(template.description),
                            )
                            .child(row(&theme, "Name", field(&theme, self.name.clone())))
                            .child(row(
                                &theme,
                                "Location",
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(field(&theme, self.location.clone())),
                                    )
                                    .child(
                                        button("new-project-browse", "Browse…", &theme).on_click(
                                            cx.listener(|this, _, window, cx| {
                                                this.browse(window, cx)
                                            }),
                                        ),
                                    ),
                            ))
                            .child(
                                div()
                                    .pl(px(120.))
                                    .text_size(px(12.))
                                    .text_color(theme.text_faint)
                                    .child(format!("Creates {}", shown_path(&target))),
                            )
                            .children(options)
                            .children(sdk)
                            .child(row(
                                &theme,
                                "",
                                checkbox(
                                    "new-project-git",
                                    "Create Git repository",
                                    self.git,
                                    &theme,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        let on = !this.git;
                                        this.set_git(on, cx)
                                    },
                                )),
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .px(px(16.))
                    .py(px(10.))
                    .border_t_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.))
                            .text_color(color)
                            .truncate()
                            .children(message),
                    )
                    .child(
                        button("new-project-cancel", "Cancel", &theme)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    )
                    .child(
                        button("new-project-create", "Create", &theme)
                            .when(can_create, |b| {
                                b.bg(theme.accent)
                                    .border_color(theme.accent)
                                    .text_color(theme.background)
                            })
                            .when(!can_create, |b| b.text_color(theme.text_faint))
                            .on_click(cx.listener(|this, _, _, cx| this.create(cx))),
                    ),
            )
            .children(menu)
    }
}

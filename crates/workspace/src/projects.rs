//! The projects opened before, as IntelliJ's Welcome screen lists them: open one, give it a name
//! of its own in place of its folder's, or take it off the list. A popup from the project menu,
//! and what a window with no project shows.

use crate::persistence::{self, forget_project, recent_projects};
use crate::{ModalView, OpenFolder, Workspace};
use gleipnir_ui::{Icon, TextInput, Theme};
use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, DismissEvent, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, Global, KeyBinding, ScrollHandle, SharedString, Window,
    actions, div, prelude::*, px, svg,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

actions!(
    projects,
    [
        /// The projects opened before: open, rename or remove them.
        ManageProjects,
        OpenProject,
        RenameProject,
        RemoveProject,
        SelectNextProject,
        SelectPreviousProject,
        CloseProjects,
    ]
);

pub(crate) fn bind_keys(cx: &mut App) {
    let context = Some("ProjectsDialog");
    cx.bind_keys([
        KeyBinding::new("enter", OpenProject, context),
        KeyBinding::new("escape", CloseProjects, context),
        KeyBinding::new("down", SelectNextProject, context),
        KeyBinding::new("up", SelectPreviousProject, context),
        KeyBinding::new("f2", RenameProject, context),
        KeyBinding::new("shift-f6", RenameProject, context),
        KeyBinding::new("delete", RemoveProject, context),
    ]);
}

/// The names projects were given, read once and kept up to date as they're renamed.
struct ProjectNames(BTreeMap<PathBuf, String>);

impl Global for ProjectNames {}

pub(crate) fn load_project_names(cx: &mut App) {
    if !cx.has_global::<ProjectNames>() {
        cx.set_global(ProjectNames(persistence::project_names()));
    }
}

/// What a project is called: the name it was given, or its folder's.
pub fn project_name(root: &Path, cx: &App) -> String {
    if let Some(name) = cx
        .try_global::<ProjectNames>()
        .and_then(|names| names.0.get(root))
    {
        return name.clone();
    }
    folder_name(root)
}

fn folder_name(root: &Path) -> String {
    root.file_name().map_or_else(
        || root.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// Names a project. An empty name, or its folder's, goes back to its folder's.
pub fn rename_project(root: &Path, name: &str, cx: &mut App) -> anyhow::Result<()> {
    let name = name.trim();
    let mut names = persistence::project_names();
    if name.is_empty() || name == folder_name(root) {
        names.remove(root);
    } else {
        names.insert(root.to_path_buf(), name.to_string());
    }
    persistence::save_project_names(&names)?;
    cx.set_global(ProjectNames(names));
    refresh_titles(cx);
    Ok(())
}

/// Takes a project off the list of those opened before.
pub fn remove_project(root: &Path, cx: &mut App) -> anyhow::Result<()> {
    forget_project(root)?;
    if let Some(names) = cx.try_global::<ProjectNames>()
        && names.0.contains_key(root)
    {
        let mut names = names.0.clone();
        names.remove(root);
        cx.set_global(ProjectNames(names));
        refresh_titles(cx);
    }
    Ok(())
}

/// Every window shows the project's name in its title bar and its title.
fn refresh_titles(cx: &mut App) {
    for window in cx.windows() {
        if let Some(workspace) = window.downcast::<Workspace>() {
            workspace
                .update(cx, |workspace, window, cx| {
                    workspace.update_title(window, cx);
                    cx.notify();
                })
                .ok();
        }
    }
}

/// A path with the home folder written as `~`.
fn home_relative(path: &Path) -> String {
    match std::env::var_os("HOME").map(PathBuf::from) {
        Some(home) if path.starts_with(&home) => {
            format!("~/{}", path.strip_prefix(&home).unwrap_or(path).display())
        }
        _ => path.display().to_string(),
    }
}

pub struct ProjectsView {
    focus_handle: FocusHandle,
    /// The window's own project, which opening just closes the list for.
    current: Option<PathBuf>,
    projects: Vec<PathBuf>,
    selected: usize,
    /// The project being renamed, by index, and the field its name is typed in.
    renaming: Option<(usize, Entity<TextInput>)>,
    /// Shown in a window with no project, rather than over one: opening a project opens it in
    /// this window's place.
    welcome: bool,
    scroll: ScrollHandle,
    /// Why the last rename or removal couldn't be saved.
    error: Option<SharedString>,
}

impl EventEmitter<DismissEvent> for ProjectsView {}
impl ModalView for ProjectsView {}

impl Focusable for ProjectsView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.renaming {
            Some((_, input)) => input.read(cx).focus_handle(cx),
            None => self.focus_handle.clone(),
        }
    }
}

impl Workspace {
    /// Opens the projects popup, or closes it if it's open.
    pub fn manage_projects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.root().map(Path::to_path_buf);
        self.toggle_modal(window, cx, move |_, cx| {
            ProjectsView::new(current, false, cx)
        });
    }
}

impl ProjectsView {
    pub fn new(current: Option<PathBuf>, welcome: bool, cx: &mut Context<Self>) -> Self {
        let mut projects = recent_projects();
        // The window's own project leads the list, as it's what's renamed most.
        if let Some(current) = &current {
            projects.retain(|p| p != current);
            projects.insert(0, current.clone());
        }
        Self {
            focus_handle: cx.focus_handle(),
            current,
            projects,
            selected: 0,
            renaming: None,
            welcome,
            scroll: ScrollHandle::new(),
            error: None,
        }
    }

    pub fn projects(&self) -> &[PathBuf] {
        &self.projects
    }

    pub fn is_renaming(&self) -> bool {
        self.renaming.is_some()
    }

    pub fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.projects.len() && index != self.selected {
            self.selected = index;
            self.scroll.scroll_to_item(index);
            cx.notify();
        }
    }

    fn select_by(&mut self, delta: isize, cx: &mut Context<Self>) {
        let count = self.projects.len() as isize;
        if count > 0 && self.renaming.is_none() {
            let next = (self.selected as isize + delta).rem_euclid(count);
            self.select(next as usize, cx);
        }
    }

    /// Opens a project: in a window of its own, or in this one's place if this one has none.
    pub fn open(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.projects.get(index).cloned() else {
            return;
        };
        cx.emit(DismissEvent);
        if Some(&path) == self.current.as_ref() {
            return;
        }
        if !path.is_dir() {
            self.projects.remove(index);
            self.selected = self.selected.min(self.projects.len().saturating_sub(1));
            self.report(remove_project(&path, cx));
            return;
        }
        crate::open_project_window(Some(path), false, cx);
        if self.welcome {
            window.remove_window();
        }
    }

    pub fn start_rename(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.projects.get(index) else {
            return;
        };
        let name = project_name(path, cx);
        let input = cx.new(|cx| {
            let mut input = TextInput::new(folder_name(path), cx);
            input.set_text(&name, cx);
            input
        });
        window.focus(&input.read(cx).focus_handle(cx), cx);
        self.selected = index;
        self.renaming = Some((index, input));
        cx.notify();
    }

    pub fn finish_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((index, input)) = self.renaming.take() {
            let name = input.read(cx).text();
            if let Some(path) = self.projects.get(index).cloned() {
                self.report(rename_project(&path, &name, cx));
            }
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    fn cancel_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.renaming.take().is_some() {
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    pub fn remove(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.projects.len() {
            return;
        }
        self.cancel_rename(window, cx);
        let path = self.projects.remove(index);
        self.report(remove_project(&path, cx));
        self.selected = self.selected.min(self.projects.len().saturating_sub(1));
        cx.notify();
    }

    fn report(&mut self, result: anyhow::Result<()>) {
        self.error = result
            .err()
            .map(|error| format!("Couldn't save the change: {error:#}").into());
    }

    /// The dialog's own buttons: they act on their row, not open it.
    fn row_button(
        id: SharedString,
        child: impl IntoElement,
        theme: &Theme,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        div()
            .id(id.clone())
            .debug_selector(move || id.to_string())
            .flex()
            .items_center()
            .px(px(6.))
            .py(px(2.))
            .rounded(px(4.))
            .text_color(theme.text_muted)
            .cursor_pointer()
            .hover(|s| s.bg(theme.hover).text_color(theme.text))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |event, window, cx| {
                cx.stop_propagation();
                on_click(event, window, cx);
            })
            .child(child)
            .into_any_element()
    }

    fn render_row(&self, index: usize, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let path = &self.projects[index];
        let name = project_name(path, cx);
        let selected = index == self.selected;
        let current = Some(path) == self.current.as_ref();
        let missing = !path.is_dir();
        let renaming = self
            .renaming
            .as_ref()
            .filter(|(i, _)| *i == index)
            .map(|(_, input)| input.clone());
        let badge = div()
            .flex_none()
            .size(px(28.))
            .rounded(px(6.))
            .bg(if missing {
                theme.text_faint
            } else {
                theme.accent
            })
            .text_color(theme.background)
            .text_size(px(11.))
            .font_weight(FontWeight::BOLD)
            .flex()
            .items_center()
            .justify_center()
            .child(crate::workspace::initials(&name));
        let title: AnyElement = match renaming {
            Some(input) => div()
                .px(px(6.))
                .py(px(2.))
                .rounded(px(4.))
                .border_1()
                .border_color(theme.accent)
                .bg(theme.background)
                .child(input)
                .into_any_element(),
            None => div()
                .flex()
                .flex_row()
                .gap(px(6.))
                .items_baseline()
                .child(
                    div()
                        .text_color(theme.text)
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate()
                        .child(name),
                )
                .when(current, |d| {
                    d.child(div().text_color(theme.text_faint).child("this window"))
                })
                .when(missing, |d| {
                    d.child(div().text_color(theme.warning).child("folder not found"))
                })
                .into_any_element(),
        };
        let actions = (selected && self.renaming.is_none()).then(|| {
            let view = cx.weak_entity();
            let view2 = view.clone();
            div()
                .flex()
                .flex_row()
                .flex_none()
                .gap(px(2.))
                .child(Self::row_button(
                    format!("project-rename-{index}").into(),
                    "Rename",
                    theme,
                    move |_, window, cx| {
                        view.update(cx, |this, cx| this.start_rename(index, window, cx))
                            .ok();
                    },
                ))
                .child(Self::row_button(
                    format!("project-remove-{index}").into(),
                    svg()
                        .path(Icon::Close.path())
                        .size(px(12.))
                        .text_color(theme.text_muted),
                    theme,
                    move |_, window, cx| {
                        view2
                            .update(cx, |this, cx| this.remove(index, window, cx))
                            .ok();
                    },
                ))
        });
        div()
            .id(("project-row", index))
            .debug_selector(move || format!("project-row-{index}"))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.))
            .px(px(10.))
            .py(px(6.))
            .rounded(px(6.))
            .cursor_pointer()
            .when(selected, |d| d.bg(theme.hover))
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                if this.renaming.is_none() {
                    this.select(index, cx);
                }
            }))
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.renaming.is_none() {
                    this.open(index, window, cx);
                }
            }))
            .child(badge)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(title)
                    .child(
                        div()
                            .text_color(theme.text_muted)
                            .text_size(px(theme.ui_font_size - 1.))
                            .truncate()
                            .child(home_relative(path)),
                    ),
            )
            .children(actions)
            .into_any_element()
    }
}

impl Render for ProjectsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let rows: Vec<AnyElement> = (0..self.projects.len())
            .map(|index| self.render_row(index, &theme, cx))
            .collect();
        let empty = rows.is_empty();
        let footer_button = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .px(px(12.))
                .py(px(4.))
                .rounded(px(5.))
                .border_1()
                .border_color(theme.border)
                .bg(theme.surface)
                .hover(|s| s.bg(theme.hover))
                .cursor_pointer()
                .child(label)
        };
        let has_new_project = cx
            .build_action(crate::workspace::NEW_PROJECT_ACTION, None)
            .is_ok();
        div()
            .key_context("ProjectsDialog")
            .track_focus(&self.focus_handle)
            .debug_selector(|| "projects-dialog".into())
            .w(px(560.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(14.))
            .text_size(px(theme.ui_font_size))
            .when(!self.welcome, |d| {
                d.occlude()
                    .bg(theme.surface_raised)
                    .border_1()
                    .border_color(theme.border)
                    .rounded(px(8.))
                    .shadow_lg()
                    .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            })
            .on_action(cx.listener(|this, _: &OpenProject, window, cx| {
                if this.renaming.is_some() {
                    this.finish_rename(window, cx);
                } else {
                    this.open(this.selected, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CloseProjects, window, cx| {
                if this.renaming.is_some() {
                    this.cancel_rename(window, cx);
                } else if !this.welcome {
                    cx.emit(DismissEvent);
                }
            }))
            .on_action(cx.listener(|this, _: &RenameProject, window, cx| {
                if this.renaming.is_none() {
                    this.start_rename(this.selected, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &RemoveProject, window, cx| {
                this.remove(this.selected, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectNextProject, _, cx| this.select_by(1, cx)))
            .on_action(cx.listener(|this, _: &SelectPreviousProject, _, cx| this.select_by(-1, cx)))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_baseline()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text)
                            .child(if self.welcome {
                                "Welcome to Gleipnir"
                            } else {
                                "Projects"
                            }),
                    )
                    .child(
                        div()
                            .text_color(theme.text_faint)
                            .text_size(px(theme.ui_font_size - 1.))
                            .child("F2 rename · Delete remove from list"),
                    ),
            )
            .child(
                div()
                    .id("projects-list")
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .max_h(px(420.))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .when(empty, |d| {
                        d.child(
                            div()
                                .py(px(16.))
                                .text_color(theme.text_muted)
                                .child("No projects yet. Open a folder, or start a new project."),
                        )
                    })
                    .children(rows),
            )
            .children(
                self.error
                    .clone()
                    .map(|error| div().text_color(theme.error).child(error)),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.))
                    .when(has_new_project, |d| {
                        d.child(footer_button("projects-new", "New Project…").on_click(
                            cx.listener(|_, _, window, cx| {
                                cx.emit(DismissEvent);
                                if let Ok(action) =
                                    cx.build_action(crate::workspace::NEW_PROJECT_ACTION, None)
                                {
                                    window.dispatch_action(action, cx);
                                }
                            }),
                        ))
                    })
                    .child(
                        footer_button("projects-open", "Open…").on_click(cx.listener(
                            |_, _, window, cx| {
                                cx.emit(DismissEvent);
                                window.dispatch_action(Box::new(OpenFolder), cx);
                            },
                        )),
                    ),
            )
    }
}

//! IntelliJ's Terminal tool window: tabs of terminals at the bottom, each a shell in the project
//! folder unless started for something else, with a + to open another. A tab whose shell exits
//! closes; one running a program says it ended, and keeps its output. An agent that ended can go
//! on with its session in the same tab.

use crate::agents::{AGENTS, Agent, AgentSession, agent_launch, new_session_id};
use crate::close_prompt::CloseAgentPrompt;
use crate::session::{Launch, Session, SessionEvent};
use crate::view::{OpenLocation, ResumeAsked, TerminalView};
use gleipnir_ui::{Icon, Theme};
use gleipnir_workspace::{DockPosition, Panel, Workspace};
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, Global, Subscription, WeakEntity, Window, div,
    prelude::*, px, svg,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const TERMINAL_PANEL: &str = "terminal";
pub const AGENTS_PANEL: &str = "agents";

/// Which tool window: the Terminal at the bottom, with shells, or Agents on the right, with
/// coding agents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelKind {
    Terminal,
    Agents,
}

impl PanelKind {
    pub fn id(self) -> &'static str {
        match self {
            PanelKind::Terminal => TERMINAL_PANEL,
            PanelKind::Agents => AGENTS_PANEL,
        }
    }
}

struct Tab {
    view: Entity<TerminalView>,
    /// Whether it's a shell, which closes when it exits, rather than a program.
    shell: bool,
    /// The agent it runs, if it's an agent's tab.
    agent: Option<&'static str>,
    /// The agent's session, for one that can resume it: the tab comes back with it.
    session: Option<String>,
    _subscriptions: Vec<Subscription>,
}

pub struct TerminalPanel {
    kind: PanelKind,
    workspace: WeakEntity<Workspace>,
    root: PathBuf,
    tabs: Vec<Tab>,
    active: usize,
    focus_handle: FocusHandle,
    /// Why the last terminal couldn't start, until one does.
    error: Option<String>,
    /// A shell's on its way, opened when the panel first shows with none.
    starting: bool,
    /// Agents' tabs from before, started again when the panel first shows.
    pending: Vec<SavedAgentTab>,
    /// The session of the tab that was in front, among them.
    pending_active: Option<String>,
}

/// An agent's tab, as it's remembered between sessions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedAgentTab {
    pub agent: String,
    pub session: String,
}

/// Starts an agent resuming a session in place of `agent_launch`, for tests, which mustn't run
/// the real one.
pub struct ResumeLaunch(pub fn(&Agent, &str) -> Launch);

impl Global for ResumeLaunch {}

#[derive(Debug, Default, Serialize, Deserialize)]
struct SavedAgents {
    tabs: Vec<SavedAgentTab>,
    active: Option<String>,
}

impl TerminalPanel {
    pub fn new(workspace: &Workspace, kind: PanelKind, cx: &mut Context<Self>) -> Self {
        Self {
            kind,
            workspace: workspace.weak_handle(),
            root: workspace
                .root()
                .map(|r| r.to_path_buf())
                .unwrap_or_else(gleipnir_packages_home),
            tabs: Vec::new(),
            active: 0,
            focus_handle: cx.focus_handle(),
            error: None,
            starting: false,
            pending: Vec::new(),
            pending_active: None,
        }
    }

    pub fn workspace(&self) -> &WeakEntity<Workspace> {
        &self.workspace
    }

    /// Whether agents' tabs from before are waiting to start.
    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    /// How to start the agents' tabs from before, each resuming its session.
    pub fn pending_launches(
        &self,
        workspace: &Workspace,
        cx: &App,
    ) -> Vec<(&'static Agent, String, Launch)> {
        self.pending
            .iter()
            .filter_map(|saved| {
                let agent = AGENTS.iter().find(|a| a.id == saved.agent)?;
                let session = AgentSession::Resume(&saved.session);
                let launch = agent_launch(agent, workspace, Some(session), cx);
                Some((agent, saved.session.clone(), launch))
            })
            .collect()
    }

    /// Starts the agents' tabs from before, as `pending_launches` says, the one in front last
    /// shown.
    pub fn start_pending(
        &mut self,
        launches: Vec<(&'static Agent, String, Launch)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending.clear();
        let active = self.pending_active.take();
        let mut front = None;
        for (agent, session, launch) in launches {
            if self.open(launch, false, window, cx).is_some() {
                let index = self.tabs.len() - 1;
                if active.as_ref() == Some(&session) {
                    front = Some(index);
                }
                let tab = &mut self.tabs[index];
                tab.agent = Some(agent.id);
                tab.session = Some(session);
            }
        }
        if let Some(index) = front {
            self.activate(index, window, cx);
        }
        self.save_soon(cx);
    }

    /// Starts the agents' tabs from before, if there are any, as the panel shows.
    fn start_pending_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let launches = self.pending_launches(workspace.read(cx), cx);
        self.start_pending(launches, window, cx);
    }

    fn saved_agents(&self) -> SavedAgents {
        if !self.pending.is_empty() {
            return SavedAgents {
                tabs: self.pending.clone(),
                active: self.pending_active.clone(),
            };
        }
        let tabs = self
            .tabs
            .iter()
            .filter_map(|tab| {
                Some(SavedAgentTab {
                    agent: tab.agent?.to_string(),
                    session: tab.session.clone()?,
                })
            })
            .collect();
        let active = self.tabs.get(self.active).and_then(|t| t.session.clone());
        SavedAgents { tabs, active }
    }

    fn restore_agents(&mut self, saved: SavedAgents) {
        if self.tabs.is_empty() {
            self.pending = saved.tabs;
            self.pending_active = saved.active;
        }
    }

    /// The workspace saves its layout, which holds the agents' tabs, after a change to them.
    fn save_soon(&self, cx: &mut Context<Self>) {
        if self.kind != PanelKind::Agents {
            return;
        }
        if let Some(workspace) = self.workspace.upgrade() {
            // Deferred, as this can run while the workspace is mid-update.
            cx.defer(move |cx| workspace.update(cx, |workspace, cx| workspace.schedule_save(cx)));
        }
    }

    /// Opens a shell in the project folder, named as IntelliJ names them: Local, Local (2)…
    pub fn new_shell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let taken: Vec<String> = self
            .tabs
            .iter()
            .map(|t| t.view.read(cx).session().read(cx).launch().title.clone())
            .collect();
        let title = (1..)
            .map(|n| match n {
                1 => "Local".to_string(),
                n => format!("Local ({n})"),
            })
            .find(|name| !taken.contains(name))
            .unwrap_or_default();
        let launch = Launch {
            program: None,
            cwd: self.root.clone(),
            env: Default::default(),
            title,
        };
        self.open(launch, true, window, cx);
    }

    /// Shows an agent's tab, opening one if it has none, as Claude Code's IntelliJ plugin does.
    /// Started as `launch` says, if given; else as the workspace says, which mustn't be busy.
    /// A new session's id goes with `launch`, for an agent that takes one.
    pub fn open_agent(
        &mut self,
        agent: &Agent,
        launch: Option<(Launch, Option<String>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.has_pending() {
            self.start_pending_now(window, cx);
        }
        if let Some(index) = self.tabs.iter().position(|t| {
            t.agent == Some(agent.id) && t.view.read(cx).session().read(cx).exited().is_none()
        }) {
            self.activate(index, window, cx);
            return;
        }
        // One that ended goes on with its conversation, rather than a new one starting beside it.
        if let Some(index) = self
            .tabs
            .iter()
            .position(|t| t.agent == Some(agent.id) && self.resumable(t, cx))
        {
            self.activate(index, window, cx);
            let view = self.tabs[index].view.clone();
            self.resume(&view, window, cx);
            return;
        }
        let (launch, session) = match launch {
            Some(start) => start,
            None => {
                let Some(workspace) = self.workspace.upgrade() else {
                    return;
                };
                let session = new_session_id(agent);
                let launch = agent_launch(
                    agent,
                    workspace.read(cx),
                    session.as_deref().map(AgentSession::New),
                    cx,
                );
                (launch, session)
            }
        };
        if self.open(launch, false, window, cx).is_some()
            && let Some(tab) = self.tabs.last_mut()
        {
            tab.agent = Some(agent.id);
            tab.session = session;
            self.save_soon(cx);
        }
    }

    /// Types `reference` and a space into the agent tab used last, or Claude Code's, opened with
    /// `launch` if there's none, and shows it. Nothing's sent until Enter is pressed there.
    pub fn send_to_agent(
        &mut self,
        reference: &str,
        launch: (Launch, Option<String>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.has_pending() {
            self.start_pending_now(window, cx);
        }
        let running =
            |t: &Tab| t.agent.is_some() && t.view.read(cx).session().read(cx).exited().is_none();
        let index = match self.tabs.get(self.active).filter(|t| running(t)) {
            Some(_) => Some(self.active),
            None => self.tabs.iter().rposition(running),
        };
        let view = match index {
            Some(index) => {
                self.activate(index, window, cx);
                self.tabs[index].view.clone()
            }
            None => {
                self.open_agent(&crate::agents::CLAUDE_CODE, Some(launch), window, cx);
                let Some(tab) = self.tabs.last() else {
                    return;
                };
                tab.view.clone()
            }
        };
        let text = format!("{reference} ");
        view.update(cx, |view, cx| {
            view.session().update(cx, |session, _| session.paste(&text))
        });
    }

    /// What + opens: a shell in the Terminal, Claude Code among the Agents.
    fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.kind {
            PanelKind::Terminal => self.new_shell(window, cx),
            PanelKind::Agents => self.open_agent(&crate::agents::CLAUDE_CODE, None, window, cx),
        }
    }

    /// The Agents' ▾ menu: which agent to start.
    fn show_new_menu(
        &mut self,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = cx.entity().downgrade();
        let menu = cx.new(|cx| {
            let mut menu = gleipnir_ui::ContextMenu::new(cx);
            for agent in AGENTS {
                let panel = panel.clone();
                menu = menu.item(agent.name, None, move |window, cx| {
                    panel
                        .update(cx, |p, cx| p.open_agent(&agent, None, window, cx))
                        .ok();
                });
            }
            menu
        });
        self.workspace
            .update(cx, |w, cx| w.show_menu(menu, position, window, cx))
            .ok();
    }

    /// Opens a tab running `launch`, and shows it.
    pub fn open(
        &mut self,
        launch: Launch,
        shell: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<TerminalView>> {
        let session = match Session::spawn(launch, cx) {
            Ok(session) => session,
            Err(error) => {
                self.error = Some(format!("{error:#}"));
                cx.notify();
                return None;
            }
        };
        self.error = None;
        let view = cx.new(|cx| TerminalView::new(session, cx));
        let subscriptions = vec![
            cx.subscribe_in(
                &view,
                window,
                |this, view, event: &SessionEvent, window, cx| match event {
                    SessionEvent::Exited(_) => {
                        let shell = this.tabs.iter().any(|t| &t.view == view && t.shell);
                        if shell {
                            this.close(view, window, cx);
                        } else {
                            cx.notify();
                        }
                    }
                    SessionEvent::TitleChanged => cx.notify(),
                    _ => {}
                },
            ),
            cx.subscribe_in(&view, window, |this, view, _: &ResumeAsked, window, cx| {
                this.resume(view, window, cx)
            }),
            cx.subscribe_in(
                &view,
                window,
                |this, _, event: &OpenLocation, window, cx| {
                    let OpenLocation(path, line, column) = event;
                    let (path, position) = (path.clone(), Some((*line, *column)));
                    this.workspace
                        .update(cx, |workspace, cx| {
                            workspace
                                .open_path_at(path, position, window, cx)
                                .detach_and_log_err(cx)
                        })
                        .ok();
                },
            ),
        ];
        self.tabs.push(Tab {
            view: view.clone(),
            shell,
            agent: None,
            session: None,
            _subscriptions: subscriptions,
        });
        self.active = self.tabs.len() - 1;
        window.focus(&view.focus_handle(cx), cx);
        cx.notify();
        Some(view)
    }

    /// Whether the tab is an agent's whose program ended, with a session it can go on with.
    fn resumable(&self, tab: &Tab, cx: &App) -> bool {
        tab.agent.is_some()
            && tab.session.is_some()
            && tab.view.read(cx).session().read(cx).exited().is_some()
    }

    /// Starts an ended agent's tab again where it is, going on with its session, as when it's
    /// asked to, or its window shows again. Afterwards, as the workspace, which says how agents
    /// start, can be mid-update.
    pub fn resume(
        &mut self,
        view: &Entity<TerminalView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = view.clone();
        cx.defer_in(window, move |this, window, cx| {
            let Some(tab) = this.tabs.iter().find(|t| t.view == view) else {
                return;
            };
            if !this.resumable(tab, cx) {
                return;
            }
            let (Some(agent), Some(session)) = (
                tab.agent.and_then(|id| AGENTS.iter().find(|a| a.id == id)),
                tab.session.clone(),
            ) else {
                return;
            };
            let launch = match cx.try_global::<ResumeLaunch>() {
                Some(ResumeLaunch(launch)) => launch(agent, &session),
                None => {
                    let Some(workspace) = this.workspace.upgrade() else {
                        return;
                    };
                    let session = AgentSession::Resume(&session);
                    agent_launch(agent, workspace.read(cx), Some(session), cx)
                }
            };
            this.replace(&view, launch, window, cx);
        });
    }

    /// Starts again every agent's tab that ended but can go on, as when the window shows again.
    pub fn resume_ended(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ended: Vec<_> = self
            .tabs
            .iter()
            .filter(|t| self.resumable(t, cx))
            .map(|t| t.view.clone())
            .collect();
        for view in ended {
            self.resume(&view, window, cx);
        }
    }

    /// Runs `launch` in a tab in place of the program it ran, the tab staying where it is as the
    /// same agent's, with the same session.
    fn replace(
        &mut self,
        view: &Entity<TerminalView>,
        launch: Launch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.tabs.iter().position(|t| &t.view == view) else {
            return;
        };
        let active = self.active;
        if self.open(launch, false, window, cx).is_none() {
            return;
        }
        let Some(mut tab) = self.tabs.pop() else {
            return;
        };
        let old = &self.tabs[index];
        tab.agent = old.agent;
        tab.session = old.session.clone();
        self.tabs[index] = tab;
        self.active = active;
        if let Some(tab) = self.tabs.get(self.active) {
            window.focus(&tab.view.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// Closes a tab as its × asks: an agent's, which ends its session for good, only once the
    /// person says so, unless they've said not to ask.
    pub fn request_close(
        &mut self,
        view: &Entity<TerminalView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.iter().find(|t| &t.view == view) else {
            return;
        };
        let asks = gleipnir_core::settings(cx).agents.confirm_close;
        let agent = tab.agent.and_then(|id| AGENTS.iter().find(|a| a.id == id));
        let Some(agent) = agent.filter(|_| asks) else {
            self.close(view, window, cx);
            return;
        };
        let panel = cx.entity().downgrade();
        let view = view.clone();
        let resumable = tab.session.is_some();
        let name = agent.name;
        // Afterwards, as this can be the workspace's own doing, from a key.
        let workspace = self.workspace.clone();
        window.defer(cx, move |window, cx| {
            workspace
                .update(cx, |workspace, cx| {
                    workspace.toggle_modal(window, cx, move |_, cx| {
                        CloseAgentPrompt::new(name, resumable, panel, view, cx)
                    });
                })
                .ok();
        });
    }

    pub(crate) fn close(
        &mut self,
        view: &Entity<TerminalView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.tabs.iter().position(|t| &t.view == view) else {
            return;
        };
        let removed = self.tabs.remove(index);
        if removed.session.is_some() {
            self.save_soon(cx);
        }
        self.active = self.active.min(self.tabs.len().saturating_sub(1));
        match self.tabs.get(self.active) {
            Some(tab) => window.focus(&tab.view.focus_handle(cx), cx),
            // The last one gone: the tool window hides, as IntelliJ's does. Afterwards, as this
            // can be the workspace's own doing, from Cmd+W.
            None => {
                let workspace = self.workspace.clone();
                let panel = cx.entity().downgrade();
                let id = self.kind.id();
                window.defer(cx, move |window, cx| {
                    let empty = panel.read_with(cx, |p, _| p.tabs.is_empty());
                    if empty.unwrap_or(false) {
                        workspace
                            .update(cx, |workspace, cx| {
                                workspace.click_panel_button(id, window, cx);
                                workspace.focus_center(window, cx);
                            })
                            .ok();
                    }
                });
            }
        }
        cx.notify();
    }

    pub fn close_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get(self.active) {
            let view = tab.view.clone();
            self.close(&view, window, cx);
        }
    }

    /// Makes sure there's a terminal to show, and focuses it.
    pub fn ensure_one(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.tabs.get(self.active) {
            Some(tab) => window.focus(&tab.view.focus_handle(cx), cx),
            None => self.new_shell(window, cx),
        }
    }

    pub fn active_view(&self) -> Option<&Entity<TerminalView>> {
        self.tabs.get(self.active).map(|t| &t.view)
    }

    pub fn views(&self) -> impl Iterator<Item = &Entity<TerminalView>> {
        self.tabs.iter().map(|t| &t.view)
    }

    pub fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get(index) {
            self.active = index;
            window.focus(&tab.view.focus_handle(cx), cx);
            cx.notify();
        }
    }
}

fn gleipnir_packages_home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from)
}

impl Focusable for TerminalPanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self.tabs.get(self.active) {
            Some(tab) => tab.view.focus_handle(cx),
            None => self.focus_handle.clone(),
        }
    }
}

impl Panel for TerminalPanel {
    fn id(&self) -> &'static str {
        TERMINAL_PANEL
    }
    fn title(&self) -> &'static str {
        "Terminal"
    }
    fn icon(&self) -> Icon {
        Icon::Terminal
    }
    fn position(&self) -> DockPosition {
        DockPosition::Bottom
    }
    fn debug_state(&self, cx: &App) -> serde_json::Value {
        self.state(cx)
    }
}

/// The Agents tool window on the right: the same tabs, holding coding agents.
pub struct AgentsPanel {
    inner: Entity<TerminalPanel>,
}

impl AgentsPanel {
    pub fn new(workspace: &Workspace, cx: &mut Context<Self>) -> Self {
        Self {
            inner: cx.new(|cx| TerminalPanel::new(workspace, PanelKind::Agents, cx)),
        }
    }

    pub fn tabs(&self) -> &Entity<TerminalPanel> {
        &self.inner
    }
}

impl Focusable for AgentsPanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.inner.focus_handle(cx)
    }
}

impl Render for AgentsPanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.inner.clone())
    }
}

impl Panel for AgentsPanel {
    fn id(&self) -> &'static str {
        AGENTS_PANEL
    }
    fn title(&self) -> &'static str {
        "Agents"
    }
    fn icon(&self) -> Icon {
        Icon::Agent
    }
    fn position(&self) -> DockPosition {
        DockPosition::Right
    }
    fn debug_state(&self, cx: &App) -> serde_json::Value {
        self.inner.read(cx).state(cx)
    }
    /// The agents' tabs that can resume their sessions, which come back with the window.
    fn save_state(&self, cx: &App) -> serde_json::Value {
        serde_json::to_value(self.inner.read(cx).saved_agents()).unwrap_or_default()
    }
    fn restore_state(&mut self, state: serde_json::Value, _: &mut Window, cx: &mut Context<Self>) {
        if let Ok(saved) = serde_json::from_value::<SavedAgents>(state) {
            self.inner
                .update(cx, |inner, _| inner.restore_agents(saved));
        }
    }
    /// Only with tabs to show: agents never start unasked, so it would open empty.
    /// An agent that ended goes on with its conversation once the window shows again.
    fn on_show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tabs()
            .update(cx, |tabs, cx| tabs.resume_ended(window, cx));
    }

    fn reopens(&self, cx: &App) -> bool {
        let inner = self.inner.read(cx);
        inner.has_pending() || inner.tabs.iter().any(|t| t.agent.is_some())
    }
}

impl TerminalPanel {
    fn state(&self, cx: &App) -> serde_json::Value {
        let screen = self
            .active_view()
            .map(|view| crate::view::screen_text(view, cx))
            .unwrap_or_default();
        // Up to the last line with something on it.
        let used = screen
            .iter()
            .rposition(|l| !l.is_empty())
            .map_or(0, |i| i + 1);
        serde_json::json!({
            "tabs": self.tabs.iter().map(|t| t.view.read(cx).session().read(cx).launch().title.clone()).collect::<Vec<_>>(),
            "active": self.active,
            "screen": screen[..used].join("\n"),
            "error": self.error,
        })
    }
}

impl Render for TerminalPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        // Shown with nothing in it, as when the window opens with it showing: a shell starts.
        // An agent never starts unasked; the Agents window offers them instead.
        // Agents' tabs from before start once the window shows them.
        if self.kind == PanelKind::Agents && self.has_pending() && !self.starting {
            self.starting = true;
            cx.defer_in(window, |this, window, cx| {
                this.starting = false;
                if this.has_pending() {
                    this.start_pending_now(window, cx);
                }
            });
        }
        if self.kind == PanelKind::Terminal
            && self.tabs.is_empty()
            && self.error.is_none()
            && !self.starting
        {
            self.starting = true;
            cx.defer_in(window, |this, window, cx| {
                this.starting = false;
                if this.tabs.is_empty() {
                    this.new_tab(window, cx);
                }
            });
        }
        let tabs = self.tabs.iter().enumerate().map(|(index, tab)| {
            let session = tab.view.read(cx).session().read(cx);
            // A shell's own title is usually `user@host:path`; the tab keeps its name. A program,
            // like an agent, may say what it's doing.
            let mut title = if tab.shell {
                session.launch().title.clone()
            } else {
                session.title().to_string()
            };
            if let Some(code) = session.exited() {
                title = match code {
                    Some(code) => format!("{title} (exited {code})"),
                    None => format!("{title} (ended)"),
                };
            }
            let active = index == self.active;
            let view = tab.view.clone();
            div()
                .id(("terminal-tab", index))
                .debug_selector(move || format!("terminal-tab-{index}"))
                .h_full()
                .px(px(10.))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .max_w(px(260.))
                .cursor_pointer()
                .text_color(if active { theme.text } else { theme.text_muted })
                .when(active, |d| d.border_b_2().border_color(theme.accent))
                .hover(|s| s.bg(theme.hover))
                .child(div().truncate().child(title))
                .child(
                    div()
                        .id(("terminal-tab-close", index))
                        .rounded(px(3.))
                        .hover(|s| s.bg(theme.hover))
                        .child(
                            svg()
                                .path(Icon::Close.path())
                                .size(px(10.))
                                .text_color(theme.text_faint),
                        )
                        .debug_selector(move || format!("terminal-tab-close-{index}"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.request_close(&view, window, cx);
                        })),
                )
                .on_click(cx.listener(move |this, _, window, cx| this.activate(index, window, cx)))
        });
        let body = match (self.tabs.get(self.active), &self.error) {
            (Some(tab), _) if self.resumable(tab, cx) => {
                let name = tab
                    .agent
                    .and_then(|id| AGENTS.iter().find(|a| a.id == id))
                    .map_or("The agent", |a| a.name);
                let view = tab.view.clone();
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(div().flex_1().min_h_0().child(tab.view.clone()))
                    .child(
                        div()
                            .debug_selector(|| "agent-ended".into())
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .px(px(10.))
                            .py(px(6.))
                            .border_t_1()
                            .border_color(theme.border)
                            .bg(theme.surface_raised)
                            .text_color(theme.text_muted)
                            .child(div().flex_1().min_w_0().child(format!(
                                "{name} ended. Press Enter to go on with the conversation."
                            )))
                            .child(
                                div()
                                    .id("agent-resume")
                                    .debug_selector(|| "agent-resume".into())
                                    .flex_none()
                                    .px(px(10.))
                                    .py(px(3.))
                                    .rounded(px(5.))
                                    .border_1()
                                    .border_color(theme.accent)
                                    .text_color(theme.text)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme.hover))
                                    .child("Resume")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.resume(&view, window, cx)
                                    })),
                            ),
                    )
            }
            (Some(tab), _) => div().flex_1().min_h_0().child(tab.view.clone()),
            (None, Some(error)) => div()
                .flex_1()
                .p(px(12.))
                .text_color(theme.error)
                .child(format!("The terminal couldn't start: {error}")),
            (None, None) if self.kind == PanelKind::Agents => {
                let shortcut = |agent: &Agent| -> String {
                    let action: Box<dyn gpui::Action> = if agent.id == crate::agents::CLAUDE_CODE.id
                    {
                        Box::new(crate::OpenClaudeCode)
                    } else {
                        Box::new(crate::OpenCodex)
                    };
                    window
                        .highest_precedence_binding_for_action(action.as_ref())
                        .map(|binding| {
                            binding
                                .keystrokes()
                                .iter()
                                .map(|k| k.unparse(cx.platform_info().os))
                                .collect::<Vec<_>>()
                                .join(" ")
                        })
                        .unwrap_or_default()
                };
                let buttons: Vec<_> = AGENTS
                    .iter()
                    .map(|agent| {
                        let agent = *agent;
                        div()
                            .id(agent.id)
                            .debug_selector(move || format!("start-{}", agent.id))
                            .w_full()
                            .px(px(12.))
                            .py(px(7.))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(16.))
                            .rounded(px(5.))
                            .bg(theme.hover)
                            .text_color(theme.text)
                            .cursor_pointer()
                            .hover(|s| s.bg(theme.selection))
                            .child(agent.name)
                            .child(div().text_color(theme.text_faint).child(shortcut(&agent)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_agent(&agent, None, window, cx)
                            }))
                    })
                    .collect();
                div().flex_1().flex().items_center().justify_center().p(px(16.)).child(
                    div()
                        .w_full()
                        .max_w(px(280.))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            svg()
                                .path(Icon::Agent.path())
                                .size(px(28.))
                                .text_color(theme.text_faint),
                        )
                        .child(
                            div()
                                .mt(px(4.))
                                .text_size(px(14.))
                                .text_color(theme.text)
                                .child("Coding agents"),
                        )
                        .child(
                            div()
                                .text_center()
                                .text_color(theme.text_muted)
                                .child("Your own installed agent, signed in by you, working with what you have open."),
                        )
                        .child(
                            div()
                                .mt(px(10.))
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .children(buttons),
                        ),
                )
            }
            (None, None) => div()
                .flex_1()
                .p(px(12.))
                .text_color(theme.text_faint)
                .child("No terminal open. Click + to open one."),
        };
        div()
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.surface)
            .text_size(px(12.5))
            .text_color(theme.text)
            .when(
                self.kind == PanelKind::Terminal || !self.tabs.is_empty(),
                |d| {
                    d.child(
                        div()
                            .h(px(28.))
                            .flex()
                            .flex_row()
                            .items_center()
                            .border_b_1()
                            .border_color(theme.border)
                            .children(tabs)
                            .child(
                                div()
                                    .id("terminal-new")
                                    .debug_selector(|| "terminal-new".into())
                                    .mx(px(6.))
                                    .p(px(3.))
                                    .rounded(px(3.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme.hover))
                                    .child(
                                        svg()
                                            .path(Icon::Plus.path())
                                            .size(px(12.))
                                            .text_color(theme.text_muted),
                                    )
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.new_tab(window, cx)),
                                    ),
                            )
                            .when(self.kind == PanelKind::Agents, |d| {
                                d.child(
                                    div()
                                        .id("terminal-new-menu")
                                        .debug_selector(|| "terminal-new-menu".into())
                                        .px(px(4.))
                                        .rounded(px(3.))
                                        .cursor_pointer()
                                        .text_color(theme.text_muted)
                                        .hover(|s| s.bg(theme.hover))
                                        .child("▾")
                                        .on_click(cx.listener(
                                            |this, event: &gpui::ClickEvent, window, cx| {
                                                this.show_new_menu(event.position(), window, cx)
                                            },
                                        )),
                                )
                            }),
                    )
                },
            )
            .child(body)
    }
}

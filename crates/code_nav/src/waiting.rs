//! What a request does while its language server isn't ready: navigation asked for while a server
//! starts, installs or loads the project used to answer with nothing, or nothing at all, until the
//! server caught up. Now a small popup appears where it was asked for, saying what it's waiting
//! on, and an answer that came back empty because the server was still loading is asked for again
//! once it's ready.

use futures::StreamExt as _;
use gleipnir_core::{BufferModel, LanguageServerEvent, LanguageServers, ServerStatus};
use gleipnir_ui::{Theme, spinner};
use gleipnir_workspace::{ModalView, Workspace};
use gpui::{
    App, AsyncWindowContext, Bounds, Context, DismissEvent, Entity, EventEmitter, FocusHandle,
    Focusable, KeyBinding, Pixels, SharedString, Subscription, Task, WeakEntity, Window, actions,
    div, prelude::*, px,
};
use std::time::{Duration, Instant};

actions!(waiting_popup, [CancelWaiting]);

/// Answers quicker than this show no popup, so a quick jump doesn't flicker.
const SHOW_AFTER: Duration = Duration::from_millis(300);
/// Past this, whatever the server last said is shown, rather than waiting on a server that's stuck.
const MAX_WAIT: Duration = Duration::from_secs(300);
/// How many times an empty answer is asked for again after the server reports it's ready.
const RETRIES: usize = 2;

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(
        "escape",
        CancelWaiting,
        Some("WaitingPopup"),
    )]);
}

/// Whether a server can be expected to answer properly yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Readiness {
    Ready,
    /// Still getting there, with what it's doing.
    Loading(String),
    /// Missing or broken, or there's no server for the file: waiting won't help.
    Unavailable,
}

pub fn readiness(servers: &LanguageServers, package: &str, server: &str) -> Readiness {
    match servers.status(package) {
        // Registered files start their server once the project's tools are found.
        None => Readiness::Loading(format!("Waiting for {server} to start")),
        Some(ServerStatus::Starting) => Readiness::Loading(format!("{server} is starting")),
        Some(ServerStatus::Installing) => {
            Readiness::Loading(format!("{server} is being installed"))
        }
        Some(ServerStatus::Running { busy: Some(task) }) => {
            Readiness::Loading(format!("{server} is {}", describe_task(task)))
        }
        Some(ServerStatus::Running { busy: None }) => Readiness::Ready,
        Some(ServerStatus::Missing(_) | ServerStatus::Failed(_)) => Readiness::Unavailable,
    }
}

/// A server's progress title, as the rest of a sentence: "loading the project" reads as it is,
/// while a bare title like "Indexing" becomes "busy: Indexing".
fn describe_task(task: &str) -> String {
    if task.starts_with(char::is_lowercase) {
        task.to_string()
    } else {
        format!("busy: {task}")
    }
}

/// The popup: what's being done, and what it's waiting on.
pub struct WaitingPopup {
    focus_handle: FocusHandle,
    title: SharedString,
    servers: Entity<LanguageServers>,
    /// The file's package and server, to say how it's getting on.
    server: Option<(String, String)>,
    _status: Subscription,
}

impl EventEmitter<DismissEvent> for WaitingPopup {}
impl ModalView for WaitingPopup {}

impl Focusable for WaitingPopup {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl WaitingPopup {
    fn new(
        title: SharedString,
        servers: Entity<LanguageServers>,
        server: Option<(String, String)>,
        cx: &mut Context<Self>,
    ) -> Self {
        let status = cx.subscribe(&servers, |_, _, event, cx| {
            if let LanguageServerEvent::StatusChanged(_) = event {
                cx.notify();
            }
        });
        Self {
            focus_handle: cx.focus_handle(),
            title,
            servers,
            server,
            _status: status,
        }
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    /// What it's waiting on, if anything more than the answer.
    pub fn detail(&self, cx: &App) -> Option<String> {
        let (package, server) = self.server.as_ref()?;
        match readiness(self.servers.read(cx), package, server) {
            Readiness::Loading(what) => Some(format!("{what}…")),
            _ => None,
        }
    }
}

impl Render for WaitingPopup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let detail = self.detail(cx);
        div()
            .key_context("WaitingPopup")
            .track_focus(&self.focus_handle)
            .debug_selector(|| "waiting-popup".into())
            .occlude()
            .on_action(cx.listener(|_, _: &CancelWaiting, _, cx| cx.emit(DismissEvent)))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            .min_w(px(260.))
            .max_w(px(520.))
            .px(px(10.))
            .py(px(8.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .rounded(px(6.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.surface_raised)
            .shadow_lg()
            .text_size(px(13.))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .text_color(theme.text)
                    .child(spinner("waiting-spinner", 14., theme.accent))
                    .child(self.title.clone()),
            )
            .when_some(detail, |d, detail| {
                d.child(div().pl(px(22.)).text_color(theme.text_muted).child(detail))
            })
            .child(
                div()
                    .pl(px(22.))
                    .text_size(px(11.))
                    .text_color(theme.text_faint)
                    .child("Esc to cancel"),
            )
    }
}

/// The popup once it's been shown, to tell whether it's been closed since.
struct Shown(Option<WeakEntity<WaitingPopup>>);

impl Shown {
    fn show(
        &mut self,
        this: &WeakEntity<Workspace>,
        title: &SharedString,
        anchor: Option<Bounds<Pixels>>,
        server: &Option<(String, String)>,
        cx: &mut AsyncWindowContext,
    ) {
        if self.0.is_some() {
            return;
        }
        let (title, server) = (title.clone(), server.clone());
        self.0 = this
            .update_in(cx, |workspace, window, cx| {
                // Another request's popup gives way to this one, which cancels that request.
                if workspace.active_modal::<WaitingPopup>().is_some() {
                    workspace.dismiss_modal(window, cx);
                }
                let servers = workspace.language_servers().clone();
                workspace
                    .toggle_modal_at(anchor, window, cx, move |_, cx| {
                        WaitingPopup::new(title, servers, server, cx)
                    })
                    .map(|popup| popup.downgrade())
            })
            .ok()
            .flatten();
    }

    /// Whether the person closed it, which means they no longer want the answer.
    fn cancelled(&self, this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext) -> bool {
        let Some(ours) = &self.0 else {
            return false;
        };
        this.read_with(cx, |workspace, _| {
            workspace
                .active_modal::<WaitingPopup>()
                .is_none_or(|open| open.entity_id() != ours.entity_id())
        })
        .unwrap_or(true)
    }

    fn close(&self, this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext) {
        if self.0.is_none() || self.cancelled(this, cx) {
            return;
        }
        this.update_in(cx, |workspace, window, cx| {
            workspace.dismiss_modal(window, cx)
        })
        .ok();
    }
}

/// Makes a request for a file, showing a popup at `anchor` if the answer is slow, and, if the
/// answer was empty or failed because the file's server wasn't ready, waiting for it to be and
/// asking again. `None` if the popup was closed, as that cancels it.
pub async fn request_when_ready<T: 'static>(
    this: WeakEntity<Workspace>,
    cx: &mut AsyncWindowContext,
    buffer: Entity<BufferModel>,
    title: impl Into<SharedString>,
    anchor: Option<Bounds<Pixels>>,
    make: impl Fn(&Workspace, &App) -> Task<anyhow::Result<T>>,
    unanswered: impl Fn(&anyhow::Result<T>) -> bool,
) -> Option<anyhow::Result<T>> {
    let title = title.into();
    let servers = this
        .read_with(cx, |w, _| w.language_servers().clone())
        .ok()?;
    let server = cx
        .update(|_, cx| LanguageServers::server_name_for(&buffer, cx))
        .ok()
        .flatten();
    let ready = |cx: &mut AsyncWindowContext| match &server {
        Some((package, name)) => servers.read_with(cx, |s, _| readiness(s, package, name)),
        None => Readiness::Unavailable,
    };
    let deadline = Instant::now() + MAX_WAIT;
    let mut shown = Shown(None);
    let mut retries = 0;
    loop {
        let request = this.read_with(cx, |w, cx| make(w, cx)).ok()?;
        let result = if shown.0.is_some() {
            request.await
        } else {
            let timer = cx.background_executor().timer(SHOW_AFTER);
            match futures::future::select(Box::pin(request), timer).await {
                futures::future::Either::Left((result, _)) => result,
                futures::future::Either::Right((_, request)) => {
                    shown.show(&this, &title, anchor, &server, cx);
                    request.await
                }
            }
        };
        if shown.cancelled(&this, cx) {
            return None;
        }
        let worth_waiting = unanswered(&result)
            && retries < RETRIES
            && Instant::now() < deadline
            && matches!(ready(cx), Readiness::Loading(_));
        if !worth_waiting {
            shown.close(&this, cx);
            return Some(result);
        }
        shown.show(&this, &title, anchor, &server, cx);
        // Woken by the servers' changes of state, and by the popup closing.
        let (wake, mut woken) = futures::channel::mpsc::unbounded::<()>();
        let _subscriptions = cx
            .update(|_, cx| {
                let on_status = wake.clone();
                let mut subscriptions = vec![cx.subscribe(&servers, move |_, _, _| {
                    on_status.unbounded_send(()).ok();
                })];
                if let Some(popup) = shown.0.as_ref().and_then(WeakEntity::upgrade) {
                    let on_close = wake.clone();
                    subscriptions.push(cx.subscribe(&popup, move |_, _: &DismissEvent, _| {
                        on_close.unbounded_send(()).ok();
                    }));
                }
                subscriptions
            })
            .ok()?;
        while matches!(ready(cx), Readiness::Loading(_)) {
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            let timer = cx.background_executor().timer(left);
            futures::future::select(woken.next(), timer).await;
            if shown.cancelled(&this, cx) {
                return None;
            }
        }
        if ready(cx) != Readiness::Ready {
            shown.close(&this, cx);
            return Some(result);
        }
        retries += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::describe_task;

    #[test]
    fn tasks_read_as_part_of_a_sentence() {
        assert_eq!(describe_task("loading the project"), "loading the project");
        assert_eq!(describe_task("Indexing"), "busy: Indexing");
    }
}

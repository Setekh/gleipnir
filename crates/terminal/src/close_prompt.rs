//! Asks before an agent's tab closes, as that ends its session for good: tabs left open come back
//! with their conversations when Gleipnir starts again, but a closed one doesn't. "Don't show
//! this again" turns the question off, as the setting in Settings does.

use crate::panel::TerminalPanel;
use crate::view::TerminalView;
use gleipnir_ui::{Icon, Theme};
use gleipnir_workspace::ModalView;
use gpui::{
    App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    KeyBinding, SharedString, WeakEntity, Window, actions, div, prelude::*, px, svg,
};

actions!(close_agent, [ConfirmClose, CancelClose, ToggleDontAsk]);

pub(crate) fn bind_keys(cx: &mut App) {
    let context = Some("CloseAgentPrompt");
    cx.bind_keys([
        KeyBinding::new("enter", ConfirmClose, context),
        KeyBinding::new("escape", CancelClose, context),
        KeyBinding::new("space", ToggleDontAsk, context),
    ]);
}

pub struct CloseAgentPrompt {
    focus_handle: FocusHandle,
    name: &'static str,
    /// Whether the tab would have come back, which closing it gives up.
    resumable: bool,
    panel: WeakEntity<TerminalPanel>,
    view: Entity<TerminalView>,
    dont_ask: bool,
}

impl EventEmitter<DismissEvent> for CloseAgentPrompt {}
impl ModalView for CloseAgentPrompt {}

impl Focusable for CloseAgentPrompt {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl CloseAgentPrompt {
    pub(crate) fn new(
        name: &'static str,
        resumable: bool,
        panel: WeakEntity<TerminalPanel>,
        view: Entity<TerminalView>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            name,
            resumable,
            panel,
            view,
            dont_ask: false,
        }
    }

    pub fn set_dont_ask(&mut self, dont_ask: bool, cx: &mut Context<Self>) {
        self.dont_ask = dont_ask;
        cx.notify();
    }

    /// Closes the tab, and stops asking if that was ticked.
    pub fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
        if self.dont_ask
            && let Err(error) =
                gleipnir_core::update_settings(cx, |s| s.agents.confirm_close = false)
            && let Some(workspace) = self
                .panel
                .upgrade()
                .and_then(|p| p.read(cx).workspace().upgrade())
        {
            workspace.update(cx, |w, cx| {
                w.show_error(format!("Couldn't save the setting: {error:#}"), cx)
            });
        }
        let view = self.view.clone();
        self.panel
            .update(cx, |panel, cx| panel.close(&view, window, cx))
            .ok();
    }

    fn message(&self) -> SharedString {
        if self.resumable {
            format!(
                "Tabs left open come back with their conversations when Gleipnir starts again. \
                 Closing this one ends {}'s session here, and it won't come back.",
                self.name
            )
            .into()
        } else {
            format!("Closing this tab ends {}'s session.", self.name).into()
        }
    }
}

fn button(
    id: &'static str,
    label: &'static str,
    primary: bool,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .px(px(14.))
        .py(px(4.))
        .rounded(px(5.))
        .border_1()
        .border_color(if primary { theme.accent } else { theme.border })
        .bg(theme.surface)
        .hover(|s| s.bg(theme.hover))
        .cursor_pointer()
        .child(label)
}

impl Render for CloseAgentPrompt {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let checked = self.dont_ask;
        div()
            .key_context("CloseAgentPrompt")
            .track_focus(&self.focus_handle)
            .debug_selector(|| "close-agent-prompt".into())
            .occlude()
            .w(px(440.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(16.))
            .bg(theme.surface_raised)
            .border_1()
            .border_color(theme.border)
            .rounded(px(8.))
            .shadow_lg()
            .text_size(px(theme.ui_font_size))
            .on_action(cx.listener(|this, _: &ConfirmClose, window, cx| this.confirm(window, cx)))
            .on_action(cx.listener(|_, _: &CancelClose, _, cx| cx.emit(DismissEvent)))
            .on_action(
                cx.listener(|this, _: &ToggleDontAsk, _, cx| this.set_dont_ask(!this.dont_ask, cx)),
            )
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text)
                    .child(format!("Close {}?", self.name)),
            )
            .child(div().text_color(theme.text_muted).child(self.message()))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .id("close-agent-dont-ask")
                            .debug_selector(|| "close-agent-dont-ask".into())
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .cursor_pointer()
                            .text_color(theme.text)
                            .on_click(
                                cx.listener(|this, _, _, cx| this.set_dont_ask(!this.dont_ask, cx)),
                            )
                            .child(
                                div()
                                    .size(px(16.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(3.))
                                    .border_1()
                                    .border_color(if checked { theme.accent } else { theme.border })
                                    .bg(if checked {
                                        theme.accent
                                    } else {
                                        theme.background
                                    })
                                    .when(checked, |d| {
                                        d.child(
                                            svg()
                                                .path(Icon::Check.path())
                                                .size(px(12.))
                                                .text_color(theme.background),
                                        )
                                    }),
                            )
                            .child("Don't show this again"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.))
                            .child(
                                button("close-agent-cancel", "Cancel", false, &theme)
                                    .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                            )
                            .child(
                                button("close-agent-confirm", "Close", true, &theme).on_click(
                                    cx.listener(|this, _, window, cx| this.confirm(window, cx)),
                                ),
                            ),
                    ),
            )
    }
}

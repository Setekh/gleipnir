//! About Gleipnir: the version, the commit it was built from, and which program is running, so
//! it's clear which of several installed copies this is.

use crate::{ModalView, Workspace};
use gleipnir_ui::Theme;
use gpui::{
    App, ClipboardItem, Context, DismissEvent, EventEmitter, FocusHandle, Focusable, FontWeight,
    KeyBinding, SharedString, Window, actions, div, prelude::*, px,
};

actions!(about, [CloseAbout]);

pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", CloseAbout, Some("AboutDialog")),
        KeyBinding::new("enter", CloseAbout, Some("AboutDialog")),
    ]);
}

/// The version and the commit it was built from, as `--version` prints it.
pub fn version_string() -> String {
    let commit = env!("GLEIPNIR_COMMIT");
    let date = env!("GLEIPNIR_COMMIT_DATE");
    match date {
        "" => format!("{} ({commit})", env!("CARGO_PKG_VERSION")),
        _ => format!("{} ({commit}, {date})", env!("CARGO_PKG_VERSION")),
    }
}

/// Everything About shows, one fact a line, as it's copied.
pub fn about_lines() -> Vec<(&'static str, String)> {
    let program = std::env::current_exe()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| "unknown".into());
    vec![
        ("Version", env!("CARGO_PKG_VERSION").to_string()),
        ("Commit", env!("GLEIPNIR_COMMIT").to_string()),
        ("Committed", env!("GLEIPNIR_COMMIT_DATE").to_string()),
        ("Program", program),
        (
            "System",
            format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        ),
    ]
}

pub struct AboutDialog {
    focus_handle: FocusHandle,
    lines: Vec<(&'static str, String)>,
    copied: bool,
}

impl EventEmitter<DismissEvent> for AboutDialog {}
impl ModalView for AboutDialog {}

impl Focusable for AboutDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl AboutDialog {
    pub fn lines(&self) -> &[(&'static str, String)] {
        &self.lines
    }

    fn text(&self) -> String {
        self.lines
            .iter()
            .filter(|(_, value)| !value.is_empty())
            .map(|(label, value)| format!("{label}: {value}"))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

impl Workspace {
    pub fn show_about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_modal(window, cx, |_, cx| AboutDialog {
            focus_handle: cx.focus_handle(),
            lines: about_lines(),
            copied: false,
        });
    }
}

impl Render for AboutDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let rows = self
            .lines
            .iter()
            .filter(|(_, value)| !value.is_empty())
            .map(|(label, value)| {
                div()
                    .flex()
                    .flex_row()
                    .gap(px(12.))
                    .child(
                        div()
                            .w(px(80.))
                            .flex_none()
                            .text_color(theme.text_muted)
                            .child(*label),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .text_color(theme.text)
                            .child(SharedString::from(value.clone())),
                    )
            });
        div()
            .key_context("AboutDialog")
            .track_focus(&self.focus_handle)
            .debug_selector(|| "about-dialog".into())
            .occlude()
            .w(px(520.))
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
            .on_action(cx.listener(|_, _: &CloseAbout, _, cx| cx.emit(DismissEvent)))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            .child(
                div()
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text)
                    .child(format!("Gleipnir {}", env!("CARGO_PKG_VERSION"))),
            )
            .child(div().flex().flex_col().gap(px(4.)).children(rows))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        about_button(
                            "about-copy",
                            if self.copied { "Copied" } else { "Copy" },
                            &theme,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(this.text()));
                            this.copied = true;
                            cx.notify();
                        })),
                    )
                    .child(
                        about_button("about-close", "Close", &theme)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    ),
            )
    }
}

fn about_button(id: &'static str, text: &'static str, theme: &Theme) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .px(px(14.))
        .py(px(4.))
        .rounded(px(5.))
        .border_1()
        .border_color(theme.border)
        .bg(theme.surface)
        .hover(|s| s.bg(theme.hover))
        .cursor_pointer()
        .child(text)
}

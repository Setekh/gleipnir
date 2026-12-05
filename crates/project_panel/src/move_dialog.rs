//! IntelliJ's Move dialog, for what's dropped onto a folder in the tree: where it's going, and
//! whether the language servers should update what refers to it, before anything moves.

use gleipnir_ui::{Icon, Theme};
use gleipnir_workspace::ModalView;
use gpui::{
    App, Context, DismissEvent, EventEmitter, FocusHandle, Focusable, FontWeight, KeyBinding,
    SharedString, Window, actions, div, prelude::*, px, svg,
};
use std::path::{Path, PathBuf};

actions!(
    move_dialog,
    [ConfirmMove, CancelMove, ToggleUpdateReferences]
);

pub(crate) fn bind_keys(cx: &mut App) {
    let context = Some("MoveDialog");
    cx.bind_keys([
        KeyBinding::new("enter", ConfirmMove, context),
        KeyBinding::new("escape", CancelMove, context),
        KeyBinding::new("space", ToggleUpdateReferences, context),
    ]);
}

type OnConfirm = Box<dyn FnOnce(bool, &mut Window, &mut App)>;

pub struct MoveDialog {
    focus_handle: FocusHandle,
    /// What's moving, as `(from, to)`.
    renames: Vec<(PathBuf, PathBuf)>,
    /// Where they go, as shown: relative to the project.
    target: String,
    /// The servers that would update references, by name. None means no reference to update.
    updaters: Vec<String>,
    update_references: bool,
    on_confirm: Option<OnConfirm>,
}

impl EventEmitter<DismissEvent> for MoveDialog {}
impl ModalView for MoveDialog {}

impl Focusable for MoveDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl MoveDialog {
    pub fn new(
        renames: Vec<(PathBuf, PathBuf)>,
        target: &Path,
        root: Option<&Path>,
        updaters: Vec<String>,
        on_confirm: impl FnOnce(bool, &mut Window, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        let target = match root.and_then(|root| target.strip_prefix(root).ok()) {
            Some(relative) if relative.as_os_str().is_empty() => "the project's root".to_string(),
            Some(relative) => relative.display().to_string(),
            None => target.display().to_string(),
        };
        Self {
            focus_handle: cx.focus_handle(),
            renames,
            target,
            update_references: !updaters.is_empty(),
            updaters,
            on_confirm: Some(Box::new(on_confirm)),
        }
    }

    /// What the dialog asks, as shown, for tests and the driver.
    pub fn question(&self) -> String {
        let what = match self.renames.as_slice() {
            [(from, _)] => {
                let kind = if from.is_dir() { "folder" } else { "file" };
                let name = from.file_name().unwrap_or_default().to_string_lossy();
                format!("{kind} {name}")
            }
            many => format!("{} items", many.len()),
        };
        format!("Move {what} to {}", self.target)
    }

    pub fn can_update_references(&self) -> bool {
        !self.updaters.is_empty()
    }

    pub fn updates_references(&self) -> bool {
        self.update_references
    }

    pub fn toggle_update_references(&mut self, cx: &mut Context<Self>) {
        if self.can_update_references() {
            self.update_references = !self.update_references;
            cx.notify();
        }
    }

    pub fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let update = self.update_references;
        cx.emit(DismissEvent);
        if let Some(on_confirm) = self.on_confirm.take() {
            on_confirm(update, window, cx);
        }
    }
}

impl Render for MoveDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let can_update = self.can_update_references();
        let on = self.update_references;
        let reference_note = if can_update {
            format!("by {}", self.updaters.join(", "))
        } else {
            "No language server here updates references to these files".to_string()
        };
        div()
            .key_context("MoveDialog")
            .track_focus(&self.focus_handle)
            .debug_selector(|| "move-dialog".into())
            .occlude()
            .w(px(460.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(14.))
            .bg(theme.surface_raised)
            .border_1()
            .border_color(theme.border)
            .rounded(px(8.))
            .shadow_lg()
            .text_size(px(theme.ui_font_size))
            .text_color(theme.text)
            .on_action(cx.listener(|this, _: &ConfirmMove, window, cx| this.confirm(window, cx)))
            .on_action(cx.listener(|_, _: &CancelMove, _, cx| cx.emit(DismissEvent)))
            .on_action(cx.listener(|this, _: &ToggleUpdateReferences, _, cx| {
                this.toggle_update_references(cx)
            }))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Move"))
            .child(div().child(self.question()))
            .child(
                div()
                    .id("move-update-references")
                    .debug_selector(|| "move-update-references".into())
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(8.))
                    .when(can_update, |row| row.cursor_pointer())
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_update_references(cx)))
                    .child(
                        div()
                            .mt(px(2.))
                            .size(px(14.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(3.))
                            .border_1()
                            .border_color(if on { theme.accent } else { theme.text_faint })
                            .when(on, |b| {
                                b.bg(theme.accent).child(
                                    svg()
                                        .path(Icon::Check.path())
                                        .size(px(12.))
                                        .text_color(theme.background),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_color(if can_update {
                                        theme.text
                                    } else {
                                        theme.text_faint
                                    })
                                    .child("Update references"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(theme.text_muted)
                                    .child(SharedString::from(reference_note)),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        dialog_button("move-cancel", "Cancel", false, &theme)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    )
                    .child(
                        dialog_button(
                            "move-confirm",
                            if on { "Refactor" } else { "Move" },
                            true,
                            &theme,
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.confirm(window, cx))),
                    ),
            )
    }
}

fn dialog_button(
    id: &'static str,
    text: &'static str,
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
        .when(primary, |b| b.bg(theme.accent).text_color(theme.background))
        .when(!primary, |b| {
            b.bg(theme.surface).hover(|s| s.bg(theme.hover))
        })
        .cursor_pointer()
        .child(text)
}

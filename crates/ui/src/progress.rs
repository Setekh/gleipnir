//! Showing that something is going on: a spinner, and a plain tooltip to say what.

use crate::{Icon, Theme};
use gpui::{
    Animation, AnimationExt as _, AnyView, App, AppContext as _, ElementId, Hsla, IntoElement,
    Render, SharedString, Transformation, Window, div, percentage, prelude::*, px, svg,
};
use std::time::Duration;

/// An arc that turns while something is loading.
pub fn spinner(id: impl Into<ElementId>, size: f32, color: Hsla) -> impl IntoElement {
    svg()
        .path(Icon::TestRunning.path())
        .size(px(size))
        .flex_none()
        .text_color(color)
        .with_animation(
            id,
            // Few frames, as each one redraws the window it's in.
            Animation::new(Duration::from_millis(900))
                .repeat()
                .with_max_fps(15.),
            |svg, delta| svg.with_transformation(Transformation::rotate(percentage(delta))),
        )
}

/// A tooltip of one or more lines of text, for `.tooltip(Tooltip::text(...))`.
pub struct Tooltip {
    text: SharedString,
}

impl Tooltip {
    pub fn text(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
        let text = text.into();
        move |_, cx| cx.new(|_| Tooltip { text: text.clone() }).into()
    }
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>();
        div()
            .max_w(px(480.))
            .px(px(8.))
            .py(px(4.))
            .rounded(px(4.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.surface_raised)
            .shadow_md()
            .text_size(px(12.))
            .text_color(theme.text)
            .flex()
            .flex_col()
            .children(
                self.text
                    .split('\n')
                    .map(|line| div().child(SharedString::from(line.to_string()))),
            )
    }
}

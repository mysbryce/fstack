//! `AgentAvatar` of `components/common/agent-mark.tsx`: a mark in a muted circle, the orchestrator's with a ring around it.

use super::Ui;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// A disc `grow` px wider on every side than the avatar, under the face.
fn disc(size: Pixels, grow: f32, color: Hsla) -> Div {
    div()
        .absolute()
        .top(px(-grow))
        .left(px(-grow))
        .size(size + px(grow * 2.))
        .rounded_full()
        .bg(color)
}

/// `ring-[1.5px] ring-foreground ring-offset-2 ring-offset-background` is two discs beneath the face: a box shadow keeps its
/// element's corner radius as it grows, so a ring made of shadows would turn square.
pub fn avatar(ui: &Ui, size: Pixels, ringed: bool, mark: impl IntoElement) -> Div {
    let tk = ui.tk;
    div()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(size)
        .when(ringed, |d| {
            d.child(disc(size, 3.5, tk.foreground))
                .child(disc(size, 2., tk.background))
        })
        .child(disc(size, 0., tk.muted))
        .child(mark)
}

//! `overflow-y: auto` with the page's scrollbar: a 10px track at the right that takes room only while there is
//! something to scroll, holding a thumb in `--input` (4px wide, rounded, from index.css).

use super::Ui;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// A vertical scroll area that fills its parent. `content` is the scrolled column.
// shortcut: the thumb is drawn but not dragged (the wheel and the keys scroll); drag it when a screen needs it.
#[derive(IntoElement)]
pub struct ScrollY {
    ui: Ui,
    id: SharedString,
    content: AnyElement,
    fill: bool,
    pin: bool,
}

impl ScrollY {
    pub fn new(ui: &Ui, id: impl Into<SharedString>, content: impl IntoElement) -> Self {
        ScrollY {
            ui: ui.clone(),
            id: id.into(),
            content: content.into_any_element(),
            fill: false,
            pin: false,
        }
    }

    /// `h-full`: the area takes its parent's height. Without it the area is as tall as its content, up to what the
    /// parent allows.
    pub fn fill(mut self) -> Self {
        self.fill = true;
        self
    }

    /// Starts at the bottom and stays there while the content grows, until the reader scrolls up by more than 80px.
    pub fn pin_bottom(mut self) -> Self {
        self.pin = true;
        self
    }
}

const TRACK: f32 = 10.;

/// Where a scroll area starts, by its id: what the snapshot tool sets to photograph a screen that is scrolled.
#[derive(Default)]
pub struct ScrollPresets(pub std::collections::HashMap<String, f32>);

impl Global for ScrollPresets {}

impl RenderOnce for ScrollY {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ui = &self.ui;
        let tk = ui.tk;
        let handle = window.use_keyed_state(SharedString::from(format!("{}-scroll", self.id)), cx, |_, _| {
            ScrollHandle::new()
        });
        let handle = handle.read(cx).clone();
        let seen = window.use_keyed_state(SharedString::from(format!("{}-seen", self.id)), cx, |_, _| {
            (px(0.), px(0.))
        });
        let max = handle.max_offset().y;
        let viewport = handle.bounds().size.height;
        let overflow = max > px(1.);
        // The reader was at the bottom of the layout before this one if the offset still sits within 80px of it.
        if self.pin {
            let (before, _) = *seen.read(cx);
            if before + handle.offset().y < px(80.) {
                handle.set_offset(point(px(0.), -max));
            }
        }
        // The layout that decides the track's room is last frame's, so a change draws one more frame.
        if *seen.read(cx) != (max, viewport) {
            seen.update(cx, |s, _| *s = (max, viewport));
            window.on_next_frame(|window, _| window.refresh());
        }
        let applied = window.use_keyed_state(SharedString::from(format!("{}-preset", self.id)), cx, |_, _| false);
        let preset = cx
            .try_global::<ScrollPresets>()
            .and_then(|p| p.0.get(self.id.as_ref()).copied());
        if let Some(want) = preset.filter(|_| overflow && !*applied.read(cx)) {
            applied.update(cx, |a, _| *a = true);
            handle.set_offset(point(px(0.), -px(want).min(max)));
            window.on_next_frame(|window, _| window.refresh());
        }
        let thumb = overflow.then(|| {
            let content = viewport + max;
            let height = (viewport * (viewport / content)).max(px(24.));
            let top = (-handle.offset().y / max) * (viewport - height);
            div()
                .absolute()
                .top(top)
                .right(px(3.))
                .w(px(4.))
                .h(height)
                .rounded_full()
                .bg(tk.input)
        });
        div()
            .flex()
            .min_h_0()
            .min_w_0()
            .w_full()
            .when(self.fill, |d| d.h_full())
            .child(
                div()
                    .id(SharedString::from(format!("{}-scroll", self.id)))
                    .flex_1()
                    .min_w_0()
                    .overflow_y_scroll()
                    .track_scroll(&handle)
                    .child(self.content),
            )
            .when(overflow, |d| {
                d.child(div().relative().flex_none().w(px(TRACK)).h_full().children(thumb))
            })
    }
}

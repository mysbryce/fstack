//! `overflow-y: auto` with the page's scrollbar: a 10px track at the right that takes room only while there is
//! something to scroll, holding a thumb in `--input` (4px wide, rounded, from index.css). `Bar` is that scrollbar for
//! any scroll handle, along either axis.

use super::Ui;
use gpui_kit::base::ScrollbarHandle;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;

/// A vertical scroll area that fills its parent. `content` is the scrolled column.
#[derive(IntoElement)]
pub struct ScrollY {
    ui: Ui,
    id: SharedString,
    content: AnyElement,
    fill: bool,
    pin: bool,
    both: bool,
}

impl ScrollY {
    pub fn new(ui: &Ui, id: impl Into<SharedString>, content: impl IntoElement) -> Self {
        ScrollY {
            ui: ui.clone(),
            id: id.into(),
            content: content.into_any_element(),
            fill: false,
            pin: false,
            both: false,
        }
    }

    /// `overflow: auto`: the content scrolls sideways too, as wide as it needs and at least as wide as the area. The
    /// sideways bar sits at the bottom of the area, however tall the content is.
    pub fn both(mut self) -> Self {
        self.both = true;
        self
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
        let handle = window.use_keyed_state(SharedString::from(format!("{}-scroll", self.id)), cx, |_, _| {
            ScrollHandle::new()
        });
        let handle = handle.read(cx).clone();
        let seen = window.use_keyed_state(SharedString::from(format!("{}-seen", self.id)), cx, |_, _| [px(0.); 4]);
        let (max, viewport) = (handle.max_offset(), handle.bounds().size);
        let overflow = max.y > px(1.);
        let sideways = self.both && max.x > px(1.);
        // The reader was at the bottom of the layout before this one if the offset still sits within 80px of it.
        if self.pin {
            let [before, ..] = *seen.read(cx);
            if before + handle.offset().y < px(80.) {
                handle.set_offset(point(px(0.), -max.y));
            }
        }
        // The layout that decides the track's room is last frame's, so a change draws one more frame.
        let now = [max.y, viewport.height, max.x, viewport.width];
        if *seen.read(cx) != now {
            seen.update(cx, |s, _| *s = now);
            window.on_next_frame(|window, _| window.refresh());
        }
        let applied = window.use_keyed_state(SharedString::from(format!("{}-preset", self.id)), cx, |_, _| false);
        let preset = cx
            .try_global::<ScrollPresets>()
            .and_then(|p| p.0.get(self.id.as_ref()).copied());
        if let Some(want) = preset.filter(|_| overflow && !*applied.read(cx)) {
            applied.update(cx, |a, _| *a = true);
            handle.set_offset(point(px(0.), -px(want).min(max.y)));
            window.on_next_frame(|window, _| window.refresh());
        }
        let bar = |axis, name: &str| Bar::new(ui, format!("{}-{name}", self.id), Rc::new(handle.clone()), axis);
        let scroller = div()
            .id(SharedString::from(format!("{}-scroll", self.id)))
            .min_w_0()
            .track_scroll(&handle);
        let area = if self.both {
            // The content is a row item that is never stretched, so it measures its own height.
            scroller
                .flex()
                .items_start()
                .min_h_0()
                .overflow_scroll()
                .child(div().flex_none().min_w_full().child(self.content))
        } else {
            scroller.flex_1().overflow_y_scroll().child(self.content)
        };
        let root = div()
            .flex()
            .min_h_0()
            .min_w_0()
            .w_full()
            .when(self.fill, |d| d.h_full());
        if !self.both {
            return root
                .child(area)
                .when(overflow, |d| {
                    d.child(
                        div()
                            .relative()
                            .flex_none()
                            .w(px(TRACK))
                            .h_full()
                            .child(bar(Axis::Vertical, "bar")),
                    )
                })
                .into_any_element();
        }
        // Both bars keep to the edges of the box: the sideways one under the area, and a corner where they meet.
        root.child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .child(area)
                .when(sideways, |d| {
                    d.child(
                        div()
                            .relative()
                            .flex_none()
                            .h(px(TRACK))
                            .w_full()
                            .child(bar(Axis::Horizontal, "bar-x")),
                    )
                }),
        )
        .when(overflow, |d| {
            d.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .w(px(TRACK))
                    .child(div().relative().flex_1().min_h_0().child(bar(Axis::Vertical, "bar")))
                    .when(sideways, |d| d.child(div().flex_none().h(px(TRACK)))),
            )
        })
        .into_any_element()
    }
}

/// How much of the viewport a press on the track moves by: Chrome leaves an eighth of it in view.
const PAGE: f32 = 0.875;

/// The thumb on a track of `view`: its length and its distance from the track's start, for content that scrolls `max`
/// more and is scrolled `at`. It is never shorter than 24px.
fn thumb(view: f32, max: f32, at: f32) -> (f32, f32) {
    let len = (view * view / (view + max)).max(24.).min(view);
    (len, (at / max).clamp(0., 1.) * (view - len))
}

/// How far the content is scrolled when the thumb of length `len` has its start at `start` on a track of `view`.
fn scrolled(start: f32, view: f32, max: f32, len: f32) -> f32 {
    if view <= len {
        return 0.;
    }
    (start / (view - len)).clamp(0., 1.) * max
}

/// The scrollbar of the page for `handle`, along `axis`: it fills the 10px track its owner gives it. The thumb is
/// `--input`, `--muted-foreground` under the pointer or while it is dragged; a press on the track outside the thumb
/// moves a page that way. It draws nothing while there is nothing to scroll.
#[derive(IntoElement)]
pub struct Bar {
    ui: Ui,
    id: SharedString,
    handle: Rc<dyn ScrollbarHandle>,
    axis: Axis,
}

impl Bar {
    pub fn new(ui: &Ui, id: impl Into<SharedString>, handle: Rc<dyn ScrollbarHandle>, axis: Axis) -> Self {
        Bar {
            ui: ui.clone(),
            id: id.into(),
            handle,
            axis,
        }
    }
}

/// Scrolls `handle` to `to` px from its start along `axis`, leaving the other axis where it is.
fn go(handle: &dyn ScrollbarHandle, axis: Axis, to: f32) {
    let mut offset = handle.offset();
    match axis {
        Axis::Vertical => offset.y = px(-to),
        Axis::Horizontal => offset.x = px(-to),
    }
    handle.set_offset(offset);
}

impl RenderOnce for Bar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tk = self.ui.tk;
        let Bar { id, handle, axis, .. } = self;
        let along = move |p: Point<Pixels>| {
            f32::from(match axis {
                Axis::Vertical => p.y,
                Axis::Horizontal => p.x,
            })
        };
        let (view, content) = {
            let (view, content) = (handle.viewport_bounds().size, handle.content_size());
            match axis {
                Axis::Vertical => (view.height, content.height),
                Axis::Horizontal => (view.width, content.width),
            }
        };
        let (view, max) = (f32::from(view), f32::from(content - view));
        if max <= 1. {
            return div().into_any_element();
        }
        let key = |what: &str| SharedString::from(format!("{id}-{what}"));
        // Where inside the thumb it was taken, while it is dragged.
        let grab = window.use_keyed_state(key("grab"), cx, |_, _| None::<f32>);
        let track = window.use_keyed_state(key("track"), cx, |_, _| Bounds::<Pixels>::default());
        let (len, start) = thumb(view, max, -along(handle.offset()));
        let group = key("group");
        let lit = tk.muted_foreground;
        let dragged = grab.read(cx).is_some();
        let bar = div()
            .absolute()
            .rounded_full()
            .bg(if dragged { lit } else { tk.input })
            .group_hover(group.clone(), move |s| s.bg(lit));
        let bar = match axis {
            Axis::Vertical => bar.right(px(3.)).w(px(4.)).h_full(),
            Axis::Horizontal => bar.bottom(px(3.)).h(px(4.)).w_full(),
        };
        // The whole 10px of the thumb answers the pointer, as the page's does.
        let grip = div()
            .id(key("thumb"))
            .debug_selector(|| format!("{id}-thumb"))
            .group(group)
            .absolute();
        let grip = match axis {
            Axis::Vertical => grip.top(px(start)).left_0().w_full().h(px(len)),
            Axis::Horizontal => grip.left(px(start)).top_0().h_full().w(px(len)),
        };
        let grip = grip
            .on_mouse_down(MouseButton::Left, {
                let (grab, track) = (grab.clone(), track.clone());
                move |event, window, cx| {
                    let origin = along(track.read(cx).origin);
                    grab.update(cx, |g, _| *g = Some(along(event.position) - origin - start));
                    cx.stop_propagation();
                    window.refresh();
                }
            })
            .child(bar);
        div()
            .id(key("track"))
            .debug_selector(|| format!("{id}-track"))
            .relative()
            .size_full()
            .on_mouse_down(MouseButton::Left, {
                let (track, handle) = (track.clone(), handle.clone());
                move |event, window, cx| {
                    let at = along(event.position) - along(track.read(cx).origin);
                    let page = view * PAGE;
                    let now = -along(handle.offset());
                    go(
                        &*handle,
                        axis,
                        (if at < start { now - page } else { now + page }).clamp(0., max),
                    );
                    window.refresh();
                }
            })
            .child(grip)
            .child(
                canvas(
                    {
                        let track = track.clone();
                        move |bounds, _, cx| track.update(cx, |t, _| *t = bounds)
                    },
                    move |bounds, _, window, _| {
                        // The pointer is followed all over the window while the thumb is held.
                        window.on_mouse_event({
                            let (grab, handle) = (grab.clone(), handle.clone());
                            move |event: &MouseMoveEvent, phase, window, cx| {
                                let Some(held) = *grab.read(cx) else { return };
                                if phase != DispatchPhase::Capture {
                                    return;
                                }
                                if event.dragging() {
                                    let at = along(event.position) - along(bounds.origin) - held;
                                    go(&*handle, axis, scrolled(at, view, max, len));
                                } else {
                                    grab.update(cx, |g, _| *g = None);
                                }
                                cx.stop_propagation();
                                window.refresh();
                            }
                        });
                        window.on_mouse_event(move |event: &MouseUpEvent, _, window, cx| {
                            if event.button == MouseButton::Left && grab.read(cx).is_some() {
                                grab.update(cx, |g, _| *g = None);
                                window.refresh();
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // Explicit, not `super::*`: that brings gpui's `test` attribute, which shadows the built-in.
    use super::{ScrollY, scrolled, thumb};
    use crate::testing;
    use crate::ui::Ui;
    use gpui_kit::{
        Bounds, Context, InteractiveElement as _, IntoElement, Modifiers, MouseButton, ParentElement as _, Pixels,
        Render, Styled as _, TestAppContext, VisualTestContext, Window, div, point, px,
    };
    use std::ops::Deref;

    #[test]
    fn the_thumb_is_as_long_as_the_view_is_of_the_content_and_never_shorter_than_24px() {
        // 100px of a 400px column: a quarter of the track.
        assert_eq!(thumb(100., 300., 0.), (25., 0.));
        assert_eq!(thumb(100., 300., 300.), (25., 75.));
        assert_eq!(thumb(100., 300., 150.), (25., 37.5));
        // A long document keeps a thumb that can be held, and a short scroll keeps it short of the whole track.
        assert_eq!(thumb(100., 100_000., 0.).0, 24.);
        assert_eq!(thumb(10., 5., 0.).0, 10., "it never outgrows a track shorter than 24px");
    }

    #[test]
    fn a_thumb_dragged_to_a_place_scrolls_to_the_matching_offset() {
        assert_eq!(scrolled(0., 100., 300., 25.), 0.);
        assert_eq!(scrolled(75., 100., 300., 25.), 300.);
        assert_eq!(scrolled(37.5, 100., 300., 25.), 150.);
        assert_eq!(scrolled(-20., 100., 300., 25.), 0., "past the start it stops");
        assert_eq!(scrolled(400., 100., 300., 25.), 300., "past the end it stops");
        assert_eq!(
            scrolled(5., 10., 5., 10.),
            0.,
            "a thumb as long as the track does not move"
        );
    }

    /// 300 x 100 box over 600 x 400 of content: both bars show.
    struct Host {
        ui: Option<Ui>,
    }

    impl Render for Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let ui = Ui::new(window, cx);
            self.ui = Some(ui.clone());
            let rows = (0..10).map(|i| {
                let row = div().w(px(600.)).h(px(40.));
                if i == 0 {
                    row.id("first").debug_selector(|| "first".into()).into_any_element()
                } else {
                    row.into_any_element()
                }
            });
            div().size_full().child(
                div()
                    .flex()
                    .w(px(300.))
                    .max_h(px(100.))
                    .overflow_hidden()
                    .child(ScrollY::new(&ui, "t", div().children(rows)).both()),
            )
        }
    }

    fn rig(cx: &mut TestAppContext) -> VisualTestContext {
        testing::init(cx);
        let window = cx.add_window(|_, _| Host { ui: None });
        let mut vcx = VisualTestContext::from_window(*window.deref(), cx);
        // The bars are decided by the layout of the frame before: a few frames settle them.
        for _ in 0..3 {
            vcx.update(|window, _| window.refresh());
            vcx.run_until_parked();
        }
        vcx
    }

    fn bounds(vcx: &mut VisualTestContext, what: &'static str) -> Bounds<Pixels> {
        vcx.debug_bounds(what).unwrap_or_else(|| panic!("{what} is drawn"))
    }

    #[gpui_kit::test]
    fn the_sideways_bar_keeps_to_the_bottom_of_a_box_that_is_taller_than_its_room(cx: &mut TestAppContext) {
        let mut vcx = rig(cx);
        let (across, down) = (bounds(&mut vcx, "t-bar-x-track"), bounds(&mut vcx, "t-bar-track"));
        assert_eq!(across.bottom(), px(100.), "{across:?}");
        assert_eq!(
            (across.left(), across.right()),
            (px(0.), px(290.)),
            "it stops short of the corner"
        );
        assert_eq!((down.top(), down.right()), (px(0.), px(300.)), "{down:?}");
        assert_eq!(down.bottom(), px(90.), "and so does the other, above the corner");
    }

    #[gpui_kit::test]
    fn the_thumb_follows_the_pointer_that_holds_it_and_the_track_pages(cx: &mut TestAppContext) {
        let mut vcx = rig(cx);
        // How far the content is scrolled: where its first row has gone.
        let top = |vcx: &mut VisualTestContext| f32::from(-bounds(vcx, "first").top());
        let max = 400. - 90.;
        assert_eq!(top(&mut vcx), 0.);

        // Held at the middle of the thumb, then taken a third of the way down the track.
        let grip = bounds(&mut vcx, "t-bar-thumb");
        let grab = grip.center();
        vcx.simulate_mouse_down(grab, MouseButton::Left, Modifiers::none());
        vcx.simulate_mouse_move(point(grab.x, grab.y + px(20.)), MouseButton::Left, Modifiers::none());
        let moved = top(&mut vcx);
        assert!(moved > 0., "the content followed the thumb: {moved}");
        // Far past the end of the track, the pointer outside it still holds the thumb: the content is at its end.
        vcx.simulate_mouse_move(point(px(900.), px(900.)), MouseButton::Left, Modifiers::none());
        assert_eq!(top(&mut vcx), max);
        vcx.simulate_mouse_up(point(px(900.), px(900.)), MouseButton::Left, Modifiers::none());
        // Let go, the thumb stays where it was dropped.
        vcx.simulate_mouse_move(point(px(10.), px(10.)), None, Modifiers::none());
        assert_eq!(top(&mut vcx), max);

        // A press on the track above the thumb pages up by 7/8 of the 90px view.
        let track = bounds(&mut vcx, "t-bar-track");
        vcx.simulate_mouse_down(point(track.center().x, px(1.)), MouseButton::Left, Modifiers::none());
        vcx.simulate_mouse_up(point(track.center().x, px(1.)), MouseButton::Left, Modifiers::none());
        // The layout rounds to whole pixels.
        assert!((top(&mut vcx) - (max - 90. * 0.875)).abs() < 1.);
    }
}

//! The page's shadcn primitives (`client/src/components/ui`) and Tailwind sizes, as GPUI elements.
//!
//! GPUI's spacing and text sizes are in rems like Tailwind's, and the window's rem size follows the text-size preference,
//! so `rems(0.875)` here is the page's `text-sm`. Where Tailwind sets a size it sets the line height with it, which `Size`
//! repeats.

mod answer;
pub mod avatar;
mod button;
mod context_menu;
mod dialog;
mod form;
mod lines;
pub mod menu;
mod scroll;
mod select;
mod title_bar;
mod tooltip;

pub use answer::*;
pub use button::*;
pub use context_menu::*;
pub use dialog::*;
pub use form::*;
pub use lines::*;
pub use scroll::*;
pub use select::*;
pub use title_bar::*;
pub use tooltip::*;

use crate::fonts;
use crate::prefs;
use crate::thai::breakable;
use crate::theme::Tokens;
use fstack_core::{AgentKind, Locale, Param, Params, translate};
use gpui_kit::*;

/// What a view needs to paint the page's look: its colors, its rem size, and the language.
#[derive(Clone)]
pub struct Ui {
    pub tk: Tokens,
    /// The root font size in px (the text-size preference).
    pub rem: f32,
    pub locale: Locale,
    pub width: f32,
    /// The window's height under its title bar.
    pub height: f32,
}

/// Tailwind's `text-*` sizes: the font size in rem and the line height that goes with it.
#[derive(Clone, Copy)]
pub enum Size {
    Xs,
    Sm,
    Base,
    Lg,
    X2,
    /// `text-[Nrem]` sets only the size: the line height stays the page's 1.6.
    Rem(f32),
}

impl Size {
    fn rem(self) -> f32 {
        match self {
            Size::Xs => 0.75,
            Size::Sm => 0.875,
            Size::Base => 1.,
            Size::Lg => 1.125,
            Size::X2 => 1.5,
            Size::Rem(r) => r,
        }
    }

    /// The line height in px at a root size. GPUI rounds a line height to whole pixels, and a half pixel in exact arithmetic
    /// (17.5 at the 14px root) lands either side of it from float noise, so it is rounded up here, where the page keeps the half.
    pub fn leading(self, rem: f32) -> Pixels {
        px((self.rem() * rem * self.line_height() + 0.001).round())
    }

    /// The px size whose face to take: `text-xs` at the 20px root has its own, for its line height (tools/fonts.py).
    fn cut(self, rem: f32) -> f32 {
        let px = self.rem() * rem;
        if matches!(self, Size::Xs) && px == 15. {
            15.01
        } else {
            px
        }
    }

    fn line_height(self) -> f32 {
        match self {
            Size::Xs => 1. / 0.75,
            Size::Sm => 1.25 / 0.875,
            Size::Base => 1.5,
            Size::Lg => 1.75 / 1.125,
            Size::X2 => 2. / 1.5,
            Size::Rem(_) => 1.6,
        }
    }
}

/// What GPUI makes of a length: whole pixels, a half toward zero.
fn snap(x: f32) -> f32 {
    (x - 0.501).ceil()
}

/// Lengths in whole pixels that keep the running total of the page's fractional ones. GPUI rounds each length by itself, so a
/// few of them in a row (or a list of rows) end up pixels away from the page's.
pub struct Steps {
    rem: f32,
    half: f32,
    exact: f32,
    given: f32,
}

impl Steps {
    /// The next `n` rem, in the pixels that end where the page's does.
    pub fn next(&mut self, n: f32) -> Pixels {
        self.exact += n * self.rem;
        let whole = (self.exact + self.half).floor() - self.given;
        self.given += whole;
        px(whole)
    }
}

impl Ui {
    pub fn new(window: &Window, cx: &App) -> Self {
        let size = window.viewport_size();
        let mut ui = Ui {
            tk: *cx.global::<Tokens>(),
            rem: window.rem_size().into(),
            locale: prefs::get(cx).locale,
            width: size.width.into(),
            height: 0.,
        };
        ui.height = f32::from(size.height - ui.bar());
        ui
    }

    /// The height of the window's title bar, in whole px, so that what is under it starts on one.
    pub fn bar(&self) -> Pixels {
        px(snap(2.25 * self.rem))
    }

    /// `n` rem in px. GPUI takes a length to whole pixels before it lays anything out, a half toward zero: where lengths add up,
    /// `steps` keeps their total.
    pub fn r(&self, n: f32) -> Pixels {
        px(n * self.rem)
    }

    /// The padding above and below a line of text of `size` that has `n` rem on each side, so that the box ends where the page's
    /// does: `n` and the line height are each a fraction, and rounded by themselves they are a pixel off together.
    pub fn pad_y(&self, n: f32, size: Size) -> (Pixels, Pixels) {
        self.pad_line(n, size.rem() * self.rem * size.line_height(), size.leading(self.rem))
    }

    /// The whole pixels of a one-line text's line height, for text that is put where the page has it: the browser rounds the
    /// space above the glyphs down, and `leading` rounds a half of a line up.
    pub fn whole_line(&self, size: Size) -> Pixels {
        px((size.rem() * self.rem * size.line_height() + 0.001).floor())
    }

    /// What to pad a box `h` rem tall with, above and below, so that centring puts its `whole_line` of text on the page's pixel.
    pub fn settle(&self, h: f32, size: Size) -> (Pixels, Pixels) {
        let room = h * self.rem - size.rem() * self.rem * size.line_height();
        let ours = snap(h * self.rem) - f32::from(self.whole_line(size));
        let off = 2. * (room / 2. + 0.501).floor() - ours;
        (px(off.max(0.)), px((-off).max(0.)))
    }

    /// `pad_y` for a line that is `page` px tall there and `ours` here.
    pub fn pad_line(&self, n: f32, page: f32, ours: Pixels) -> (Pixels, Pixels) {
        let above = (n * self.rem + 0.501).floor();
        let whole = (2. * n * self.rem + page + 0.501).floor();
        (px(above), px(whole - above) - ours)
    }

    /// The same for what is laid out up from a bottom edge, where a half is the other way from the edge.
    pub fn steps_up(&self) -> Steps {
        Steps {
            half: 0.499,
            ..self.steps()
        }
    }

    /// Lengths that follow one another along a row or down a column, from an edge that is on a whole pixel.
    pub fn steps(&self) -> Steps {
        Steps {
            rem: self.rem,
            half: 0.501,
            exact: 0.,
            given: 0.,
        }
    }

    /// The few pixels an inline-flex control adds to its block: the browser sets it on a line, whose strut is taller than
    /// the control's own baseline needs. `px16` is what it measures at the 16px root; it grows with the text size.
    pub fn strut(&self, px16: f32) -> Pixels {
        px(px16 * self.rem / 16.)
    }

    /// The px that lengths of these rems have on the page and not here: GPUI rounds each to whole px before it lays out (a
    /// half goes down), the browser rounds only where a box ends up. At a root of 14, 18 or 20px most are fractions, so rows
    /// drift apart down a list.
    pub fn lost(&self, rems: &[f32]) -> f32 {
        rems.iter().map(|n| n * self.rem).map(|v| v - (v - 0.501).ceil()).sum()
    }

    /// A line height of `n` rem in whole px, a half going up: left to GPUI, float noise sends a half either way.
    pub fn line(&self, n: f32) -> Pixels {
        px((n * self.rem + 0.001).round())
    }

    /// What `line` loses of the page's line height.
    pub fn lost_line(&self, n: f32) -> f32 {
        n * self.rem - f32::from(self.line(n))
    }

    /// Where the browser puts the baseline of `size` text in a line of `line` rem, in px from the line's top: it rounds the
    /// font's ascent and descent to whole px, and the space above them down.
    pub fn baseline(&self, size: Size, line: f32, mono: bool) -> f32 {
        let z = size.rem() * self.rem;
        let [(ascent, descent), _] = fonts::metrics(z, mono);
        let (ascent, descent) = ((ascent * z).round(), (descent * z).round());
        // The page's `text-xs` line is 1.33333 times its text, a hair under the whole number.
        let hair = if matches!(size, Size::Xs) { -0.001 } else { 0.001 };
        // In 64ths of a pixel, cut at each step.
        let line = ((line * self.rem + hair) * 64.).floor();
        let above = ((line - (ascent + descent) * 64.) / 2.).trunc();
        (above / 64.).floor() + ascent
    }

    /// How far `size` text moves in a line of `line` rem to sit on the browser's baseline (negative is up). GPUI rounds the
    /// line, centres the font in it as it is and rounds where that puts the baseline, with a half going up the page.
    pub fn lift(&self, size: Size, line: f32, mono: bool) -> Pixels {
        let z = size.rem() * self.rem;
        let [_, (ascent, descent)] = fonts::metrics(size.cut(self.rem), mono);
        let own = (f32::from(self.line(line)) - (ascent + descent) * z) / 2. + ascent * z;
        px(self.baseline(size, line, mono) - (own - 0.5).ceil())
    }

    /// The page's `rounded-*` corner: `--radius` is 0.75rem, and the scale multiplies it.
    pub fn radius(&self, factor: f32) -> Pixels {
        px(0.75 * self.rem * factor)
    }

    /// Tailwind's breakpoints are in rem of the browser's 16px, not of the page's root size.
    pub fn md(&self) -> bool {
        self.width >= 768.
    }

    pub fn sm(&self) -> bool {
        self.width >= 640.
    }

    pub fn t(&self, key: &str) -> SharedString {
        breakable(&translate(self.locale, key, None)).into_owned().into()
    }

    pub fn tp(&self, key: &str, params: &[(&str, Param)]) -> SharedString {
        let params: Params = params.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect();
        breakable(&translate(self.locale, key, Some(&params)))
            .into_owned()
            .into()
    }

    /// `dark:bg-input/30` on the page's controls, transparent in light mode.
    pub fn control_fill(&self, a: f32) -> Hsla {
        if self.tk.dark {
            self.tk.input.opacity(a)
        } else {
            transparent_black()
        }
    }
}

/// Tailwind text and ring utilities for any styled element.
pub trait Tw: Styled + Sized {
    /// `text-sm` and the like: font size, line height, and the page's sans family cut for that size.
    fn text(self, ui: &Ui, size: Size) -> Self {
        self.text_size(rems(size.rem()))
            .line_height(size.leading(ui.rem))
            .font_family(fonts::sans(size.cut(ui.rem)))
    }

    /// `text-xs leading-relaxed`.
    fn relaxed(self, ui: &Ui) -> Self {
        self.text_size(rems(Size::Xs.rem()))
            .line_height(gpui_kit::relative(1.625))
            .font_family(fonts::sans(Size::Xs.rem() * ui.rem))
    }

    /// `text-*` with `tracking-tight`: the same, in the face whose advances are shortened. SemiBold is the face's only weight.
    fn text_tight(self, ui: &Ui, size: Size) -> Self {
        self.text_size(rems(size.rem()))
            .line_height(size.leading(ui.rem))
            .font_family(fonts::tight(size.rem() * ui.rem))
            .semibold()
    }

    /// `font-mono` at `size`: JetBrains Mono, which has one cut for every size.
    fn mono(self, ui: &Ui, size: Size) -> Self {
        self.text_size(rems(size.rem()))
            .line_height(size.leading(ui.rem))
            .font_family(fonts::MONO)
    }

    /// Text of `size` whose line is `line` rem, on the browser's baseline (`Ui::lift`). For an element that is only words:
    /// a background or a padding of its own would move with them.
    fn lifted(self, ui: &Ui, size: Size, line: f32) -> Self {
        self.relative().top(ui.lift(size, line, false))
    }

    fn lifted_mono(self, ui: &Ui, size: Size, line: f32) -> Self {
        self.relative().top(ui.lift(size, line, true))
    }

    fn medium(self) -> Self {
        self.font_weight(FontWeight(500.))
    }

    fn semibold(self) -> Self {
        self.font_weight(FontWeight(600.))
    }

    /// `ring-N ring-color`: a box shadow with no blur, outside the border box.
    fn ring(self, width: f32, color: Hsla) -> Self {
        self.shadow(vec![ring_shadow(width, color)])
    }
}

impl<T: Styled + Sized> Tw for T {}

/// `ring-3 ring-ring/50` around a box of corner `radius`, as an element laid over it: a box shadow would show through
/// a box with no fill, where the browser clips it to the outside.
pub fn focus_ring(ui: &Ui, radius: Pixels) -> Div {
    div()
        .absolute()
        // Absolute children start at the padding box, inside the 1px border every ring owner has.
        .inset(px(-4.))
        .rounded(radius + px(3.))
        .border_3()
        .border_color(ui.tk.ring.opacity(0.5))
}

/// A handle for a row that is a whole control but no `Button`, and whether the keyboard (not a click) has it, which is when
/// the page's `focus-visible:ring-2 ring-ring` shows. `stop` is whether Tab reaches it; the flag is the handle's, since
/// `tab_stop` on the element only reaches a handle the element made itself.
pub fn key_focus(id: impl Into<ElementId>, stop: bool, window: &mut Window, cx: &mut App) -> (FocusHandle, bool) {
    let focus = window.use_keyed_state((id.into(), "focus"), cx, |_, cx| cx.focus_handle());
    let focus = focus.read(cx).clone().tab_stop(stop);
    let keyed = focus.is_focused(window) && window.last_input_was_keyboard();
    (focus, keyed)
}

/// `ring-2 ring-ring` around a box of corner `radius`, as an element laid over it (see `focus_ring`). `border` is the width of
/// the box's own border, which absolute children start inside of.
pub fn ring_2(ui: &Ui, radius: Pixels, border: f32) -> Div {
    div()
        .absolute()
        .inset(px(-2. - border))
        .rounded(radius + px(2.))
        .border_2()
        .border_color(ui.tk.ring)
}

/// `shadow-md ring-1 ring-foreground/10`: the popover, select list and tooltip's edge.
pub fn popover_shadow(ring: Hsla) -> Vec<BoxShadow> {
    let drop = |y: f32, blur: f32, spread: f32| BoxShadow {
        color: hsla(0., 0., 0., 0.1),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset: false,
    };
    vec![drop(4., 6., -1.), drop(2., 4., -2.), ring_shadow(1., ring)]
}

pub fn ring_shadow(width: f32, color: Hsla) -> BoxShadow {
    BoxShadow {
        color,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(width),
        inset: false,
    }
}

/// A lucide icon from `icons/`, drawn in `color`.
pub fn icon(name: &str, size: Pixels, color: Hsla) -> Svg {
    svg()
        .path(format!("icons/{name}.svg"))
        .size(size)
        .flex_none()
        .text_color(color)
}

/// The page's `AgentMark`: each CLI's logo in one color.
pub fn agent_mark(agent: AgentKind, size: Pixels, color: Hsla) -> Svg {
    icon(agent_icon(agent), size, color)
}

pub fn agent_icon(agent: AgentKind) -> &'static str {
    match agent {
        AgentKind::Claude => "agent-claude",
        AgentKind::Codex => "agent-codex",
        AgentKind::Agy => "agent-agy",
        AgentKind::Api => "agent-api",
    }
}

/// The agent's name as the page prints it.
pub fn agent_name(agent: AgentKind) -> &'static str {
    match agent {
        AgentKind::Claude => "claude",
        AgentKind::Codex => "codex",
        AgentKind::Agy => "agy",
        AgentKind::Api => "api",
    }
}

#[cfg(test)]
mod tests {
    use super::{Locale, Size, Tokens, Ui, px};

    fn at(rem: f32) -> Ui {
        Ui {
            tk: Tokens::default(),
            rem,
            locale: Locale::En,
            width: 1280.,
            height: 800.,
        }
    }

    #[test]
    fn a_baseline_is_where_the_browser_puts_it() {
        // Root size, text, line in rem, mono; then the baseline and how far GPUI is from it.
        let (small, relaxed) = (Size::Rem(0.6875), 0.6875 * 1.625);
        for (rem, size, line, mono, baseline, lift) in [
            (16., Size::Xs, 1., false, 12., 0.),
            (16., small, relaxed, true, 12., -1.),
            (18., small, relaxed, true, 14., 0.),
            // Its face is already a pixel higher (RAISE in tools/fonts.py), so a taller line moves down.
            (20., Size::Xs, 1., false, 14., 0.),
            (20., Size::Xs, 0.75 * 1.625, false, 17., 1.),
            // The font is a hair taller than its line, which moves nothing.
            (20., Size::Xs, 1., true, 15., 0.),
        ] {
            let ui = at(rem);
            assert_eq!(ui.baseline(size, line, mono), baseline, "{rem} {line} {mono}");
            assert_eq!(ui.lift(size, line, mono), px(lift), "{rem} {line} {mono}");
        }
    }

    #[test]
    fn lengths_lose_only_their_fractions() {
        assert_eq!(at(16.).lost(&[0.25, 0.375, 1.75]), 0.);
        // 3.5px is 3 and 5.25px is 5 here.
        assert_eq!(at(14.).lost(&[0.25, 0.375]), 0.75);
        // A line of 17.5px is 18.
        assert_eq!(at(14.).lost_line(1.25), -0.5);
    }

    #[test]
    fn steps_end_where_the_page_does() {
        // 3.5px, 7px and 10.5px down the page: a half goes down from the top, and up from a bottom edge.
        let mut down = at(14.).steps();
        assert_eq!([(); 3].map(|_| down.next(0.25)), [px(4.), px(3.), px(4.)]);
        let mut up = at(14.).steps_up();
        assert_eq!([(); 3].map(|_| up.next(0.25)), [px(3.), px(4.), px(3.)]);
        let mut whole = at(16.).steps();
        assert_eq!([(); 3].map(|_| whole.next(0.25)), [px(4.); 3]);
    }

    #[test]
    fn a_padded_line_is_as_tall_as_the_page_s() {
        // 3.5 + 17.5 + 3.5 is 24.5, where the line itself is 18.
        assert_eq!(at(14.).pad_y(0.25, Size::Sm), (px(4.), px(3.)));
        assert_eq!(at(16.).pad_y(0.25, Size::Sm), (px(4.), px(4.)));
    }
}

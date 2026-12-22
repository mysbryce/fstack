//! `components/ui/button.tsx`: the page's button variants and sizes.

use super::{Size, Tip as _, Tw, Ui};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    Default,
    Outline,
    Ghost,
    /// The answer that takes a risk.
    Danger,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BtnSize {
    Default,
    Xs,
    Sm,
    Icon,
    IconSm,
}

type Click = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// A shadcn `Button`. Children are its label and icons, laid out as the page's inline-flex.
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    ui: Ui,
    variant: Variant,
    size: BtnSize,
    pill: bool,
    full: bool,
    start: bool,
    /// `size-N` on an icon button, in rem.
    dim: Option<f32>,
    fg: Option<Hsla>,
    disabled: bool,
    px: Option<f32>,
    /// `title`.
    tip: Option<SharedString>,
    on_click: Option<Click>,
    children: Vec<AnyElement>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, ui: &Ui) -> Self {
        Button {
            id: id.into(),
            ui: ui.clone(),
            variant: Variant::Default,
            size: BtnSize::Default,
            pill: false,
            full: false,
            start: false,
            dim: None,
            fg: None,
            disabled: false,
            px: None,
            tip: None,
            on_click: None,
            children: Vec::new(),
        }
    }

    pub fn variant(mut self, variant: Variant) -> Self {
        self.variant = variant;
        self
    }

    pub fn size(mut self, size: BtnSize) -> Self {
        self.size = size;
        self
    }

    /// `rounded-full`.
    pub fn pill(mut self) -> Self {
        self.pill = true;
        self
    }

    /// `w-full justify-start`.
    pub fn block_start(mut self) -> Self {
        self.full = true;
        self.start = true;
        self
    }

    /// `px-*` over the size's own, in rem.
    pub fn px(mut self, rem: f32) -> Self {
        self.px = Some(rem);
        self
    }

    /// `size-6` and the like on an icon button.
    pub fn dim(mut self, rem: f32) -> Self {
        self.dim = Some(rem);
        self
    }

    /// The text color of a button in a muted row: the page's ghost button takes its parent's.
    pub fn text_color(mut self, color: Hsla) -> Self {
        self.fg = Some(color);
        self
    }

    /// `title="..."`: the tooltip.
    pub fn tip(mut self, text: impl Into<SharedString>) -> Self {
        self.tip = Some(text.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }
}

impl ParentElement for Button {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ui = &self.ui;
        let tk = ui.tk;
        let (h, gap, px_, text, rounded) = match self.size {
            BtnSize::Default => (2., 0.375, 0.625, Size::Sm, ui.radius(1.)),
            BtnSize::Xs => (1.5, 0.25, 0.5, Size::Xs, ui.radius(0.8).min(px(10.))),
            BtnSize::Sm => (1.75, 0.25, 0.625, Size::Rem(0.8), ui.radius(0.8).min(px(12.))),
            BtnSize::Icon => (2., 0., 0., Size::Sm, ui.radius(1.)),
            BtnSize::IconSm => (1.75, 0., 0., Size::Sm, ui.radius(0.8).min(px(12.))),
        };
        let square = matches!(self.size, BtnSize::Icon | BtnSize::IconSm);
        let h = self.dim.unwrap_or(h);
        let (bg, fg, border, hover_bg) = match self.variant {
            Variant::Default => (
                tk.primary,
                tk.primary_foreground,
                transparent_black(),
                tk.primary.opacity(0.8),
            ),
            Variant::Outline => (
                if tk.dark { tk.input.opacity(0.3) } else { tk.background },
                tk.foreground,
                if tk.dark { tk.input } else { tk.border },
                if tk.dark { tk.input.opacity(0.5) } else { tk.muted },
            ),
            Variant::Ghost => (
                transparent_black(),
                tk.foreground,
                transparent_black(),
                if tk.dark { tk.muted.opacity(0.5) } else { tk.muted },
            ),
            Variant::Danger => (tk.bad, white(), transparent_black(), tk.bad.opacity(0.8)),
        };
        // Muted text on a ghost or outline button is the caller's: `text_color` on the parent wins over `fg`.
        let disabled = self.disabled;
        let focus = window.use_keyed_state((self.id.clone(), "focus"), cx, |_, cx| cx.focus_handle());
        // The flag is the handle's: `tab_stop` on the element only reaches a handle the element made itself.
        let focus = focus.read(cx).clone().tab_stop(!disabled);
        let on_click = self.on_click;
        let tip = self.tip;
        // The page fades a disabled button as a whole. GPUI fades each part on its own, which would wash out the white text
        // of a dark button: its fill is blended into the page's instead.
        let solid = matches!(self.variant, Variant::Default);
        let bg = if disabled && solid {
            tk.background.blend(bg.opacity(0.5))
        } else {
            bg
        };
        let ring = tk.ring;
        let mut across = ui.steps();
        let pad = across.next(self.px.unwrap_or(px_));
        let gap = across.next(gap);
        let pad_end = across.next(self.px.unwrap_or(px_));
        let (above, below) = ui.settle(h, text);
        let radius = if self.pill { px(9999.) } else { rounded };
        // `focus-visible`: the ring of a button shows for the keyboard, not for a click.
        let focused = !disabled && focus.is_focused(window) && window.last_input_was_keyboard();
        // `bg-clip-padding`: the fill stops inside the border, which GPUI's background does not. The fill is a child that
        // fills the padding box, and a hover colors it through the group.
        let group = SharedString::from(format!("{:?}-fill", self.id));
        div()
            .id(self.id)
            .group(group.clone())
            .track_focus(&focus)
            .relative()
            .flex()
            .flex_shrink_0()
            .items_center()
            .when(!self.start, |d| d.justify_center())
            .when(self.full, |d| d.w_full())
            .h(ui.r(h))
            .when(square, |d| d.w(ui.r(h)))
            .gap(gap)
            .pl(pad)
            .pr(pad_end)
            .pt(above)
            .pb(below)
            .rounded(radius)
            .border_1()
            .border_color(if focused { ring } else { border })
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded((radius - px(1.)).max(px(0.)))
                    .bg(bg)
                    .when(!disabled, |d| d.group_hover(group, move |s| s.bg(hover_bg))),
            )
            .text_color(self.fg.unwrap_or(fg))
            .text(ui, text)
            .line_height(ui.whole_line(text))
            .medium()
            .whitespace_nowrap()
            .when(disabled && !solid, |d| d.opacity(0.5))
            .when(!disabled, |d| {
                d.cursor_pointer()
                    .active(|s| s.top(px(1.)))
                    .when_some(on_click, |d, f| d.on_click(f))
                    // A disabled button has `pointer-events-none`, so its `title` never shows.
                    .when_some(tip, |d, text| d.tip(text))
            })
            .children(focused.then(|| super::focus_ring(ui, radius)))
            .children(self.children)
    }
}

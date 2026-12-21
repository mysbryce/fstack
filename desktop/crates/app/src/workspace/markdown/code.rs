//! `.code-block` of `index.css`: a fenced block as a figure with its language and a Copy button over the code, and the
//! page's thin horizontal scrollbar that the code and the tables share.

use super::super::highlight::{Class, Palette, Spans, highlight};
use super::super::select::{Block, Claim, claim, tint};
use crate::fonts;
use crate::theme::Tokens;
use crate::ui::{Bar, Ui, icon};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

/// A fenced block, ready to paint: its text with tabs spread to `tab-size: 2`, cut into lines, and colored when its
/// language is one the page highlights.
#[derive(Debug)]
pub struct Code {
    id: u64,
    lang: Option<SharedString>,
    /// What Copy puts on the clipboard.
    raw: String,
    shown: SharedString,
    lines: Vec<Range<usize>>,
    spans: Option<Spans>,
}

thread_local! {
    static NEXT_ID: Cell<u64> = const { Cell::new(1) };
}

/// `tab-size: 2`: a tab goes to the next multiple of two columns.
fn expand_tabs(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut col = 0;
    for c in text.chars() {
        match c {
            '\t' => {
                let n = 2 - col % 2;
                out.extend(std::iter::repeat_n(' ', n));
                col += n;
            }
            '\n' => {
                out.push(c);
                col = 0;
            }
            _ => {
                out.push(c);
                col += 1;
            }
        }
    }
    out
}

impl Code {
    pub fn new(lang: Option<&str>, value: &str) -> Code {
        let shown = expand_tabs(value);
        let mut lines = Vec::new();
        let mut at = 0;
        for line in shown.split('\n') {
            lines.push(at..at + line.trim_end_matches('\r').len());
            at += line.len() + 1;
        }
        let spans = lang.and_then(|l| highlight(l, &shown));
        Code {
            id: NEXT_ID.with(|n| n.replace(n.get() + 1)),
            lang: lang.map(|l| l.to_owned().into()),
            raw: value.to_owned(),
            shown: shown.into(),
            lines,
            spans,
        }
    }

    /// The figcaption's label.
    pub fn label(&self) -> &str {
        self.lang.as_deref().unwrap_or("text")
    }

    /// The code without the zero-width spaces that break Thai.
    pub fn copy_text(&self) -> String {
        self.raw.replace('\u{200B}', "")
    }

    #[cfg(test)]
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    pub fn is_highlighted(&self) -> bool {
        self.spans.is_some()
    }

    /// The runs of line `n` as `(length, class)`, with `None` for what has no class.
    fn runs(&self, n: usize) -> Vec<(usize, Option<Class>)> {
        let line = self.lines[n].clone();
        let mut runs = Vec::new();
        let mut at = line.start;
        if let Some(spans) = &self.spans {
            let first = spans.partition_point(|(r, _)| r.end <= line.start);
            for (r, class) in spans[first..].iter().take_while(|(r, _)| r.start < line.end) {
                let (s, e) = (r.start.max(line.start), r.end.min(line.end));
                if s > at {
                    runs.push((s - at, None));
                }
                runs.push((e - s, Some(*class)));
                at = e;
            }
        }
        if at < line.end {
            runs.push((line.end - at, None));
        }
        runs
    }
}

/// The figure: caption, then the code under it.
#[derive(IntoElement)]
pub struct CodeBlock {
    ui: Ui,
    id: SharedString,
    code: Rc<Code>,
}

impl CodeBlock {
    pub fn new(ui: &Ui, id: impl Into<SharedString>, code: &Rc<Code>) -> Self {
        CodeBlock {
            ui: ui.clone(),
            id: id.into(),
            code: code.clone(),
        }
    }
}

impl RenderOnce for CodeBlock {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ui = &self.ui;
        let tk = ui.tk;
        let copied = window.use_keyed_state(SharedString::from(format!("{}-copied", self.id)), cx, |_, _| false);
        let done = *copied.read(cx);
        // The caption is `0.75rem` and the code `0.8125rem`; the paddings are in em of each.
        let caption = 0.75 * ui.rem;
        let size = 0.8125 * ui.rem;
        let text = self.code.copy_text();
        // GPUI lays out whole pixels: the paddings are split so that together they are what the page's are, rounded.
        let (cap_top, cap_bottom) = split(0.3 * caption);
        let (pre_top, pre_bottom) = split(0.9 * size);
        let button = div()
            .id(SharedString::from(format!("{}-copy", self.id)))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(0.35 * caption))
            .px(px(0.6 * caption))
            .py(px(0.25 * caption))
            .rounded(px(999.))
            .font_family(fonts::sans(caption))
            .cursor_pointer()
            .hover(move |s| s.bg(tk.accent).text_color(tk.foreground))
            .on_click(move |_, window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                copied.update(cx, |c, cx| {
                    *c = true;
                    cx.notify();
                });
                let copied = copied.clone();
                window
                    .spawn(cx, async move |cx| {
                        cx.background_executor().timer(Duration::from_millis(1500)).await;
                        copied.update(cx, |c, cx| {
                            *c = false;
                            cx.notify();
                        });
                    })
                    .detach();
            })
            .child(
                icon(if done { "check" } else { "copy" }, ui.r(0.8125), tk.muted_foreground).text_color(if done {
                    tk.foreground
                } else {
                    tk.muted_foreground
                }),
            )
            .child(if done { ui.t("md.copied") } else { ui.t("md.copy") });
        div()
            .w_full()
            .border_1()
            .border_color(tk.border)
            .rounded(px(12.))
            .overflow_hidden()
            .bg(tk.surface)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pl(px(0.9 * caption))
                    .pr(px(0.5 * caption))
                    .pt(px(cap_top))
                    .pb(px(cap_bottom))
                    .border_b_1()
                    .border_color(tk.border)
                    .font_family(fonts::MONO)
                    .text_size(px(caption))
                    .line_height(px(1.75 * caption))
                    .text_color(tk.muted_foreground)
                    .child(self.code.label().to_owned())
                    .child(button),
            )
            .child(
                HScroll::new(
                    ui,
                    SharedString::from(format!("{}-pre", self.id)),
                    div().px(px(1.1 * size)).pt(px(pre_top)).pb(px(pre_bottom)).child(
                        CodeLines::new(tk, &self.code, size, 1.65 * size).around(1.8 * size, pre_top + pre_bottom),
                    ),
                )
                .min_full(),
            )
    }
}

/// A padding that is `x` above and below, in whole pixels that add up to `2x` rounded.
fn split(x: f32) -> (f32, f32) {
    let top = x.round();
    (top, (2. * x).round() - top)
}

/// The lines of code as one element that paints only the lines in view.
struct CodeLines {
    code: Rc<Code>,
    px: f32,
    lh: f32,
    /// The padding around it as the page has it and as it is laid out in whole pixels (see `Para::around`).
    around: (f32, f32),
    tk: Tokens,
}

impl CodeLines {
    fn around(mut self, exact: f32, snapped: f32) -> Self {
        self.around = (exact, snapped);
        self
    }

    fn new(tk: Tokens, code: &Rc<Code>, px: f32, lh: f32) -> Self {
        CodeLines {
            code: code.clone(),
            px,
            lh,
            around: (0., 0.),
            tk,
        }
    }
}

fn mono(weight: f32, italic: bool) -> Font {
    let mut f = font(fonts::MONO);
    f.weight = FontWeight(weight);
    if italic {
        f.style = FontStyle::Italic;
    }
    f.features = fonts::features();
    f
}

impl Element for CodeLines {
    type RequestLayoutState = Option<Claim>;
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, Option<Claim>) {
        let (code, size_px, lh, around) = (self.code.clone(), self.px, self.lh, self.around);
        let key = (
            code.id,
            size_px.to_bits(),
            lh.to_bits(),
            around.0.to_bits(),
            around.1.to_bits(),
        );
        let id = window.request_keyed_measured_layout(gpui_kit::Style::default(), key, move |known, _, window, _| {
            let ts = window.text_system();
            let advance = f32::from(
                ts.shape_line("0".into(), px(size_px), &[plain_run(1, black())], None)
                    .width,
            );
            // JetBrains Mono is monospaced: a line of ASCII is as wide as its characters; others are shaped.
            let wide = code
                .lines
                .iter()
                .map(|r| {
                    let line = &code.shown[r.clone()];
                    if line.is_ascii() {
                        line.len() as f32 * advance
                    } else {
                        let run = plain_run(line.len(), black());
                        f32::from(ts.shape_line(line.to_owned().into(), px(size_px), &[run], None).width)
                    }
                })
                .fold(0., f32::max);
            size(
                known.width.unwrap_or(px(wide.ceil())),
                known.height.unwrap_or(px(
                    ((code.lines.len() as f32 * lh + around.0 + 0.5).floor() - around.1).max(0.)
                )),
            )
        });
        (id, claim())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        claim: &mut Option<Claim>,
        window: &mut Window,
        _: &mut App,
    ) -> Option<Hitbox> {
        claim
            .as_ref()
            .map(|_| window.insert_hitbox(bounds, HitboxBehavior::Normal))
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        claim: &mut Option<Claim>,
        area: &mut Option<Hitbox>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let visible = window.content_mask().bounds;
        // A block of the feed is known to the selection whether it is in view or not, so that a selection can pass it.
        if let Some(claim) = claim {
            let lines = Rc::new(Lines {
                code: self.code.clone(),
                px: self.px,
                lh: self.lh,
                origin: bounds.origin,
            });
            claim.show(bounds, window, lines);
        }
        if !bounds.intersects(&visible) {
            return;
        }
        if let Some(area) = area {
            window.set_cursor_style(CursorStyle::IBeam, area);
        }
        let marked = claim.as_ref().and_then(Claim::range);
        let tk = self.tk;
        let palette = Palette::new(tk.dark);
        let base = if self.code.is_highlighted() {
            palette.text
        } else {
            window.text_style().color
        };
        let lh = px(self.lh);
        let first = (((visible.top() - bounds.top()) / lh).floor().max(0.)) as usize;
        let last = ((((visible.bottom() - bounds.top()) / lh).ceil().max(0.)) as usize).min(self.code.lines.len());
        for n in first..last {
            let range = self.code.lines[n].clone();
            let at = point(bounds.left(), bounds.top() + lh * n as f32);
            let runs: Vec<(usize, Option<Class>)> = self.code.runs(n);
            if let Some(tint) = runs.iter().find_map(|(_, c)| c.and_then(|c| c.tint(&palette))) {
                window.paint_quad(fill(Bounds::new(at, size(bounds.size.width, lh)), tint));
            }
            if range.is_empty() {
                if let Some((x0, x1)) = covered(marked, &range, self.code.shown.len(), None, self.px) {
                    window.paint_quad(fill(Bounds::new(at + point(x0, px(0.)), size(x1 - x0, lh)), tint(&tk)));
                }
                continue;
            }
            let text_runs: Vec<TextRun> = runs
                .iter()
                .map(|&(len, class)| match class {
                    Some(c) => TextRun {
                        font: mono(400., c.italic()),
                        ..plain_run(len, c.color(&palette))
                    },
                    None => plain_run(len, base),
                })
                .collect();
            let line = window.text_system().shape_line(
                self.code.shown[range.clone()].to_owned().into(),
                px(self.px),
                &text_runs,
                None,
            );
            if let Some((x0, x1)) = covered(marked, &range, self.code.shown.len(), Some(&line), self.px) {
                window.paint_quad(fill(Bounds::new(at + point(x0, px(0.)), size(x1 - x0, lh)), tint(&tk)));
            }
            line.paint(at, lh, TextAlign::Left, None, window, cx).ok();
        }
    }
}

/// What the selection `marked` covers of the line at `range` in a text of `len` bytes, as the span of x from the line's
/// left, or none. A line break is covered, as a space the width of a character, when the selection goes on past it.
fn covered(
    marked: Option<(usize, usize)>,
    range: &Range<usize>,
    len: usize,
    shaped: Option<&ShapedLine>,
    size_px: f32,
) -> Option<(Pixels, Pixels)> {
    let (a, b) = marked?;
    let (s, e) = (a.max(range.start), b.min(range.end));
    let newline = range.end < len && a <= range.end && range.end < b;
    if s >= e && !newline {
        return None;
    }
    let x = |at: usize| shaped.map_or(px(0.), |line| line.x_for_index(at - range.start));
    let (x0, x1) = if s < e {
        (x(s), x(e))
    } else {
        (x(range.end), x(range.end))
    };
    Some((x0, if newline { x1 + px(size_px * MONO_ADVANCE) } else { x1 }))
}

/// How wide a character of the mono face is, in em.
const MONO_ADVANCE: f32 = 0.6;

/// The code as the selection reads it: a line to each of its own, found by shaping the line a point is on.
struct Lines {
    code: Rc<Code>,
    px: f32,
    lh: f32,
    origin: Point<Pixels>,
}

impl Block for Lines {
    fn text(&self) -> SharedString {
        self.code.shown.clone()
    }

    fn at(&self, p: Point<Pixels>, window: &Window) -> usize {
        let y = f32::from(p.y - self.origin.y);
        if y < 0. {
            return 0;
        }
        let n = (y / self.lh) as usize;
        let Some(range) = self.code.lines.get(n) else {
            return self.code.shown.len();
        };
        if range.is_empty() {
            return range.start;
        }
        let text: SharedString = self.code.shown[range.clone()].to_owned().into();
        let run = plain_run(text.len(), black());
        let line = window.text_system().shape_line(text, px(self.px), &[run], None);
        range.start + line.closest_index_for_x(p.x - self.origin.x)
    }
}

fn plain_run(len: usize, color: Hsla) -> TextRun {
    TextRun {
        len,
        font: mono(400., false),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

/// `overflow-x: auto` with the page's scrollbar: a 10px track under the content that takes room only while there is
/// something to scroll (`Bar`, which also drags).
#[derive(IntoElement)]
pub struct HScroll {
    ui: Ui,
    id: SharedString,
    content: AnyElement,
    /// The content is never narrower than this (a table's columns at their narrowest), but fills the area when it can.
    least: Option<f32>,
    /// The content is as wide as it needs to be, and at least as wide as the area (code).
    min_full: bool,
}

impl HScroll {
    pub fn new(ui: &Ui, id: impl Into<SharedString>, content: impl IntoElement) -> Self {
        HScroll {
            ui: ui.clone(),
            id: id.into(),
            content: content.into_any_element(),
            least: None,
            min_full: false,
        }
    }

    pub fn least(mut self, px: f32) -> Self {
        self.least = Some(px);
        self
    }

    pub fn min_full(mut self) -> Self {
        self.min_full = true;
        self
    }
}

const TRACK: f32 = 10.;

impl RenderOnce for HScroll {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let handle = window.use_keyed_state(SharedString::from(format!("{}-hscroll", self.id)), cx, |_, _| {
            ScrollHandle::new()
        });
        let handle = handle.read(cx).clone();
        let seen = window.use_keyed_state(SharedString::from(format!("{}-hseen", self.id)), cx, |_, _| {
            (px(0.), px(0.))
        });
        let max = handle.max_offset().x;
        let viewport = handle.bounds().size.width;
        let overflow = max > px(1.);
        // The layout that decides the track's room is last frame's, so a change draws one more frame.
        if *seen.read(cx) != (max, viewport) {
            seen.update(cx, |s, _| *s = (max, viewport));
            window.on_next_frame(|window, _| window.refresh());
        }
        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .child(
                div()
                    .id(SharedString::from(format!("{}-hscroll", self.id)))
                    .flex()
                    .w_full()
                    .overflow_x_scroll()
                    .restrict_scroll_to_axis()
                    .track_scroll(&handle)
                    .child(
                        div()
                            .flex_none()
                            .when(self.min_full, |d| d.min_w_full())
                            .when_some(self.least, |d, least| d.w_full().min_w(px(least)))
                            .child(self.content),
                    ),
            )
            .when(overflow, |d| {
                d.child(div().relative().flex_none().w_full().h(px(TRACK)).child(Bar::new(
                    &self.ui,
                    format!("{}-hbar", self.id),
                    Rc::new(handle.clone()),
                    Axis::Horizontal,
                )))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{Class, Code, expand_tabs};

    #[test]
    fn tabs_go_to_the_next_multiple_of_two_columns() {
        assert_eq!(expand_tabs("\ta\tb"), "  a b");
        assert_eq!(expand_tabs("x\ty\n\tz"), "x y\n  z");
    }

    #[test]
    fn a_block_without_a_language_is_text_and_not_colored() {
        let code = Code::new(None, "a b\nc");
        assert_eq!(code.label(), "text");
        assert!(!code.is_highlighted());
        assert_eq!(code.line_count(), 2);
        // An unknown language keeps its name for the caption but is not colored.
        let code = Code::new(Some("brainfuck"), "+");
        assert_eq!(code.label(), "brainfuck");
        assert!(!code.is_highlighted());
    }

    #[test]
    fn a_named_language_is_colored_and_its_runs_cover_each_line() {
        let code = Code::new(Some("ts"), "const a = 1; // c\nlet b");
        assert_eq!(code.label(), "ts");
        assert!(code.is_highlighted());
        let runs = code.runs(0);
        assert_eq!(runs.iter().map(|(n, _)| n).sum::<usize>(), "const a = 1; // c".len());
        assert_eq!(runs[0], (5, Some(Class::Keyword)));
        assert_eq!(runs.last(), Some(&(4, Some(Class::Comment))));
        assert_eq!(code.runs(1).iter().map(|(n, _)| n).sum::<usize>(), "let b".len());
    }

    #[test]
    fn a_span_over_several_lines_is_cut_at_each() {
        let code = Code::new(Some("c"), "/* a\n b */ int");
        assert_eq!(code.runs(0), [(4, Some(Class::Comment))]);
        assert_eq!(
            code.runs(1),
            [(5, Some(Class::Comment)), (1, None), (3, Some(Class::Type))]
        );
    }

    #[test]
    fn copying_drops_zero_width_spaces_and_keeps_the_rest() {
        let code = Code::new(Some("py"), "\tprint(\"ภาษา\u{200B}ไทย\")\n");
        assert_eq!(code.copy_text(), "\tprint(\"ภาษาไทย\")\n");
        // A trailing newline is an empty last line, as the page shows it.
        assert_eq!(code.line_count(), 2);
    }

    #[test]
    fn lines_with_crlf_do_not_carry_the_return() {
        let code = Code::new(None, "a\r\nb");
        assert_eq!(code.lines[0], 0..1);
    }
}

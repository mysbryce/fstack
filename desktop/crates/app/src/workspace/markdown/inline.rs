//! The text inside one block of Markdown, laid out by hand. GPUI's text cannot pad or round a run's background and
//! draws an underline where the font puts it, and the page's inline code is a chip and its links are underlined 3px
//! below the baseline. So a paragraph is words, each measured once and wrapped here, and one element paints them all.

use super::super::select::{Block, Claim, claim, tint};
use crate::fonts;
use crate::theme::Tokens;
use gpui_kit::*;
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;

/// How a stretch of text looks.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct Look {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    /// `code`: a chip in the mono face.
    pub code: bool,
    /// Which link of the document it belongs to.
    pub link: Option<u32>,
}

/// What the parser reads out of a block, before it is cut into words.
pub enum Piece {
    Text(String, Look),
    /// A hard line break (`<br>`).
    Break,
    /// A task list's checkbox.
    Check(bool),
}

#[derive(Clone, Debug)]
struct Frag {
    text: SharedString,
    style: Look,
    check: Option<bool>,
    /// Which `Piece` it came from: a chip ends where the piece does.
    piece: u32,
    /// The first and the last fragment of a chip carry its padding and border.
    left: bool,
    right: bool,
}

/// What follows a word.
#[derive(Clone, Copy, PartialEq, Hash, Debug)]
enum Gap {
    /// A place a line may break, with no space (a zero-width space, after a `/`, between Thai words).
    Zero,
    /// A space, in the style of the text it was in.
    Space(Look),
    Break,
}

/// Text with no place to break inside: one or more fragments, as in `a**b**`.
#[derive(Debug)]
struct Word {
    frags: Vec<Frag>,
    gap: Gap,
}

/// One block's text, cut into words. Made once per document and kept with it; `id` is a hash of its words.
#[derive(Debug)]
pub struct Inline {
    id: u64,
    words: Vec<Word>,
    has_links: bool,
}

struct Builder {
    words: Vec<Word>,
    cur: Vec<Frag>,
    buf: String,
    style: Look,
    piece: u32,
}

impl Builder {
    fn flush(&mut self) {
        if !self.buf.is_empty() {
            self.cur.push(Frag {
                text: std::mem::take(&mut self.buf).into(),
                style: self.style,
                check: None,
                piece: self.piece,
                left: false,
                right: false,
            });
        }
    }

    fn close(&mut self, gap: Gap) {
        self.flush();
        if !self.cur.is_empty() {
            self.words.push(Word {
                frags: std::mem::take(&mut self.cur),
                gap,
            });
        } else if let Some(last) = self.words.last_mut()
            && (gap == Gap::Break || (matches!(gap, Gap::Space(_)) && last.gap == Gap::Zero))
        {
            // Spaces after a space collapse; a space after a break opportunity is the gap there.
            last.gap = gap;
        }
    }

    fn text(&mut self, text: &str, style: Look) {
        self.flush();
        self.style = style;
        self.piece += 1;
        let mut chars = text.chars().peekable();
        let mut prev = None;
        while let Some(c) = chars.next() {
            match c {
                ' ' | '\n' | '\t' | '\r' => self.close(Gap::Space(style)),
                '\u{200B}' => self.close(Gap::Zero),
                _ => {
                    self.buf.push(c);
                    // UAX 14: a line may break after `/` before a letter, and after a hyphen between letters.
                    let next = chars.peek().is_some_and(|n| n.is_alphabetic());
                    if next && (c == '/' || (c == '-' && prev.is_some_and(char::is_alphabetic))) {
                        self.close(Gap::Zero);
                    }
                }
            }
            prev = Some(c);
        }
        self.flush();
    }
}

impl Inline {
    pub fn new(pieces: &[Piece]) -> Inline {
        let mut b = Builder {
            words: Vec::new(),
            cur: Vec::new(),
            buf: String::new(),
            style: Look::default(),
            piece: 0,
        };
        for piece in pieces {
            match piece {
                Piece::Text(text, style) => b.text(text, *style),
                Piece::Break => b.close(Gap::Break),
                Piece::Check(checked) => {
                    b.close(Gap::Zero);
                    b.piece += 1;
                    b.cur.push(Frag {
                        text: SharedString::default(),
                        style: Look::default(),
                        check: Some(*checked),
                        piece: b.piece,
                        left: false,
                        right: false,
                    });
                    b.close(Gap::Space(Look::default()));
                }
            }
        }
        b.close(Gap::Zero);
        let mut words = b.words;
        // A chip's edges: the fragments where its piece starts and ends.
        let order: Vec<(usize, usize)> = (0..words.len())
            .flat_map(|w| (0..words[w].frags.len()).map(move |f| (w, f)))
            .collect();
        for (n, &(w, f)) in order.iter().enumerate() {
            let piece = words[w].frags[f].piece;
            let before = n.checked_sub(1).map(|p| order[p]).map(|(w, f)| words[w].frags[f].piece);
            let after = order.get(n + 1).map(|&(w, f)| words[w].frags[f].piece);
            let frag = &mut words[w].frags[f];
            frag.left = frag.style.code && before != Some(piece);
            frag.right = frag.style.code && after != Some(piece);
        }
        // The last word's gap hangs off the end of the block: drop it.
        if let Some(last) = words.last_mut()
            && last.gap != Gap::Break
        {
            last.gap = Gap::Zero;
        }
        let has_links = words.iter().any(|w| w.frags.iter().any(|f| f.style.link.is_some()));
        // What the words say, so a paragraph that comes back unchanged (a streaming reply, the next frame's parse) keeps
        // the widths measured for it.
        let mut hasher = DefaultHasher::new();
        for word in &words {
            for f in &word.frags {
                (&*f.text, f.style, f.check, f.left, f.right).hash(&mut hasher);
            }
            word.gap.hash(&mut hasher);
        }
        let id = hasher.finish();
        Inline { id, words, has_links }
    }

    /// The text as it reads, for tests and for what a link says.
    #[cfg(test)]
    pub fn plain(&self) -> String {
        let mut out = String::new();
        for word in &self.words {
            for frag in &word.frags {
                match frag.check {
                    Some(true) => out.push_str("[x]"),
                    Some(false) => out.push_str("[ ]"),
                    None => out.push_str(&frag.text),
                }
            }
            match word.gap {
                Gap::Space(_) => out.push(' '),
                Gap::Break => out.push('\n'),
                Gap::Zero => {}
            }
        }
        out
    }

    /// How many words it is cut into, and how many of its pieces are chips.
    #[cfg(test)]
    pub fn counts(&self) -> (usize, usize) {
        let chips = self.words.iter().flat_map(|w| &w.frags).filter(|f| f.left).count();
        (self.words.len(), chips)
    }
}

/// The size and weight a block sets its text in; code and the other styles follow from it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Face {
    pub px: f32,
    /// `font-weight: 600` on the whole block (a heading, a table's header).
    pub bold: bool,
}

#[derive(Clone, Copy, PartialEq, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

const CODE_SCALE: f32 = 0.86;
/// `0.4em` of the chip's own size, and its 1px border.
const CHIP_BORDER: f32 = 1.;
const CHIP_PAD: f32 = 0.4;
const CHIP_PAD_V: f32 = 0.08;
const CHIP_RADIUS: f32 = 6.;
/// The checkbox: its 4px left margin, its 13px, and `margin-right: 0.5em`.
const CHECK_SIZE: f32 = 13.;
const CHECK_MARGIN: f32 = 4.;
const UNDERLINE_OFFSET: f32 = 3.;

fn face_font(style: Look, face: Face) -> (Font, f32) {
    let size = if style.code { face.px * CODE_SCALE } else { face.px };
    let mut f = font(if style.code {
        SharedString::from(fonts::MONO)
    } else {
        fonts::sans(face.px)
    });
    f.weight = FontWeight(if style.bold || face.bold { 600. } else { 400. });
    if style.italic {
        f.style = FontStyle::Italic;
    }
    f.features = fonts::features();
    (f, size)
}

fn shape(window: &Window, text: SharedString, style: Look, face: Face, color: Hsla) -> ShapedLine {
    let (font, size) = face_font(style, face);
    let run = TextRun {
        len: text.len(),
        font,
        color,
        background_color: None,
        underline: None,
        strikethrough: style.strike.then(|| StrikethroughStyle {
            thickness: px(1.),
            color: None,
        }),
    };
    window.text_system().shape_line(text, px(size), &[run], None)
}

/// What the layout of a face needs from the font: whole pixels for ascent and descent as the browser takes them.
#[derive(Clone, Copy, Debug)]
pub struct Metrics {
    pub ascent: f32,
    pub descent: f32,
    chip_ascent: f32,
    chip_descent: f32,
    chip_pad: f32,
    /// The advance of a plain space.
    pub space: f32,
}

pub fn metrics(window: &Window, face: Face) -> Metrics {
    let ts = window.text_system();
    let measure = |style: Look| {
        let (font, size) = face_font(style, face);
        let id = ts.resolve_font(&font);
        (
            f32::from(ts.ascent(id, px(size))).round(),
            f32::from(ts.descent(id, px(size))).abs().round(),
        )
    };
    let (ascent, descent) = measure(Look::default());
    let (chip_ascent, chip_descent) = measure(Look {
        code: true,
        ..Look::default()
    });
    Metrics {
        ascent,
        descent,
        chip_ascent,
        chip_descent,
        chip_pad: CHIP_BORDER + CHIP_PAD * face.px * CODE_SCALE,
        space: f32::from(shape(window, " ".into(), Look::default(), face, black()).width),
    }
}

/// A word's measured widths, in px.
struct WordM {
    w: f32,
    gap: f32,
    /// Each fragment's width with its chip padding.
    parts: Vec<f32>,
}

/// A block's words at one size.
struct Measured {
    words: Vec<WordM>,
    metrics: Metrics,
    /// The lines of the last width asked for: the next frame asks the same.
    last: RefCell<Option<(u32, Rc<Vec<Line>>)>>,
}

/// The widths of `inline`'s words, given the width of a fragment's text and of a space in a style.
fn measure_words(
    inline: &Inline,
    metrics: &Metrics,
    face: Face,
    text: &dyn Fn(&Frag) -> f32,
    space: &mut dyn FnMut(Look) -> f32,
) -> Vec<WordM> {
    inline
        .words
        .iter()
        .map(|word| {
            let parts: Vec<f32> = word
                .frags
                .iter()
                .map(|f| match f.check {
                    Some(_) => CHECK_MARGIN + CHECK_SIZE + face.px * 0.5,
                    None => {
                        text(f)
                            + if f.left { metrics.chip_pad } else { 0. }
                            + if f.right { metrics.chip_pad } else { 0. }
                    }
                })
                .collect();
            let gap = match word.gap {
                Gap::Space(style) => space(style),
                Gap::Zero | Gap::Break => 0.,
            };
            WordM {
                w: parts.iter().sum(),
                gap,
                parts,
            }
        })
        .collect()
}

thread_local! {
    static MEASURED: RefCell<HashMap<(u64, u32, bool), Rc<Measured>>> = RefCell::new(HashMap::new());
}

fn measured(window: &Window, inline: &Inline, face: Face) -> Rc<Measured> {
    let key = (inline.id, face.px.to_bits(), face.bold);
    if let Some(m) = MEASURED.with(|c| c.borrow().get(&key).cloned()) {
        return m;
    }
    let metrics = metrics(window, face);
    let mut spaces: HashMap<Look, f32> = HashMap::new();
    let words = measure_words(
        inline,
        &metrics,
        face,
        &|f| f32::from(shape(window, f.text.clone(), f.style, face, black()).width),
        &mut |style| {
            *spaces
                .entry(style)
                .or_insert_with(|| f32::from(shape(window, " ".into(), style, face, black()).width))
        },
    );
    let m = Rc::new(Measured {
        words,
        metrics,
        last: RefCell::new(None),
    });
    MEASURED.with(|c| {
        let mut c = c.borrow_mut();
        // shortcut: the whole cache is dropped at 4k blocks, about a minute of streaming, since each new word leaves one.
        // What is on screen is then measured again once.
        if c.len() > 4_000 {
            c.clear();
        }
        c.insert(key, m.clone());
    });
    m
}

/// A piece of a word on a line. A word wider than the line is cut into several, each with its own text.
struct Item {
    x: f32,
    w: f32,
    word: usize,
    frag: usize,
    /// The part of the fragment's text this item holds, when it is a cut.
    cut: Option<Range<usize>>,
    left: bool,
    right: bool,
    /// The last piece of its fragment: the word's gap follows it.
    last: bool,
}

#[derive(Default)]
struct Line {
    items: Vec<Item>,
    /// Without the space that hangs off its end.
    w: f32,
}

/// Greedy line breaking as CSS does it, with `overflow-wrap: anywhere` for a word wider than the line. With no `width`
/// the text is as wide as it is, broken only where it says so. `advances` gives, for a fragment, how far each of its
/// characters ends from its start: a cut word is cut where those fit.
fn wrap(inline: &Inline, m: &Measured, width: Option<f32>, advances: &dyn Fn(&Frag) -> Vec<f32>) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut line = Line::default();
    let mut gap = 0.;
    let pad = m.metrics.chip_pad;
    for (wi, (word, wm)) in inline.words.iter().zip(&m.words).enumerate() {
        let mut start = if line.items.is_empty() { 0. } else { line.w + gap };
        if width.is_some_and(|w| start + wm.w > w + 0.01) && !line.items.is_empty() {
            lines.push(std::mem::take(&mut line));
            start = 0.;
        }
        let mut x = start;
        for (fi, frag) in word.frags.iter().enumerate() {
            let part = wm.parts[fi];
            let fits = width.is_none_or(|w| x + part <= w + 0.01);
            if fits || frag.check.is_some() {
                line.items.push(Item {
                    x,
                    w: part,
                    word: wi,
                    frag: fi,
                    cut: None,
                    left: frag.left,
                    right: frag.right,
                    last: true,
                });
                x += part;
                line.w = x;
                continue;
            }
            // Wider than what is left of the line, and the word cannot go on a line of its own: cut it at the
            // characters that fit.
            let limit = width.unwrap_or(f32::MAX);
            let ends: Vec<usize> = frag.text.char_indices().map(|(b, c)| b + c.len_utf8()).collect();
            let xs = advances(frag);
            let n = ends.len();
            let mut from = 0;
            while from < n {
                let edge_l = from == 0 && frag.left;
                let room = limit - x - if edge_l { pad } else { 0. };
                let base = if from == 0 { 0. } else { xs[from - 1] };
                let fit = |to: usize| xs[to - 1] - base + if frag.right && to == n { pad } else { 0. } <= room + 0.01;
                let mut to = (from + 1..=n).take_while(|&t| fit(t)).last().unwrap_or(from);
                if to == from {
                    if !line.items.is_empty() && x > 0. {
                        lines.push(std::mem::take(&mut line));
                        x = 0.;
                        continue;
                    }
                    // Nothing fits even alone: one character overflows rather than none being placed.
                    to = from + 1;
                }
                let edge_r = frag.right && to == n;
                let w = xs[to - 1] - base + if edge_l { pad } else { 0. } + if edge_r { pad } else { 0. };
                line.items.push(Item {
                    x,
                    w,
                    word: wi,
                    frag: fi,
                    cut: Some(if from == 0 { 0 } else { ends[from - 1] }..ends[to - 1]),
                    left: edge_l,
                    right: edge_r,
                    last: to == n,
                });
                x += w;
                line.w = x;
                from = to;
                if from < n {
                    lines.push(std::mem::take(&mut line));
                    x = 0.;
                }
            }
        }
        gap = wm.gap;
        if word.gap == Gap::Break {
            lines.push(std::mem::take(&mut line));
            gap = 0.;
        }
    }
    if !line.items.is_empty() {
        lines.push(line);
    }
    lines
}

fn lines_for(window: &Window, inline: &Inline, m: &Measured, face: Face, width: Option<f32>) -> Rc<Vec<Line>> {
    let key = width.map_or(u32::MAX, f32::to_bits);
    if let Some((k, lines)) = m.last.borrow().as_ref()
        && *k == key
    {
        return lines.clone();
    }
    let advances = |frag: &Frag| {
        let shaped = shape(window, frag.text.clone(), frag.style, face, black());
        frag.text
            .char_indices()
            .map(|(b, c)| f32::from(shaped.x_for_index(b + c.len_utf8())))
            .collect()
    };
    let lines = Rc::new(wrap(inline, m, width, &advances));
    *m.last.borrow_mut() = Some((key, lines.clone()));
    lines
}

/// What GPUI makes of an authored length: whole pixels, a half going toward zero.
pub fn snap(x: f32) -> f32 {
    if (x.fract().abs() - 0.5).abs() < 1e-4 {
        x.trunc()
    } else {
        x.round()
    }
}

/// Whether a link may be handed to the system: an agent writes these, so `file:` and script addresses stay shut.
fn opens(url: &str) -> bool {
    let url = url.trim().to_ascii_lowercase();
    ["http://", "https://", "mailto:"].iter().any(|s| url.starts_with(s))
}

/// The narrowest the text can be set without cutting a word, and the widest it ever needs: a table column's bounds.
pub fn content_widths(window: &Window, inline: &Inline, face: Face) -> (f32, f32) {
    let m = measured(window, inline, face);
    let narrow = m.words.iter().map(|w| w.w).fold(0., f32::max);
    let wide = lines_for(window, inline, &m, face, None)
        .iter()
        .map(|l| l.w)
        .fold(0., f32::max);
    (narrow.ceil(), wide.ceil())
}

/// The block's paragraph as an element: as wide as its container, as tall as its lines.
pub struct Para {
    inline: Rc<Inline>,
    links: Rc<Vec<SharedString>>,
    face: Face,
    /// The line height in px.
    lh: f32,
    /// The padding and border around it that the page lays out in fractions and GPUI in whole pixels: what the page
    /// makes of them, and what GPUI will. The height is rounded with them, so that the block ends where the page's does.
    around: (f32, f32),
    tk: Tokens,
    align: Align,
}

impl Para {
    pub fn new(tk: Tokens, inline: &Rc<Inline>, links: &Rc<Vec<SharedString>>, face: Face, lh: f32) -> Self {
        Para {
            inline: inline.clone(),
            links: links.clone(),
            face,
            lh,
            around: (0., 0.),
            tk,
            align: Align::Left,
        }
    }

    pub fn around(mut self, exact: f32, snapped: f32) -> Self {
        self.around = (exact, snapped);
        self
    }

    pub fn align(mut self, align: Align) -> Self {
        self.align = align;
        self
    }
}

impl Element for Para {
    type RequestLayoutState = Option<Claim>;
    type PrepaintState = (Option<Hitbox>, Vec<(Hitbox, SharedString)>);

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
        let (inline, face, lh) = (self.inline.clone(), self.face, self.lh);
        let around = self.around;
        let key = (
            inline.id,
            face.px.to_bits(),
            face.bold,
            lh.to_bits(),
            around.0.to_bits(),
            around.1.to_bits(),
        );
        let id = window.request_keyed_measured_layout(
            gpui_kit::Style::default(),
            key,
            move |known, available, window, _| {
                let m = measured(window, &inline, face);
                let narrow = m.words.iter().map(|w| w.w).fold(0., f32::max);
                let width = known.width.map(f32::from).or(match available.width {
                    AvailableSpace::Definite(w) => Some(f32::from(w)),
                    AvailableSpace::MinContent => Some(narrow.ceil()),
                    AvailableSpace::MaxContent => None,
                });
                let lines = lines_for(window, &inline, &m, face, width);
                let wide = lines.iter().map(|l| l.w).fold(0., f32::max);
                size(
                    known.width.unwrap_or(px(wide.ceil())),
                    known.height.unwrap_or(px(
                        ((lines.len() as f32 * lh + around.0 + 0.5).floor() - around.1).max(0.)
                    )),
                )
            },
        );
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
    ) -> Self::PrepaintState {
        let area = claim
            .as_ref()
            .map(|_| window.insert_hitbox(bounds, HitboxBehavior::Normal));
        if !self.inline.has_links {
            return (area, Vec::new());
        }
        let m = measured(window, &self.inline, self.face);
        let lines = lines_for(window, &self.inline, &m, self.face, Some(bounds.size.width.into()));
        let mut out = Vec::new();
        for (n, line) in lines.iter().enumerate() {
            let dx = self.offset(line.w, bounds.size.width.into());
            for (x0, x1, link) in self.links_of(line) {
                let top = bounds.origin.y + px(n as f32 * self.lh);
                let area = Bounds::new(
                    point(bounds.origin.x + px(dx + x0), top),
                    size(px(x1 - x0), px(self.lh)),
                );
                if let Some(url) = self.links.get(link as usize) {
                    out.push((window.insert_hitbox(area, HitboxBehavior::Normal), url.clone()));
                }
            }
        }
        (area, out)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        claim: &mut Option<Claim>,
        (area, links): &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let visible = window.content_mask().bounds;
        // A block of the feed is known to the selection whether it is in view or not, so that a selection can pass it.
        if claim.is_none() && !bounds.intersects(&visible) {
            return;
        }
        let m = measured(window, &self.inline, self.face);
        let width: f32 = bounds.size.width.into();
        let lines = lines_for(window, &self.inline, &m, self.face, Some(width));
        let laid = claim.as_ref().map(|claim| {
            let laid = Rc::new(Laid {
                inline: self.inline.clone(),
                lines: lines.clone(),
                face: self.face,
                lh: self.lh,
                chip_pad: m.metrics.chip_pad,
                origin: bounds.origin,
                width,
                align: self.align,
                plain: OnceCell::new(),
            });
            claim.show(bounds, window, laid.clone());
            (claim.range(), laid)
        });
        if !bounds.intersects(&visible) {
            return;
        }
        if let Some(area) = area {
            window.set_cursor_style(CursorStyle::IBeam, area);
        }
        let marked = laid.and_then(|(range, laid)| range.map(|(a, b)| laid.rects(a, b, window)));
        let color = window.text_style().color;
        let (lh, face, tk) = (self.lh, self.face, self.tk);
        let mt = m.metrics;
        for (n, line) in lines.iter().enumerate() {
            let top = bounds.origin.y + px(n as f32 * lh);
            if top + px(lh) < visible.top() || top > visible.bottom() {
                continue;
            }
            let left = bounds.origin.x + px(self.offset(line.w, width));
            // The baseline every box of the line sits on: the strut's, with the leading shared above and below.
            let base = top + px((lh - (mt.ascent + mt.descent)) / 2. + mt.ascent);
            self.paint_chips(line, left, base, &m, window);
            for (_, shade) in marked.iter().flatten().filter(|(i, _)| *i == n) {
                window.paint_quad(fill(*shade, tint(&tk)));
            }
            self.paint_checks(line, left, base, window, cx, &tk);
            self.paint_text(line, point(left, base), &m, color, window, cx);
            let thickness = (face.px / 15.).round().max(1.);
            for (x0, x1, _) in self.links_of(line) {
                let at = point(left + px(x0), base + px(UNDERLINE_OFFSET));
                window.paint_quad(fill(
                    Bounds::new(at, size(px(x1 - x0), px(thickness))),
                    tk.muted_foreground,
                ));
            }
        }
        for (hitbox, url) in links.iter() {
            window.set_cursor_style(CursorStyle::PointingHand, hitbox);
            let (hitbox, url) = (hitbox.clone(), url.clone());
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble && event.button == MouseButton::Left && hitbox.is_hovered(window) {
                    if opens(&url) {
                        cx.open_url(&url);
                    }
                    cx.stop_propagation();
                }
            });
        }
    }
}

impl Para {
    /// Where a line of `w` starts in a container of `width`.
    fn offset(&self, w: f32, width: f32) -> f32 {
        align_offset(self.align, w, width)
    }

    fn frag(&self, item: &Item) -> &Frag {
        &self.inline.words[item.word].frags[item.frag]
    }

    /// The runs of one link on a line, as `(x0, x1, link)`.
    fn links_of(&self, line: &Line) -> Vec<(f32, f32, u32)> {
        let mut out: Vec<(f32, f32, u32)> = Vec::new();
        for item in &line.items {
            let Some(link) = self.frag(item).style.link else {
                continue;
            };
            match out.last_mut() {
                Some(last) if last.2 == link => last.1 = item.x + item.w,
                _ => out.push((item.x, item.x + item.w, link)),
            }
        }
        out
    }

    /// Each chip on the line, from its first piece to its last: a chip that wraps is cut open at the edges of the cut.
    fn paint_chips(&self, line: &Line, left: Pixels, base: Pixels, m: &Measured, window: &mut Window) {
        let mt = m.metrics;
        let pad_v = CHIP_PAD_V * self.face.px * CODE_SCALE;
        let top = base - px(mt.chip_ascent + pad_v + CHIP_BORDER);
        let height = px(mt.chip_ascent + mt.chip_descent + 2. * (pad_v + CHIP_BORDER));
        let mut open: Option<(f32, bool)> = None;
        let mut end = 0.;
        let close = |from: (f32, bool), to: f32, right: bool, window: &mut Window| {
            let r = px(CHIP_RADIUS);
            let edge = |on: bool| if on { px(CHIP_BORDER) } else { px(0.) };
            window.paint_quad(quad(
                Bounds::new(point(left + px(from.0), top), size(px(to - from.0), height)),
                Corners {
                    top_left: if from.1 { r } else { px(0.) },
                    bottom_left: if from.1 { r } else { px(0.) },
                    top_right: if right { r } else { px(0.) },
                    bottom_right: if right { r } else { px(0.) },
                },
                self.tk.muted,
                Edges {
                    top: px(CHIP_BORDER),
                    bottom: px(CHIP_BORDER),
                    left: edge(from.1),
                    right: edge(right),
                },
                self.tk.border,
                BorderStyle::Solid,
            ));
        };
        for item in &line.items {
            if !self.frag(item).style.code {
                if let Some(from) = open.take() {
                    close(from, end, false, window);
                }
                continue;
            }
            let from = *open.get_or_insert((item.x, item.left));
            end = item.x + item.w;
            if item.right {
                open = None;
                close(from, end, true, window);
            }
        }
        if let Some(from) = open {
            close(from, end, false, window);
        }
    }

    fn paint_checks(&self, line: &Line, left: Pixels, base: Pixels, window: &mut Window, cx: &mut App, tk: &Tokens) {
        for item in &line.items {
            let Some(checked) = self.frag(item).check else {
                continue;
            };
            // `vertical-align: -1px` on a box with 3px margins above and below it.
            let at = point(left + px(item.x + CHECK_MARGIN), base - px(CHECK_SIZE + 2.));
            let area = Bounds::new(at, size(px(CHECK_SIZE), px(CHECK_SIZE)));
            let fill_color = if checked {
                tk.foreground.opacity(0.5)
            } else {
                tk.muted_foreground.opacity(0.15)
            };
            window.paint_quad(quad(
                area,
                px(2.),
                fill_color,
                px(1.),
                tk.muted_foreground.opacity(0.5),
                BorderStyle::Solid,
            ));
            if checked {
                let inner = Bounds::new(
                    at + point(px(1.5), px(1.5)),
                    size(px(CHECK_SIZE - 3.), px(CHECK_SIZE - 3.)),
                );
                window
                    .paint_svg(
                        inner,
                        "icons/check.svg".into(),
                        None,
                        TransformationMatrix::default(),
                        tk.background,
                        cx,
                    )
                    .ok();
            }
        }
    }

    /// The text of a line, a shaped line for each stretch of it that is not a chip.
    fn paint_text(&self, line: &Line, at: Point<Pixels>, m: &Measured, color: Hsla, window: &mut Window, cx: &mut App) {
        let face = self.face;
        let lh = px(self.lh);
        let mut i = 0;
        while i < line.items.len() {
            let first = &line.items[i];
            let frag = self.frag(first);
            if frag.check.is_some() {
                i += 1;
                continue;
            }
            // Items that touch, or are a space apart, are one shaped line; a chip is its own.
            let mut text = String::new();
            let mut runs: Vec<TextRun> = Vec::new();
            let mut j = i;
            loop {
                let item = &line.items[j];
                let frag = self.frag(item);
                let piece = match &item.cut {
                    Some(range) => &frag.text[range.clone()],
                    None => &frag.text,
                };
                runs.push(run(piece.len(), frag.style, face, color));
                text.push_str(piece);
                let word = &self.inline.words[item.word];
                let next = line.items.get(j + 1);
                let chip = frag.style.code;
                let mergeable = next.is_some_and(|n| {
                    let nf = self.frag(n);
                    !chip && !nf.style.code && nf.check.is_none()
                });
                if !mergeable {
                    break;
                }
                if item.last && item.frag + 1 == word.frags.len() {
                    match word.gap {
                        Gap::Space(style) => {
                            runs.push(run(1, style, face, color));
                            text.push(' ');
                        }
                        Gap::Zero | Gap::Break => {}
                    }
                }
                j += 1;
            }
            let (_, size) = face_font(frag.style, face);
            let shaped = window.text_system().shape_line(text.into(), px(size), &runs, None);
            let a = shaped.ascent;
            let d = shaped.descent;
            let origin = point(
                at.x + px(first.x + if first.left { m.metrics.chip_pad } else { 0. }),
                at.y - (lh + a - d) / 2.,
            );
            shaped.paint(origin, lh, TextAlign::Left, None, window, cx).ok();
            i = j + 1;
        }
    }
}

fn align_offset(align: Align, w: f32, width: f32) -> f32 {
    match align {
        Align::Left => 0.,
        Align::Center => ((width - w) / 2.).max(0.),
        Align::Right => (width - w).max(0.),
    }
}

/// A paragraph as it was laid out in the feed, for the selection: where a point is in its text, and where text is.
struct Laid {
    inline: Rc<Inline>,
    lines: Rc<Vec<Line>>,
    face: Face,
    lh: f32,
    chip_pad: f32,
    origin: Point<Pixels>,
    width: f32,
    align: Align,
    plain: OnceCell<Plain>,
}

/// The text of the lines as it reads, and where each line and each of its items start in it.
struct Plain {
    text: SharedString,
    lines: Vec<usize>,
    items: Vec<Vec<usize>>,
}

impl Laid {
    fn plain(&self) -> &Plain {
        self.plain.get_or_init(|| {
            let mut text = String::new();
            let (mut lines, mut items) = (Vec::new(), Vec::new());
            for line in self.lines.iter() {
                lines.push(text.len());
                let mut starts = Vec::with_capacity(line.items.len());
                for item in &line.items {
                    starts.push(text.len());
                    text.push_str(self.piece(item));
                    let word = &self.inline.words[item.word];
                    // What follows a word: a space, or the line break the author wrote.
                    if item.last && item.frag + 1 == word.frags.len() {
                        match word.gap {
                            Gap::Space(_) => text.push(' '),
                            Gap::Break => text.push('\n'),
                            Gap::Zero => {}
                        }
                    }
                }
                items.push(starts);
            }
            Plain {
                text: text.into(),
                lines,
                items,
            }
        })
    }

    /// What an item says, by itself.
    fn piece(&self, item: &Item) -> &str {
        let frag = &self.inline.words[item.word].frags[item.frag];
        match (frag.check, &item.cut) {
            (Some(true), _) => "[x]",
            (Some(false), _) => "[ ]",
            (None, Some(range)) => &frag.text[range.clone()],
            (None, None) => &frag.text,
        }
    }

    /// The width of the first `len` bytes of an item's text, from where its text starts.
    fn advance(&self, item: &Item, len: usize, window: &Window) -> f32 {
        let frag = &self.inline.words[item.word].frags[item.frag];
        let piece = self.piece(item);
        let shaped = shape(window, piece[..len].to_owned().into(), frag.style, self.face, black());
        f32::from(shaped.width)
    }

    fn pad(&self, item: &Item) -> f32 {
        if item.left { self.chip_pad } else { 0. }
    }

    /// The offset where the item's own text ends, before the gap that follows it.
    fn end_of(&self, n: usize, i: usize) -> usize {
        self.plain().items[n][i] + self.piece(&self.lines[n].items[i]).len()
    }

    /// The boxes of the selected part `a..b` of the text, each with the line it is on.
    fn rects(&self, a: usize, b: usize, window: &Window) -> Vec<(usize, Bounds<Pixels>)> {
        let plain = self.plain();
        let mut out = Vec::new();
        for (n, line) in self.lines.iter().enumerate() {
            let (mut from, mut to): (Option<f32>, f32) = (None, 0.);
            for (i, item) in line.items.iter().enumerate() {
                let (s, e) = (plain.items[n][i], self.end_of(n, i));
                let (ca, cb) = (a.max(s), b.min(e));
                if ca < cb {
                    let text_x = item.x + self.pad(item);
                    let lo = if ca == s {
                        item.x
                    } else {
                        text_x + self.advance(item, ca - s, window)
                    };
                    let hi = if cb == e {
                        item.x + item.w
                    } else {
                        text_x + self.advance(item, cb - s, window)
                    };
                    from = Some(from.map_or(lo, |f| f.min(lo)));
                    to = to.max(hi);
                }
                // The space after a word is in the selection when the selection goes past it.
                if a <= e && e < b && plain.text.as_bytes().get(e).is_some_and(|c| matches!(c, b' ' | b'\n')) {
                    let after = line.items.get(i + 1).map_or(item.x + item.w, |next| next.x);
                    from = Some(from.map_or(item.x + item.w, |f| f.min(item.x + item.w)));
                    to = to.max(after);
                }
            }
            if let Some(from) = from {
                let dx = align_offset(self.align, line.w, self.width);
                let at = point(self.origin.x + px(dx + from), self.origin.y + px(n as f32 * self.lh));
                out.push((n, Bounds::new(at, size(px(to - from), px(self.lh)))));
            }
        }
        out
    }
}

impl Block for Laid {
    fn text(&self) -> SharedString {
        self.plain().text.clone()
    }

    fn at(&self, p: Point<Pixels>, window: &Window) -> usize {
        let plain = self.plain();
        let y = f32::from(p.y - self.origin.y);
        if y < 0. || self.lines.is_empty() {
            return 0;
        }
        let n = (y / self.lh) as usize;
        if n >= self.lines.len() {
            return plain.text.len();
        }
        // Past the last item the offset is where the next line starts: the space between them goes with this one.
        let line_end = plain.lines.get(n + 1).copied().unwrap_or(plain.text.len());
        let line = &self.lines[n];
        let x = f32::from(p.x - self.origin.x) - align_offset(self.align, line.w, self.width);
        for (i, item) in line.items.iter().enumerate() {
            let start = plain.items[n][i];
            if x < item.x {
                let Some(prev) = i.checked_sub(1).map(|j| &line.items[j]) else {
                    return start;
                };
                return if x - (prev.x + prev.w) < item.x - x {
                    self.end_of(n, i - 1)
                } else {
                    start
                };
            }
            if x <= item.x + item.w {
                let piece = self.piece(item);
                let frag = &self.inline.words[item.word].frags[item.frag];
                if frag.check.is_some() {
                    return if x < item.x + item.w / 2. {
                        start
                    } else {
                        start + piece.len()
                    };
                }
                let rel = x - item.x - self.pad(item);
                if rel <= 0. {
                    return start;
                }
                let shaped = shape(window, piece.to_owned().into(), frag.style, self.face, black());
                return start + shaped.closest_index_for_x(px(rel)).min(piece.len());
            }
        }
        line_end
    }
}

fn run(len: usize, style: Look, face: Face, color: Hsla) -> TextRun {
    let (font, _) = face_font(style, face);
    TextRun {
        len,
        font,
        color,
        background_color: None,
        underline: None,
        strikethrough: style.strike.then(|| StrikethroughStyle {
            thickness: px(1.),
            color: None,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::{Face, Frag, Gap, Inline, Look, Metrics, Piece, measure_words, wrap};

    fn text(s: &str) -> Piece {
        Piece::Text(s.into(), Look::default())
    }

    fn code(s: &str) -> Piece {
        Piece::Text(
            s.into(),
            Look {
                code: true,
                ..Look::default()
            },
        )
    }

    #[test]
    fn words_split_at_spaces_and_collapse_runs_of_them() {
        let inline = Inline::new(&[text("  a   b\nc \t d  ")]);
        assert_eq!(inline.plain(), "a b c d");
        assert_eq!(inline.counts(), (4, 0));
    }

    #[test]
    fn a_word_of_several_styles_stays_one_word() {
        let bold = Look {
            bold: true,
            ..Look::default()
        };
        let inline = Inline::new(&[text("a"), Piece::Text("b".into(), bold), text("c d")]);
        assert_eq!(inline.plain(), "abc d");
        assert_eq!(inline.counts().0, 2);
    }

    #[test]
    fn a_chip_has_two_edges_and_may_span_words() {
        let inline = Inline::new(&[text("see "), code("x y"), text(" now")]);
        assert_eq!(inline.plain(), "see x y now");
        // One chip: the first fragment carries the left edge, the last the right one.
        let frags: Vec<_> = inline
            .words
            .iter()
            .flat_map(|w| &w.frags)
            .filter(|f| f.style.code)
            .collect();
        assert_eq!(frags.len(), 2);
        assert!(frags[0].left && !frags[0].right);
        assert!(!frags[1].left && frags[1].right);
        assert_eq!(inline.counts().1, 1);
        // The space between its words is the chip's: it is in the code style.
        assert_eq!(
            inline.words[1].gap,
            Gap::Space(Look {
                code: true,
                ..Look::default()
            })
        );
    }

    #[test]
    fn two_chips_in_a_row_are_two_chips() {
        let inline = Inline::new(&[code("a"), code("b")]);
        assert_eq!(inline.counts(), (1, 2));
        let frags = &inline.words[0].frags;
        assert!(frags[0].left && frags[0].right && frags[1].left && frags[1].right);
    }

    #[test]
    fn lines_may_break_after_a_slash_before_a_letter_and_in_a_hyphenated_word() {
        let inline = Inline::new(&[code("src/app/main-loop.rs"), text(" a-1 /x 1/2")]);
        assert_eq!(inline.plain(), "src/app/main-loop.rs a-1 /x 1/2");
        // src/ app/ main- loop.rs, a-1, / x, 1/2: a hyphen or a slash before a digit does not break.
        assert_eq!(inline.counts().0, 4 + 1 + 2 + 1);
    }

    #[test]
    fn zero_width_spaces_are_places_to_break_and_do_not_show() {
        let inline = Inline::new(&[text("ภาษา\u{200B}ไทย")]);
        assert_eq!(inline.plain(), "ภาษาไทย");
        assert_eq!(inline.counts().0, 2);
        assert_eq!(inline.words[0].gap, Gap::Zero);
    }

    #[test]
    fn a_break_ends_its_word_and_the_last_gap_hangs_off() {
        let inline = Inline::new(&[text("a "), Piece::Break, text("b ")]);
        assert_eq!(inline.plain(), "a\nb");
    }

    #[test]
    fn a_checkbox_is_a_word_of_its_own() {
        let inline = Inline::new(&[Piece::Check(true), text("done")]);
        assert_eq!(inline.plain(), "[x] done");
        assert_eq!(inline.counts().0, 2);
    }

    #[test]
    fn lengths_snap_as_gpui_does() {
        assert_eq!(super::snap(11.25), 11.);
        assert_eq!(super::snap(3.75), 4.);
        assert_eq!(super::snap(4.5), 4.);
        assert_eq!(super::snap(22.5), 22.);
        assert_eq!(super::snap(5.4), 5.);
    }

    #[test]
    fn a_paragraphs_id_follows_its_words() {
        let a = Inline::new(&[text("one two")]);
        assert_eq!(a.id, Inline::new(&[text("one two")]).id);
        assert_ne!(a.id, Inline::new(&[text("one tw0")]).id);
        assert_ne!(a.id, Inline::new(&[code("one two")]).id);
        // The same words cut from pieces differently are laid out the same.
        assert_eq!(a.id, Inline::new(&[text("one"), text(" two")]).id);
    }

    #[test]
    fn only_web_and_mail_links_open() {
        assert!(super::opens("https://example.com/a"));
        assert!(super::opens(" HTTP://x.y"));
        assert!(super::opens("mailto:a@b.c"));
        assert!(!super::opens("file:///C:/Windows/notepad.exe"));
        assert!(!super::opens("javascript:alert(1)"));
        assert!(!super::opens("/docs/guide.md"));
    }

    #[test]
    fn links_are_found() {
        let link = Look {
            link: Some(0),
            ..Look::default()
        };
        assert!(Inline::new(&[Piece::Text("a".into(), link)]).has_links);
        assert!(!Inline::new(&[text("a")]).has_links);
    }

    /// A face where each character is 10px, a space 5px, a chip's padding 6px and a checkbox 22px.
    fn laid(pieces: &[Piece], width: Option<f32>) -> Vec<String> {
        let inline = Inline::new(pieces);
        let metrics = Metrics {
            ascent: 14.,
            descent: 4.,
            chip_ascent: 13.,
            chip_descent: 4.,
            chip_pad: 6.,
            space: 5.,
        };
        let face = Face { px: 10., bold: false };
        let words = measure_words(
            &inline,
            &metrics,
            face,
            &|f| 10. * f.text.chars().count() as f32,
            &mut |_| 5.,
        );
        let m = super::Measured {
            words,
            metrics,
            last: Default::default(),
        };
        let advances = |f: &Frag| (1..=f.text.chars().count()).map(|n| 10. * n as f32).collect();
        let lines = wrap(&inline, &m, width, &advances);
        lines
            .iter()
            .map(|line| {
                let mut out = String::new();
                for (n, item) in line.items.iter().enumerate() {
                    let word = &inline.words[item.word];
                    let frag = &word.frags[item.frag];
                    match (&item.cut, frag.check) {
                        (_, Some(_)) => out.push('#'),
                        (Some(cut), _) => out.push_str(&frag.text[cut.clone()]),
                        (None, _) => out.push_str(&frag.text),
                    }
                    let more = n + 1 < line.items.len();
                    if more && item.last && item.frag + 1 == word.frags.len() && matches!(word.gap, Gap::Space(_)) {
                        out.push(' ');
                    }
                }
                out
            })
            .collect()
    }

    #[test]
    fn words_fill_a_line_and_wrap_greedily() {
        let p = [text("aaa bbb ccc")];
        // Each word is 30px and each space 5: two words are 65px, three are 100px.
        assert_eq!(laid(&p, Some(70.)), ["aaa bbb", "ccc"]);
        assert_eq!(laid(&p, Some(65.)), ["aaa bbb", "ccc"]);
        assert_eq!(laid(&p, Some(64.)), ["aaa", "bbb", "ccc"]);
        assert_eq!(laid(&p, Some(100.)), ["aaa bbb ccc"]);
        assert_eq!(laid(&p, None), ["aaa bbb ccc"]);
    }

    #[test]
    fn a_wrapped_line_starts_at_the_edge_and_the_space_before_it_hangs() {
        let inline = Inline::new(&[text("aaa bbb")]);
        let metrics = Metrics {
            ascent: 14.,
            descent: 4.,
            chip_ascent: 13.,
            chip_descent: 4.,
            chip_pad: 6.,
            space: 5.,
        };
        let face = Face { px: 10., bold: false };
        let words = measure_words(&inline, &metrics, face, &|f| 10. * f.text.len() as f32, &mut |_| 5.);
        let m = super::Measured {
            words,
            metrics,
            last: Default::default(),
        };
        let lines = wrap(&inline, &m, Some(35.), &|_| Vec::new());
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1].items[0].x, 0.);
        // The first line is as wide as its word: the space after it is not counted.
        assert_eq!(lines[0].w, 30.);
    }

    #[test]
    fn a_word_wider_than_the_line_is_cut_where_it_fits() {
        assert_eq!(laid(&[text("abcdefghij")], Some(40.)), ["abcd", "efgh", "ij"]);
        // A short word before it does not share its line when it would not fit whole, but the long one fills lines.
        assert_eq!(laid(&[text("ab cdefghij")], Some(40.)), ["ab", "cdef", "ghij"]);
        // Nothing fits in a 5px line: a character is placed anyway.
        assert_eq!(laid(&[text("abc")], Some(5.)), ["a", "b", "c"]);
    }

    #[test]
    fn a_cut_chip_keeps_its_padding_at_the_ends_it_still_has() {
        // 6 + 40 + 6 = 52 does not fit in 50: the last character moves to the next line, where the right edge is.
        assert_eq!(laid(&[code("abcd")], Some(50.)), ["abc", "d"]);
        let inline = Inline::new(&[code("abcd")]);
        assert!(inline.words[0].frags[0].left && inline.words[0].frags[0].right);
    }

    #[test]
    fn a_chip_across_words_is_as_wide_as_its_words_and_one_pair_of_pads() {
        let p = [code("xx yy")];
        // 6 + 20 | space 5 | 20 + 6 = 57.
        assert_eq!(laid(&p, Some(60.)), ["xx yy"]);
        assert_eq!(laid(&p, Some(56.)), ["xx", "yy"]);
    }

    #[test]
    fn a_break_forces_a_line_and_a_checkbox_stays_with_its_text() {
        assert_eq!(laid(&[text("a "), Piece::Break, text("b")], None), ["a", "b"]);
        assert_eq!(laid(&[Piece::Check(false), text("ab cd")], Some(100.)), ["# ab cd"]);
        // 22 + 5 + 20 = 47, then 5 + 20 does not fit in 60.
        assert_eq!(laid(&[Piece::Check(true), text("ab cd")], Some(60.)), ["# ab", "cd"]);
    }

    #[test]
    fn thai_wraps_between_its_words() {
        let p = [text("กขค\u{200B}งจฉ")];
        // Two words of three characters, no space between them.
        assert_eq!(laid(&p, Some(45.)), ["กขค", "งจฉ"]);
        assert_eq!(laid(&p, Some(60.)), ["กขคงจฉ"]);
    }
}

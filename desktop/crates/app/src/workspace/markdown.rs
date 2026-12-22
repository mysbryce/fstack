//! `components/common/markdown.tsx` and the `.md` rules of `index.css`: agent output as GitHub-flavored Markdown.
//!
//! The text is parsed once (markdown-rs, kept by its content) into blocks of words; `md` draws them as GPUI elements
//! with the page's sizes, margins and borders. A paragraph's text is one `inline::Para` element, a fenced block one
//! `code::CodeBlock`; lists, quotes and tables are boxes around them.

// The rail's diffs scroll sideways the same way a code block does.
pub(super) mod code;
mod inline;

use crate::thai::breakable;
use crate::ui::Ui;
use code::{Code, CodeBlock, HScroll};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use inline::{Align, Face, Inline, Look, Para, Piece};
use markdown::mdast::{AlignKind, Node};
use markdown::{ParseOptions, to_mdast};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// A parsed document: its blocks, and the addresses its links point to.
struct Doc {
    blocks: Vec<Block>,
    links: Rc<Vec<SharedString>>,
}

enum Block {
    Para(Rc<Inline>),
    Heading(u8, Rc<Inline>),
    List(List),
    Quote(Vec<Block>),
    Rule,
    Code(Rc<Code>),
    Table(Table),
}

struct List {
    ordered: bool,
    start: u32,
    /// Some item is a task: the list has no markers, and its items carry a checkbox.
    task: bool,
    items: Vec<Vec<Block>>,
}

struct Table {
    align: Vec<Align>,
    head: Vec<Rc<Inline>>,
    rows: Vec<Vec<Rc<Inline>>>,
}

/// What it takes to turn mdast into blocks.
struct Parse {
    links: Vec<SharedString>,
}

impl Parse {
    fn blocks(&mut self, nodes: &[Node]) -> Vec<Block> {
        nodes.iter().filter_map(|n| self.block(n, None)).collect()
    }

    /// `check` is the box a task item opens its first paragraph with.
    fn block(&mut self, node: &Node, check: Option<bool>) -> Option<Block> {
        Some(match node {
            Node::Paragraph(p) => Block::Para(self.inline(&p.children, check)),
            Node::Heading(h) => Block::Heading(h.depth, self.inline(&h.children, None)),
            Node::Blockquote(q) => Block::Quote(self.blocks(&q.children)),
            Node::ThematicBreak(_) => Block::Rule,
            Node::Code(c) => Block::Code(Rc::new(Code::new(c.lang.as_deref(), &c.value))),
            Node::List(l) => Block::List(List {
                ordered: l.ordered,
                start: l.start.unwrap_or(1),
                task: l
                    .children
                    .iter()
                    .any(|i| matches!(i, Node::ListItem(i) if i.checked.is_some())),
                items: l.children.iter().map(|i| self.item(i)).collect(),
            }),
            Node::Table(t) => {
                let mut rows = t.children.iter().map(|row| match row {
                    Node::TableRow(r) => r.children.iter().map(|c| self.inline(children_of(c), None)).collect(),
                    _ => Vec::new(),
                });
                let head = rows.next().unwrap_or_default();
                Block::Table(Table {
                    align: t
                        .align
                        .iter()
                        .map(|a| match a {
                            AlignKind::Center => Align::Center,
                            AlignKind::Right => Align::Right,
                            _ => Align::Left,
                        })
                        .collect(),
                    head,
                    rows: rows.collect(),
                })
            }
            // Raw HTML is shown as the text it is.
            Node::Html(h) => Block::Para(self.inline(
                std::slice::from_ref(&Node::Text(markdown::mdast::Text {
                    value: h.value.clone(),
                    position: None,
                })),
                None,
            )),
            // Definitions and footnotes are what links and references point at, not content of their own.
            Node::Definition(_) | Node::FootnoteDefinition(_) => return None,
            other => {
                let text = plain(other);
                if text.is_empty() {
                    return None;
                }
                Block::Para(self.inline(
                    &[Node::Text(markdown::mdast::Text {
                        value: text,
                        position: None,
                    })],
                    None,
                ))
            }
        })
    }

    fn item(&mut self, node: &Node) -> Vec<Block> {
        let Node::ListItem(item) = node else {
            return Vec::new();
        };
        let mut blocks = Vec::new();
        for (n, child) in item.children.iter().enumerate() {
            if let Some(b) = self.block(child, if n == 0 { item.checked } else { None }) {
                blocks.push(b);
            }
        }
        // A task whose first child is not a paragraph still shows its box.
        if let Some(checked) = item.checked
            && !matches!(blocks.first(), Some(Block::Para(_)))
        {
            blocks.insert(0, Block::Para(Rc::new(Inline::new(&[Piece::Check(checked)]))));
        }
        blocks
    }

    fn inline(&mut self, nodes: &[Node], check: Option<bool>) -> Rc<Inline> {
        let mut pieces = Vec::new();
        pieces.extend(check.map(Piece::Check));
        self.pieces(nodes, Look::default(), &mut pieces);
        Rc::new(Inline::new(&pieces))
    }

    fn pieces(&mut self, nodes: &[Node], look: Look, out: &mut Vec<Piece>) {
        for node in nodes {
            match node {
                Node::Text(t) => out.push(Piece::Text(breakable(&t.value).into_owned(), look)),
                Node::InlineCode(c) => out.push(Piece::Text(c.value.clone(), Look { code: true, ..look })),
                Node::Strong(s) => self.pieces(&s.children, Look { bold: true, ..look }, out),
                Node::Emphasis(e) => self.pieces(&e.children, Look { italic: true, ..look }, out),
                Node::Delete(d) => self.pieces(&d.children, Look { strike: true, ..look }, out),
                Node::Link(l) => {
                    let id = self.links.len() as u32;
                    self.links.push(l.url.clone().into());
                    self.pieces(&l.children, Look { link: Some(id), ..look }, out);
                }
                Node::Break(_) => out.push(Piece::Break),
                // shortcut: an image shows as its alt text; draw the picture when the feed shows agents' images.
                Node::Image(i) => out.push(Piece::Text(i.alt.clone(), look)),
                Node::ImageReference(i) => out.push(Piece::Text(i.alt.clone(), look)),
                Node::Html(h) => out.push(Piece::Text(h.value.clone(), look)),
                Node::FootnoteReference(f) => out.push(Piece::Text(format!("[{}]", f.identifier), look)),
                other => match other.children() {
                    Some(children) => self.pieces(children, look, out),
                    None => {
                        let text = plain(other);
                        if !text.is_empty() {
                            out.push(Piece::Text(text, look));
                        }
                    }
                },
            }
        }
    }
}

fn children_of(node: &Node) -> &[Node] {
    node.children().map_or(&[], |c| c.as_slice())
}

/// The text a node holds, for a kind this renderer has no shape for.
fn plain(node: &Node) -> String {
    match node {
        Node::Text(t) => t.value.clone(),
        Node::InlineCode(c) => c.value.clone(),
        Node::Code(c) => c.value.clone(),
        Node::Html(h) => h.value.clone(),
        Node::InlineMath(m) => m.value.clone(),
        Node::Math(m) => m.value.clone(),
        other => other
            .children()
            .map_or(String::new(), |c| c.iter().map(plain).collect::<Vec<_>>().join(" ")),
    }
}

fn build(text: &str) -> Doc {
    let mut parse = Parse { links: Vec::new() };
    let blocks = match to_mdast(text, &ParseOptions::gfm()) {
        Ok(root) => parse.blocks(children_of(&root)),
        // GFM parses any text; if it ever did not, the text is shown as it is.
        Err(_) => vec![Block::Para(parse.inline(
            &[Node::Text(markdown::mdast::Text {
                value: text.to_owned(),
                position: None,
            })],
            None,
        ))],
    };
    Doc {
        blocks,
        links: Rc::new(parse.links),
    }
}

/// FxHash over the text: a feed asks for every reply on every frame, so the key must cost less than the parse.
fn fast_hash(text: &str) -> u64 {
    const K: u64 = 0x517c_c1b7_2722_0a95;
    let mut h = 0u64;
    let (chunks, rest) = text.as_bytes().as_chunks::<8>();
    for c in chunks {
        let word = u64::from_le_bytes(*c);
        h = (h.rotate_left(5) ^ word).wrapping_mul(K);
    }
    for &b in rest {
        h = (h.rotate_left(5) ^ u64::from(b)).wrapping_mul(K);
    }
    h
}

/// Parsed documents by (hash, length), each with the tick it was last asked for.
type Kept = HashMap<(u64, usize), (Rc<Doc>, u64)>;

thread_local! {
    static DOCS: RefCell<Kept> = RefCell::new(HashMap::new());
    static TICK: Cell<u64> = const { Cell::new(0) };
}

const KEPT_DOCS: usize = 1024;

/// The document of `text`, parsed the first time it is asked for and kept while it is in use.
fn parse(text: &str) -> Rc<Doc> {
    let key = (fast_hash(text), text.len());
    let tick = TICK.with(|t| t.replace(t.get() + 1));
    if let Some(doc) = DOCS.with(|d| {
        d.borrow_mut().get_mut(&key).map(|(doc, used)| {
            *used = tick;
            doc.clone()
        })
    }) {
        return doc;
    }
    let doc = Rc::new(build(text));
    DOCS.with(|d| {
        let mut d = d.borrow_mut();
        if d.len() >= KEPT_DOCS {
            // The half that was used longest ago goes.
            d.retain(|_, (_, used)| *used + (KEPT_DOCS as u64) / 2 > tick);
        }
        d.insert(key, (doc.clone(), tick));
    });
    doc
}

/// `<Md text={text} />` as a block the caller may style further (`border_t_1().px(..)`, `text_color(..)`). `id` tells this
/// use from the others on the page: it names the buttons and scroll areas inside.
pub fn md(ui: &Ui, id: impl Into<SharedString>, text: &str) -> Div {
    div().child(Body {
        ui: ui.clone(),
        id: id.into(),
        docs: vec![parse(text)],
    })
}

thread_local! {
    /// The block being written in each `md_live`: every word makes a new one, which `DOCS` need not keep.
    static GROWING: RefCell<HashMap<SharedString, (String, Rc<Doc>)>> = RefCell::new(HashMap::new());
}

/// `md` for a text that is still being written: only its last block is parsed again as it grows.
pub fn md_live(ui: &Ui, id: impl Into<SharedString>, text: &str) -> Div {
    let id = id.into();
    let mut parts = parts(text);
    let last = parts.pop().unwrap_or_default();
    let mut docs: Vec<Rc<Doc>> = parts.into_iter().map(parse).collect();
    docs.push(GROWING.with(|g| {
        let mut g = g.borrow_mut();
        match g.get(&id) {
            Some((was, doc)) if was == last => doc.clone(),
            _ => {
                let doc = Rc::new(build(last));
                g.insert(id.clone(), (last.to_owned(), doc.clone()));
                doc
            }
        }
    }));
    div().child(Body {
        ui: ui.clone(),
        id,
        docs,
    })
}

/// Whether `line` opens a list item.
pub(super) fn is_item(line: &str) -> bool {
    let mark = line.split_once(' ').map_or(line.trim_end(), |(mark, _)| mark);
    matches!(mark, "-" | "*" | "+")
        || mark
            .strip_suffix(['.', ')'])
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// `text` cut where one block has ended and the next has begun: after a blank line, outside a fence and a list.
fn parts(text: &str) -> Vec<&str> {
    let (mut out, mut from, mut at) = (Vec::new(), 0, 0);
    let (mut fence, mut blank) = (0, false);
    for line in text.split_inclusive('\n') {
        let words = line.trim();
        if fence == 0 && blank && !words.is_empty() && !line.starts_with([' ', '\t']) && !is_item(line) {
            out.push(&text[from..at]);
            from = at;
        }
        let ticks = words.len() - words.trim_start_matches('`').len();
        if fence == 0 && ticks >= 3 {
            fence = ticks;
        } else if fence > 0 && ticks >= fence && ticks == words.len() {
            fence = 0;
        }
        blank = words.is_empty();
        at += line.len();
    }
    out.push(&text[from..]);
    out
}

#[derive(IntoElement)]
struct Body {
    ui: Ui,
    id: SharedString,
    /// One document, or the parts of one that is being written.
    docs: Vec<Rc<Doc>>,
}

/// Where a block sits decides its margins.
#[derive(Clone, Copy, PartialEq)]
enum Ctx {
    /// A child of `.md`: `* + *` gives it `0.75em`.
    Top,
    /// A child of a list item: only a nested list is set apart.
    Item {
        in_ul: bool,
    },
    Quote,
}

struct Paint<'a> {
    ui: &'a Ui,
    id: &'a SharedString,
    links: &'a Rc<Vec<SharedString>>,
    /// The `.md` font size in px: `1em` of everything that is not sized otherwise.
    e: f32,
    /// How many boxes with an id of their own this document has made.
    ids: &'a Cell<usize>,
}

impl RenderOnce for Body {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let ids = Cell::new(0);
        let (mut spread, mut prev, mut blocks) = (Spread::default(), None, Vec::new());
        for doc in &self.docs {
            let p = Paint {
                ui: &self.ui,
                id: &self.id,
                links: &doc.links,
                e: 0.9375 * self.ui.rem,
                ids: &ids,
            };
            blocks.extend(p.blocks_after(prev, &mut spread, &doc.blocks, Ctx::Top, window));
            prev = doc.blocks.last().or(prev);
        }
        div().flex().flex_col().w_full().min_w_0().children(blocks)
    }
}

/// `h1` to `h6` in em of `.md`.
const HEADING_EM: [f32; 6] = [1.35, 1.2, 1.08, 1., 1., 1.];

fn heading_px(e: f32, depth: u8) -> f32 {
    HEADING_EM[usize::from(depth.clamp(1, 6)) - 1] * e
}

/// Margins in whole pixels that keep the running total of the fractional ones: 11.25px four times is 11, 12, 11, 11.
#[derive(Default)]
pub(crate) struct Spread {
    /// What the fractions add up to past what was given out. Totals would lose their fractions down a long list.
    rest: f32,
}

impl Spread {
    pub(crate) fn next(&mut self, margin: f32) -> f32 {
        self.rest += margin;
        let whole = (self.rest + 0.5).floor();
        self.rest -= whole;
        whole
    }

    /// How far what it gave out is past the fractions' own total: half a pixel at most, either way.
    pub(crate) fn over(&self) -> f32 {
        -self.rest
    }
}

/// The margin above `next`, which follows `prev`, where `.md` is `e` px: the larger of the two blocks' margins, as
/// they collapse.
fn gap(e: f32, ctx: Ctx, prev: &Block, next: &Block) -> f32 {
    let top = match (next, ctx) {
        (Block::Heading(depth, _), _) => 1.4 * heading_px(e, *depth),
        (Block::Rule, _) => 1.5 * e,
        (Block::List(_), Ctx::Item { .. }) => 0.3 * e,
        (_, Ctx::Top) => 0.75 * e,
        _ => 0.,
    };
    let bottom = if matches!(prev, Block::Rule) { 1.5 * e } else { 0. };
    top.max(bottom)
}

impl Paint<'_> {
    fn line_height(&self, px: f32) -> f32 {
        1.75 * px
    }

    fn blocks(&self, blocks: &[Block], ctx: Ctx, window: &Window) -> Vec<Div> {
        self.blocks_after(None, &mut Spread::default(), blocks, ctx, window)
    }

    /// `blocks` where they follow `prev`.
    fn blocks_after<'a>(
        &self,
        mut prev: Option<&'a Block>,
        spread: &mut Spread,
        blocks: &'a [Block],
        ctx: Ctx,
        window: &Window,
    ) -> Vec<Div> {
        let mut out = Vec::with_capacity(blocks.len());
        for block in blocks {
            let above = prev.map_or(0., |prev| spread.next(gap(self.e, ctx, prev, block)));
            out.push(self.block(block, ctx, window).mt(px(above)));
            prev = Some(block);
        }
        out
    }

    fn next_id(&self, kind: &str) -> SharedString {
        let n = self.ids.get();
        self.ids.set(n + 1);
        format!("{}-{kind}{n}", self.id).into()
    }

    fn para(&self, inline: &Rc<Inline>, face: Face) -> Para {
        Para::new(self.ui.tk, inline, self.links, face, self.line_height(face.px))
    }

    fn block(&self, block: &Block, ctx: Ctx, window: &Window) -> Div {
        let tk = self.ui.tk;
        match block {
            Block::Para(inline) => div().w_full().child(self.para(
                inline,
                Face {
                    px: self.e,
                    bold: false,
                },
            )),
            Block::Heading(depth, inline) => {
                let size = heading_px(self.e, *depth);
                div()
                    .w_full()
                    .when(*depth == 2, |d| {
                        d.pb(px(0.3 * size)).border_b_1().border_color(tk.border)
                    })
                    .child(
                        Para::new(tk, inline, self.links, Face { px: size, bold: true }, 1.35 * size).around(
                            if *depth == 2 { 0.3 * size + 1. } else { 0. },
                            if *depth == 2 { inline::snap(0.3 * size) + 1. } else { 0. },
                        ),
                    )
            }
            Block::Rule => div().w_full().h(px(1.)).bg(tk.border),
            Block::Quote(blocks) => div()
                .w_full()
                .flex()
                .flex_col()
                .border_l_4()
                .border_color(tk.input)
                .pl(px(self.e))
                .py(px(0.25 * self.e))
                .text_color(tk.muted_foreground)
                .children(self.blocks(blocks, Ctx::Quote, window)),
            Block::Code(code) => div()
                .w_full()
                .child(CodeBlock::new(self.ui, self.next_id("code"), code)),
            Block::List(list) => self.list(list, matches!(ctx, Ctx::Item { in_ul: true }), window),
            Block::Table(table) => self.table(table, window),
        }
    }

    fn list(&self, list: &List, in_ul: bool, window: &Window) -> Div {
        let tk = self.ui.tk;
        let e = self.e;
        let face = Face { px: e, bold: false };
        let metrics = inline::metrics(window, face);
        let lh = self.line_height(e);
        let pad = if list.task {
            0.2
        } else if list.ordered {
            1.6
        } else {
            1.4
        } * e;
        // The baseline of an item's first line, to hang its marker on.
        let base = (lh - (metrics.ascent + metrics.descent)) / 2. + metrics.ascent;
        let mut spread = Spread::default();
        let mut ul = div().w_full().flex().flex_col().pl(px(pad));
        for (n, item) in list.items.iter().enumerate() {
            let marker = if list.task {
                None
            } else if list.ordered {
                Some(
                    div()
                        .absolute()
                        .top(px(0.))
                        .left(px(-pad))
                        .w(px(pad))
                        .h(px(lh))
                        .flex()
                        .justify_end()
                        .pr(px(metrics.space))
                        .font_family(crate::fonts::sans(e))
                        .text_size(px(e))
                        .line_height(px(lh))
                        .font_features(FontFeatures(std::sync::Arc::new(vec![
                            ("kern".to_owned(), 1),
                            ("tnum".to_owned(), 1),
                        ])))
                        .whitespace_nowrap()
                        .text_color(tk.muted_foreground)
                        .child(format!("{}.", list.start + n as u32)),
                )
            } else {
                // Chrome's bullet: two thirds of the ascent, halved, 7px before the text, hung from the top of the font.
                let ascent = metrics.ascent;
                let third = (ascent * 2. / 3.).floor();
                let size = ((third + 1.) / 2.).floor();
                let top = base - ascent + (3. * (ascent - third) / 2.).floor();
                let dot = div()
                    .absolute()
                    .top(px(top))
                    .left(px(-(7. + size)))
                    .size(px(size))
                    .rounded_full();
                Some(if in_ul {
                    dot.border_1().border_color(tk.muted_foreground)
                } else {
                    dot.bg(tk.muted_foreground)
                })
            };
            ul = ul.child(
                div()
                    .relative()
                    .w_full()
                    .flex()
                    .flex_col()
                    .pl(px(0.2 * e))
                    .mt(px(if n == 0 { 0. } else { spread.next(0.3 * e) }))
                    .children(marker)
                    .children(self.blocks(
                        item,
                        Ctx::Item {
                            in_ul: in_ul || !list.ordered,
                        },
                        window,
                    )),
            );
        }
        ul
    }

    /// `table` in a `.table-wrap`: columns as wide as their longest cell asks, shared out as a browser's auto layout does.
    // shortcut: column widths come from the cells' narrowest and widest, spread in proportion to the widest; a browser
    // weighs the two with the table's width, which differs only for tables with one very long column.
    fn table(&self, table: &Table, window: &Window) -> Div {
        let tk = self.ui.tk;
        let size = 0.92 * self.e;
        let (pad_x, pad_y) = (0.9 * size, 0.5 * size);
        let columns = table
            .rows
            .iter()
            .map(Vec::len)
            .chain([table.head.len()])
            .max()
            .unwrap_or(0);
        let mut least = vec![0f32; columns];
        let mut most = vec![0f32; columns];
        for (row, bold) in std::iter::once((&table.head, true)).chain(table.rows.iter().map(|r| (r, false))) {
            for (c, cell) in row.iter().enumerate() {
                let (narrow, wide) = inline::content_widths(window, cell, Face { px: size, bold });
                least[c] = least[c].max(narrow);
                most[c] = most[c].max(wide);
            }
        }
        // The left border of every column but the first sits inside its box.
        let border = |c: usize| if c == 0 { 0. } else { 1. };
        let row = |cells: &[Rc<Inline>], head: bool, last: bool| {
            let mut row = div().flex().w_full();
            for c in 0..columns {
                let face = Face { px: size, bold: head };
                let align = if head {
                    Align::Left
                } else {
                    table.align.get(c).copied().unwrap_or_default()
                };
                let mut cell = div()
                    .flex()
                    .items_center()
                    .min_w(px(least[c] + 2. * pad_x + border(c)))
                    .px(px(pad_x))
                    .py(px(pad_y))
                    .when(c > 0, |d| d.border_l_1().border_color(tk.border))
                    .when(!last, |d| d.border_b_1().border_color(tk.border))
                    .when(head, |d| d.bg(tk.muted))
                    .child(div().w_full().children(cells.get(c).map(|inline| {
                        // The page collapses the borders: each row holds half of those it shares with its neighbours.
                        let shared = 0.5 * f32::from(!head) + 0.5 * f32::from(!last);
                        Para::new(tk, inline, self.links, face, self.line_height(size))
                            .align(align)
                            .around(2. * pad_y + shared, 2. * inline::snap(pad_y) + f32::from(!last))
                    })));
                cell.style().flex_basis = Some((px(most[c] + 2. * pad_x + border(c))).into());
                cell.style().flex_grow = Some(most[c] + 2. * pad_x);
                cell.style().flex_shrink = Some(1.);
                if head {
                    // The wrap clips its corners to a 12px radius; the header's fill is clipped with it.
                    if c == 0 {
                        cell = cell.rounded_tl(px(11.));
                    }
                    if c + 1 == columns {
                        cell = cell.rounded_tr(px(11.));
                    }
                }
                row = row.child(cell);
            }
            row
        };
        let floor: f32 = (0..columns).map(|c| least[c] + 2. * pad_x + border(c)).sum();
        let body = div()
            .flex()
            .flex_col()
            .child(row(&table.head, true, table.rows.is_empty()))
            .children(
                table
                    .rows
                    .iter()
                    .enumerate()
                    .map(|(n, cells)| row(cells, false, n + 1 == table.rows.len())),
            );
        div()
            .w_full()
            .border_1()
            .border_color(tk.border)
            .rounded(px(12.))
            .overflow_hidden()
            .child(HScroll::new(self.ui, self.next_id("table"), body).least(floor))
    }
}

#[cfg(test)]
mod tests {
    use super::{Block, Ctx, Doc, Spread, gap, parse, parts};
    use std::rc::Rc;

    fn doc(text: &str) -> Rc<Doc> {
        parse(text)
    }

    #[test]
    fn the_parts_of_a_text_being_written_are_the_blocks_of_the_whole() {
        let text = "# Head\n\nOne **two**.\nstill one\n\n- a\n\n- b\n\n  more of b\n\nAfter.\n\n````md\n```\n\nin\n```\n````\n\n\n\
                    1. x\n2. y\n\n> q\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n---\n\nEnd";
        let shapes = |doc: Rc<Doc>| doc.blocks.iter().map(shape).collect::<Vec<_>>();
        // At every length it has on the way, the parts read as the whole does.
        for at in (0..=text.len()).filter(|&at| text.is_char_boundary(at)) {
            let split: Vec<String> = parts(&text[..at]).into_iter().flat_map(|p| shapes(parse(p))).collect();
            assert_eq!(split, shapes(parse(&text[..at])), "{:?}", &text[..at]);
        }
        assert_eq!(parts(text).concat(), text);
        assert!(parts(text).len() >= 7, "{:?}", parts(text));
    }

    /// A one-line sketch of a block, to compare a document's shape at a glance.
    fn shape(block: &Block) -> String {
        match block {
            Block::Para(i) => format!("p({})", i.plain()),
            Block::Heading(d, i) => format!("h{d}({})", i.plain()),
            Block::Quote(b) => format!("quote[{}]", b.iter().map(shape).collect::<Vec<_>>().join(" ")),
            Block::Rule => "hr".into(),
            Block::Code(c) => format!("code:{}({} lines)", c.label(), c.line_count()),
            Block::List(l) => format!(
                "{}{}{}[{}]",
                if l.ordered { "ol" } else { "ul" },
                if l.ordered { l.start.to_string() } else { String::new() },
                if l.task { " task" } else { "" },
                l.items
                    .iter()
                    .map(|i| i.iter().map(shape).collect::<Vec<_>>().join(" "))
                    .collect::<Vec<_>>()
                    .join(" | ")
            ),
            Block::Table(t) => format!(
                "table {}x{} [{}] head({})",
                t.head.len(),
                t.rows.len(),
                t.align.iter().map(|a| ["l", "c", "r"][*a as usize]).collect::<String>(),
                t.head.iter().map(|c| c.plain()).collect::<Vec<_>>().join(",")
            ),
        }
    }

    fn shapes(text: &str) -> Vec<String> {
        doc(text).blocks.iter().map(shape).collect()
    }

    #[test]
    fn blocks_of_a_document() {
        assert_eq!(
            shapes("# T\n\nA *b* **c** `d`.\n\n---\n\n> q\n\n```rust\nfn x() {}\n```\n\n## U"),
            [
                "h1(T)",
                "p(A b c d.)",
                "hr",
                "quote[p(q)]",
                "code:rust(1 lines)",
                "h2(U)"
            ]
        );
    }

    #[test]
    fn raw_html_and_definitions() {
        // HTML is text, a definition is not content, an image is its alt text.
        assert_eq!(
            shapes("<b>x</b>\n\n[a]: http://x\n\n![alt](p.png)"),
            ["p(<b>x</b>)", "p(alt)"]
        );
    }

    #[test]
    fn lists_number_nest_and_carry_tasks() {
        assert_eq!(
            shapes("- a\n- b\n  - c\n\n3. x\n4. y"),
            ["ul[p(a) | p(b) ul[p(c)]]", "ol3[p(x) | p(y)]"]
        );
        assert_eq!(
            shapes("- [x] done\n- [ ] todo\n- plain"),
            ["ul task[p([x] done) | p([ ] todo) | p(plain)]"]
        );
        assert_eq!(shapes("1. one\n\n   para\n2. two"), ["ol1[p(one) p(para) | p(two)]"]);
    }

    #[test]
    fn tables_have_their_columns_alignments_and_rows() {
        assert_eq!(
            shapes("| a | b | c |\n|:--|:-:|--:|\n| 1 | 2 | 3 |\n| 4 | 5 |"),
            ["table 3x2 [lcr] head(a,b,c)"]
        );
    }

    #[test]
    fn a_fence_names_its_language_as_written() {
        assert_eq!(shapes("```ts title=x\nlet a\n```"), ["code:ts(1 lines)"]);
        assert_eq!(shapes("```\nplain\nlines\n```"), ["code:text(2 lines)"]);
    }

    #[test]
    fn links_keep_their_address_and_strikethrough_and_autolinks_parse() {
        let d = doc("[a](https://a.example) ~~b~~ https://c.example");
        assert_eq!(d.links.len(), 2);
        assert_eq!(&*d.links[0], "https://a.example");
        let Block::Para(p) = &d.blocks[0] else {
            panic!("a paragraph")
        };
        assert_eq!(p.plain(), "a b https://c.example");
    }

    #[test]
    fn thai_text_breaks_at_its_words() {
        let d = doc("ภาษาไทยของเรา");
        let Block::Para(p) = &d.blocks[0] else {
            panic!("a paragraph")
        };
        assert_eq!(p.plain(), "ภาษาไทยของเรา");
        assert!(p.counts().0 > 1);
    }

    #[test]
    fn a_document_is_parsed_once_for_its_text() {
        let a = doc("same text");
        let b = doc("same text");
        assert!(Rc::ptr_eq(&a, &b));
        assert!(!Rc::ptr_eq(&a, &doc("other text")));
    }

    /// The spacing between neighbouring blocks, with `.md` at 15px.
    fn gaps(text: &str, ctx: Ctx) -> Vec<f32> {
        doc(text)
            .blocks
            .windows(2)
            .map(|w| gap(15., ctx, &w[0], &w[1]))
            .collect()
    }

    fn close(got: &[f32], want: &[f32]) {
        assert_eq!(got.len(), want.len(), "{got:?} against {want:?}");
        for (g, w) in got.iter().zip(want) {
            assert!((g - w).abs() < 1e-3, "{got:?} against {want:?}");
        }
    }

    #[test]
    fn blocks_are_set_apart_by_the_pages_margins() {
        // `* + *` is 0.75em; a heading's margin is 1.4em of its own size; an hr's 1.5em above and below, collapsing.
        let g = gaps("a\n\nb\n\n# h\n\n---\n\nc\n\n---\n\n## h2", Ctx::Top);
        close(&g, &[11.25, 1.4 * 20.25, 22.5, 22.5, 22.5, 1.4 * 18.]);
        // Inside a quote or an item nothing is set apart but headings, rules and a nested list.
        close(&gaps("a\n\nb\n\n# h", Ctx::Quote), &[0., 1.4 * 20.25]);
    }

    #[test]
    fn whole_pixel_margins_keep_the_running_total_of_the_fractions() {
        let mut s = Spread::default();
        let given: Vec<f32> = (0..4).map(|_| s.next(11.25)).collect();
        assert_eq!(given, [11., 12., 11., 11.]);
        assert_eq!(given.iter().sum::<f32>(), 45.);
        let mut s = Spread::default();
        let total: f32 = (0..26).map(|_| s.next(4.5)).sum();
        assert_eq!(total, 117.);
    }

    #[test]
    fn whole_pixel_heights_stay_within_a_pixel_of_the_page_down_a_long_list() {
        // A diff line, a history row's second line and a branch's subject.
        for height in [11f32 * 1.625, 11. * 4. / 3., 11. * 20. / 14.] {
            let (mut s, mut given) = (Spread::default(), 0f64);
            for n in 1..=5000 {
                let whole = s.next(height);
                assert_eq!(whole.fract(), 0.);
                given += f64::from(whole);
                let off = given - f64::from(n) * f64::from(height);
                assert!(off.abs() < 1., "{height}px is {off}px off after {n}");
                assert!((f64::from(s.over()) - off).abs() < 0.1);
            }
        }
    }

    #[test]
    fn inside_an_item_only_a_nested_list_is_set_apart() {
        let d = doc("- a\n\n  b\n\n  - c");
        let Block::List(l) = &d.blocks[0] else { panic!("a list") };
        let ctx = Ctx::Item { in_ul: false };
        let item = &l.items[0];
        assert_eq!(item.len(), 3);
        assert_eq!(gap(15., ctx, &item[0], &item[1]), 0.);
        close(&[gap(15., ctx, &item[1], &item[2])], &[4.5]);
        assert_eq!(gap(15., Ctx::Quote, &item[1], &item[2]), 0.);
    }
}

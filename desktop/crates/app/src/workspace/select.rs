//! Selecting and copying text in the feed, as the page's browser lets the reader do. GPUI has no selectable text, so each
//! element that paints words (a paragraph, a code block, the user's message) says to a `Selection`, as it paints, where it
//! is and how to find an offset in its text from a point; the feed's `Scope` turns the mouse into a selection over what
//! was painted, and Ctrl+C copies it.
//!
//! A position is the row of the list, the block in that row (the order its elements ask for a place in) and a byte of the
//! block's text, so that it outlives the frame it was made in: a row that is built again is the same row.
// shortcut: a selection reaches the text of blocks that were painted last frame (the rows in view and the overdraw); what
// the reader scrolled past quickly is left out of the copy. Keep the rows' text beside the list when that is not enough.
// shortcut: no autoscroll while dragging past the edge, no select-all, and the numbers under a notice, tool lines and
// report values are not selectable; a double click takes a run of letters and digits, so a Thai phrase is one word. Add what a reader asks for.

use crate::theme::Tokens;
use crate::ui::{Lines, LinesLayout};
use gpui_kit::*;
use std::cell::RefCell;
use std::rc::Rc;

actions!(feed, [CopySelection]);

/// The feed's key context: Ctrl+C there copies what is selected.
pub const CONTEXT: &str = "Feed";

pub fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(
        if cfg!(target_os = "macos") { "cmd-c" } else { "ctrl-c" },
        CopySelection,
        Some(CONTEXT),
    )]);
}

/// The color of what is selected: the composer's.
pub fn tint(tk: &Tokens) -> Hsla {
    tk.foreground.opacity(0.2)
}

/// What the selection asks of a block of text, painted or not in view.
pub trait Block {
    /// The text as it reads; offsets are bytes of it.
    fn text(&self) -> SharedString;
    /// The offset nearest a point in the window: a point beyond an edge gives that edge.
    fn at(&self, point: Point<Pixels>, window: &Window) -> usize;
}

/// A place in the feed's text, ordered as it is read.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Pos {
    row: usize,
    block: u32,
    at: usize,
}

struct Entry {
    row: usize,
    block: u32,
    /// All of it, and the part of it that is in view and can be hit.
    bounds: Bounds<Pixels>,
    hit: Bounds<Pixels>,
    item: Rc<dyn Block>,
}

#[derive(Default)]
struct State {
    /// The blocks painted last frame, in the order they were painted: down the page.
    frame: Vec<Entry>,
    anchor: Option<Pos>,
    head: Option<Pos>,
    drag: bool,
}

impl State {
    /// The selection from its first end to its last, none while it holds nothing.
    fn span(&self) -> Option<(Pos, Pos)> {
        let (a, h) = (self.anchor?, self.head?);
        (a != h).then(|| if a <= h { (a, h) } else { (h, a) })
    }

    /// The part of block `(row, block)` that is selected, to the end of its text as `usize::MAX`.
    fn range(&self, row: usize, block: u32) -> Option<(usize, usize)> {
        let (s, e) = self.span()?;
        let me = (row, block);
        if me < (s.row, s.block) || me > (e.row, e.block) {
            return None;
        }
        Some((
            if me == (s.row, s.block) { s.at } else { 0 },
            if me == (e.row, e.block) { e.at } else { usize::MAX },
        ))
    }
}

/// The reader's selection in one feed, shared with the elements that paint into it.
#[derive(Clone, Default)]
pub struct Selection(Rc<RefCell<State>>);

/// `at` or the nearest character boundary before it, and not past the end.
pub fn boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// The word around `at`: a run of letters and digits (Thai included, with its marks), of spaces, or of anything else. A
/// point between a word and what follows it is in the word.
fn word(text: &str, at: usize) -> (usize, usize) {
    let class = |c: char| {
        if c.is_alphanumeric() || c == '_' || matches!(c, '\u{0E00}'..='\u{0E7F}' | '\u{200B}') {
            0
        } else if c.is_whitespace() {
            1
        } else {
            2
        }
    };
    let at = boundary(text, at);
    let next = text[at..].chars().next();
    let before = text[..at].char_indices().next_back();
    let probe = match (next, before) {
        (Some(c), Some((i, b))) if class(c) != 0 && class(b) == 0 => i,
        (Some(_), _) => at,
        (None, Some((i, _))) => i,
        (None, None) => return (0, 0),
    };
    let kind = class(text[probe..].chars().next().unwrap_or(' '));
    let start = text[..probe]
        .char_indices()
        .rev()
        .take_while(|&(_, c)| class(c) == kind)
        .last()
        .map_or(probe, |(i, _)| i);
    let end = text[probe..]
        .char_indices()
        .take_while(|&(_, c)| class(c) == kind)
        .last()
        .map_or(probe, |(i, c)| probe + i + c.len_utf8());
    (start, end)
}

impl Selection {
    pub fn clear(&self) {
        let mut st = self.0.borrow_mut();
        st.anchor = None;
        st.head = None;
        st.drag = false;
    }

    /// Drops the selection when it reaches a row at or after `row`: those are rebuilt, and what was there is not.
    pub fn forget_from(&self, row: usize) {
        let reaches = {
            let st = self.0.borrow();
            [st.anchor, st.head].into_iter().flatten().any(|p| p.row >= row)
        };
        if reaches {
            self.clear();
        }
    }

    /// What is selected, as the reader would paste it: each block on a line of its own.
    pub fn text(&self) -> String {
        let st = self.0.borrow();
        let mut parts = Vec::new();
        for e in &st.frame {
            let Some((a, b)) = st.range(e.row, e.block) else {
                continue;
            };
            let text = e.item.text();
            let (a, b) = (boundary(&text, a), boundary(&text, b));
            if a < b {
                parts.push(text[a..b].replace('\u{200B}', ""));
            }
        }
        parts.join("\n")
    }

    /// A press of the left button at `p`: on a block it starts a selection, and `Some(true)`; elsewhere in the feed it
    /// ends the one there is, and `None` when there was none to end.
    fn press(&self, p: Point<Pixels>, clicks: usize, window: &Window) -> Option<bool> {
        let mut st = self.0.borrow_mut();
        let found = st.frame.iter().rev().find(|e| e.hit.contains(&p)).map(|e| {
            let text = e.item.text();
            (e.row, e.block, e.item.at(p, window), text)
        });
        let Some((row, block, at, text)) = found else {
            st.drag = false;
            let had = st.anchor.is_some();
            st.anchor = None;
            st.head = None;
            return had.then_some(false);
        };
        let (a, b) = match clicks {
            0 | 1 => (at, at),
            2 => word(&text, at),
            _ => (0, text.len()),
        };
        st.anchor = Some(Pos { row, block, at: a });
        st.head = Some(Pos { row, block, at: b });
        st.drag = clicks <= 1;
        Some(true)
    }

    /// The pointer moved to `p` with the button down. Whether the selection changed.
    fn drag_to(&self, p: Point<Pixels>, window: &Window) -> bool {
        let mut st = self.0.borrow_mut();
        if !st.drag {
            return false;
        }
        let Some(pos) = nearest(&st.frame, p, window) else {
            return false;
        };
        if st.head == Some(pos) {
            return false;
        }
        st.head = Some(pos);
        true
    }

    /// The button came up. Whether the selection changed: a click that went nowhere selects nothing.
    fn release(&self) -> bool {
        let mut st = self.0.borrow_mut();
        let was = std::mem::replace(&mut st.drag, false);
        if was && st.anchor == st.head {
            st.anchor = None;
            st.head = None;
            return true;
        }
        false
    }

    /// The blocks painted last frame: where they can be hit, and what they say.
    #[cfg(test)]
    pub fn blocks(&self) -> Vec<(Bounds<Pixels>, SharedString)> {
        self.0.borrow().frame.iter().map(|e| (e.hit, e.item.text())).collect()
    }

    /// The offset a point is at in the block under it.
    #[cfg(test)]
    pub fn offset_at(&self, p: Point<Pixels>, window: &Window) -> Option<usize> {
        let st = self.0.borrow();
        st.frame
            .iter()
            .rev()
            .find(|e| e.hit.contains(&p))
            .map(|e| e.item.at(p, window))
    }
}

/// Where a drag at `p` has reached: in the block under it, else after the last block that starts above it (all of it, when
/// the point is below it), else at the start of the first.
fn nearest(frame: &[Entry], p: Point<Pixels>, window: &Window) -> Option<Pos> {
    let pos = |e: &Entry, at: usize| Pos {
        row: e.row,
        block: e.block,
        at,
    };
    if let Some(e) = frame.iter().find(|e| e.hit.contains(&p)) {
        return Some(pos(e, e.item.at(p, window)));
    }
    match frame.iter().rposition(|e| e.bounds.top() <= p.y) {
        Some(i) if p.y > frame[i].bounds.bottom() => Some(pos(&frame[i], frame[i].item.text().len())),
        Some(i) => Some(pos(&frame[i], frame[i].item.at(p, window))),
        None => frame.first().map(|e| pos(e, 0)),
    }
}

/// Where the elements of the row being laid out ask for their place: its selection, the row and the next block.
struct Turn {
    selection: Selection,
    row: usize,
    next: u32,
}

thread_local! {
    static CURRENT: RefCell<Option<Turn>> = const { RefCell::new(None) };
}

/// A block's place in the feed, for an element to hold from its layout to its paint.
pub struct Claim {
    selection: Selection,
    row: usize,
    block: u32,
}

/// A place for the block laid out now, or none when it is not in a feed's row (the same markdown is shown elsewhere).
pub fn claim() -> Option<Claim> {
    CURRENT.with(|c| {
        let mut c = c.borrow_mut();
        let turn = c.as_mut()?;
        let block = turn.next;
        turn.next += 1;
        Some(Claim {
            selection: turn.selection.clone(),
            row: turn.row,
            block,
        })
    })
}

impl Claim {
    /// The selected part of the block, as bytes of its text: past its end when the selection goes on beyond it.
    pub fn range(&self) -> Option<(usize, usize)> {
        self.selection.0.borrow().range(self.row, self.block)
    }

    /// Tells the selection the block is painted at `bounds`.
    pub fn show(&self, bounds: Bounds<Pixels>, window: &Window, item: Rc<dyn Block>) {
        let hit = bounds.intersect(&window.content_mask().bounds);
        self.selection.0.borrow_mut().frame.push(Entry {
            row: self.row,
            block: self.block,
            bounds,
            hit,
            item,
        });
    }
}

/// A row of the list: what is laid out inside it asks for places numbered from the row's own start.
pub struct Row {
    selection: Selection,
    ix: usize,
    child: AnyElement,
}

impl Row {
    pub fn new(selection: Selection, ix: usize, child: impl IntoElement) -> Self {
        Row {
            selection,
            ix,
            child: child.into_any_element(),
        }
    }
}

impl Element for Row {
    type RequestLayoutState = ();
    type PrepaintState = ();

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
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mine = Turn {
            selection: self.selection.clone(),
            row: self.ix,
            next: 0,
        };
        let outer = CURRENT.with(|c| c.replace(Some(mine)));
        let id = self.child.request_layout(window, cx);
        CURRENT.with(|c| *c.borrow_mut() = outer);
        (id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

/// The feed's list: turns the mouse over its text into a selection, and takes the focus so that Ctrl+C is the feed's.
pub struct Scope {
    selection: Selection,
    focus: FocusHandle,
    child: AnyElement,
}

impl Scope {
    pub fn new(selection: Selection, focus: FocusHandle, child: impl IntoElement) -> Self {
        Scope {
            selection,
            focus,
            child: child.into_any_element(),
        }
    }
}

impl Element for Scope {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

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
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        self.child.prepaint(window, cx);
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.selection.0.borrow_mut().frame.clear();
        // Registered before what is inside is painted, so these run after it: a link or a button that took the click
        // keeps it.
        let (selection, focus, area) = (self.selection.clone(), self.focus.clone(), hitbox.clone());
        window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || e.button != MouseButton::Left || !area.is_hovered(window) {
                return;
            }
            if let Some(on_text) = selection.press(e.position, e.click_count, window) {
                if on_text {
                    focus.focus(window, cx);
                }
                window.refresh();
            }
        });
        let selection = self.selection.clone();
        window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, _| {
            if phase == DispatchPhase::Bubble && selection.drag_to(e.position, window) {
                window.refresh();
            }
        });
        let selection = self.selection.clone();
        window.on_mouse_event(move |e: &MouseUpEvent, phase, window, _| {
            if phase == DispatchPhase::Bubble && e.button == MouseButton::Left && selection.release() {
                window.refresh();
            }
        });
        self.child.paint(window, cx);
    }
}

/// Plain text that can be selected: what `div().child(text)` paints, with the selected part marked.
pub struct Selectable {
    text: SharedString,
    tint: Hsla,
    seed: u64,
}

impl Selectable {
    pub fn new(tk: &Tokens, text: impl Into<SharedString>) -> Self {
        Selectable {
            text: text.into(),
            tint: tint(tk),
            seed: 0,
        }
    }

    /// The tie-break of `Lines::dither`, for a run of equal blocks.
    pub fn dither(mut self, seed: u64) -> Self {
        self.seed = seed;
        self
    }
}

/// The text as one block, found by the layout `Lines` made of it.
struct Words {
    text: SharedString,
    layout: LinesLayout,
}

impl Block for Words {
    fn text(&self) -> SharedString {
        self.text.clone()
    }

    fn at(&self, point: Point<Pixels>, _: &Window) -> usize {
        match self.layout.index_for_position(point) {
            // The character under the point: the boundary nearer to it is the one the reader means.
            Ok(at) => {
                let after = at + self.text[at..].chars().next().map_or(0, char::len_utf8);
                match (
                    self.layout.position_for_index(at),
                    self.layout.position_for_index(after),
                ) {
                    (Some(from), Some(to)) if from.y == to.y && point.x > (from.x + to.x) / 2. => after,
                    _ => at,
                }
            }
            Err(at) => at,
        }
    }
}

impl Element for Selectable {
    type RequestLayoutState = (AnyElement, LinesLayout, Option<Claim>);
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
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let claim = claim();
        let marked = claim
            .as_ref()
            .and_then(Claim::range)
            .map(|(a, b)| (boundary(&self.text, a), boundary(&self.text, b)))
            .filter(|(a, b)| a < b);
        let mut lines = Lines::new(self.text.clone()).dither(self.seed);
        if let Some((a, b)) = marked {
            lines = lines.marked(a..b, self.tint);
        }
        let layout = lines.layout();
        let mut shown = lines.into_any_element();
        let id = shown.request_layout(window, cx);
        (id, (shown, layout, claim))
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (shown, _, claim): &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Hitbox> {
        shown.prepaint(window, cx);
        claim
            .as_ref()
            .map(|_| window.insert_hitbox(bounds, HitboxBehavior::Normal))
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (shown, layout, claim): &mut Self::RequestLayoutState,
        area: &mut Option<Hitbox>,
        window: &mut Window,
        cx: &mut App,
    ) {
        shown.paint(window, cx);
        if let Some(area) = area {
            window.set_cursor_style(CursorStyle::IBeam, area);
        }
        if let Some(claim) = claim {
            claim.show(
                bounds,
                window,
                Rc::new(Words {
                    text: self.text.clone(),
                    layout: layout.clone(),
                }),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::word;
    use core::prelude::v1::test;

    #[test]
    fn a_double_click_takes_the_run_it_is_in() {
        let text = "fix the `src/app.rs` a  b";
        let said = |at: usize| {
            let (a, b) = word(text, at);
            &text[a..b]
        };
        assert_eq!(said(1), "fix");
        assert_eq!(said(3), "fix", "between a word and a space is in the word");
        assert_eq!(said(4), "the");
        assert_eq!(said(8), "`", "a mark with no word beside it is a run of its own");
        assert_eq!(said(11), "src");
        assert_eq!(said(text.len() - 2), "  ", "spaces between words are a run");
        assert_eq!(said(text.len()), "b", "past the end is the last word");
    }

    #[test]
    fn a_thai_word_keeps_its_marks_and_its_break_marks() {
        let text = "ไม่มี\u{200B}ปัญหา ok";
        let (a, b) = word(text, 4);
        assert_eq!(&text[a..b], "ไม่มี\u{200B}ปัญหา");
    }
}

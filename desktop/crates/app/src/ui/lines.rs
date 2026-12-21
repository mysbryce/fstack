//! Text laid out as GPUI's own is, with the line height as it was authored. GPUI rounds a line height to whole pixels
//! (`leading-relaxed` on 15px text is 24.375 on the page and 24 for GPUI), so a block of text ends where the page's does only
//! when each line keeps its fraction. The glyphs still land on whole pixels, as the page's do.

use gpui_kit::*;
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

/// What the last paint left: the shaped lines and where they were drawn, to find a point in the text and the text at a point.
struct Placed {
    lines: Vec<WrappedLine>,
    height: Pixels,
    bounds: Bounds<Pixels>,
}

/// Where a `Lines` painted, read by whoever needs to find an offset of its text.
#[derive(Clone, Default)]
pub struct LinesLayout(Rc<RefCell<Option<Placed>>>);

impl LinesLayout {
    /// The byte of the text at a point in the window: `Err` for a point past the text, with the nearest.
    pub fn index_for_position(&self, position: Point<Pixels>) -> Result<usize, usize> {
        let placed = self.0.borrow();
        let Some(Placed { lines, height, bounds }) = placed.as_ref() else {
            return Err(0);
        };
        if position.y < bounds.top() {
            return Err(0);
        }
        let mut origin = bounds.origin;
        let mut start = 0;
        for line in lines {
            let bottom = origin.y + line.size(*height).height;
            if position.y > bottom {
                origin.y = bottom;
                start += line.len() + 1;
            } else {
                return match line.index_for_position(position - origin, *height) {
                    Ok(at) => Ok(start + at),
                    Err(at) => Err(start + at),
                };
            }
        }
        Err(start.saturating_sub(1))
    }

    /// Where a byte of the text is, in the window.
    pub fn position_for_index(&self, index: usize) -> Option<Point<Pixels>> {
        let placed = self.0.borrow();
        let Placed { lines, height, bounds } = placed.as_ref()?;
        let mut origin = bounds.origin;
        let mut start = 0;
        for line in lines {
            let end = start + line.len();
            if index < start {
                break;
            } else if index > end {
                origin.y += line.size(*height).height;
                start = end + 1;
            } else {
                return Some(origin + line.position_for_index(index - start, *height)?);
            }
        }
        None
    }
}

/// What a `Lines` takes from the style it sits in, when it asks for its place.
pub struct Set {
    runs: Vec<TextRun>,
    size: Pixels,
    height: Pixels,
    align: TextAlign,
    wrap: bool,
    seed: u64,
}

/// A paragraph of plain text, one run of the inherited style, with the line height unrounded.
pub struct Lines {
    text: SharedString,
    marked: Option<(Range<usize>, Hsla)>,
    seed: u64,
    layout: LinesLayout,
}

impl Lines {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Lines {
            text: text.into(),
            marked: None,
            seed: 0,
            layout: LinesLayout::default(),
        }
    }

    /// A range of the text on a background, as the selection marks it.
    pub fn marked(mut self, range: Range<usize>, color: Hsla) -> Self {
        self.marked = Some((range, color));
        self
    }

    /// Whether a block that is half a pixel too tall for whole pixels goes up or down follows `seed`, so that a run of equal
    /// blocks (the feed's notices) is at most half a pixel off the page's in all, and not that much each.
    pub fn dither(mut self, seed: u64) -> Self {
        self.seed = seed;
        self
    }

    pub fn layout(&self) -> LinesLayout {
        self.layout.clone()
    }
}

/// A height of text in whole device pixels. The layout takes a measured size up to them, which is a pixel more than the page's
/// for every block that is a fraction tall; the nearest is at most half a pixel off, and not more for more lines. A half goes up
/// for an even `seed` and down for an odd one, so that a run of equal blocks is half a pixel off in all and not each.
fn fit(height: f32, scale: f32, seed: u64) -> f32 {
    let device = height * scale;
    let half = (device - device.floor() - 0.5).abs() < 1e-3;
    let snapped = match (half, seed.is_multiple_of(2)) {
        (true, true) => device.ceil(),
        (true, false) => device.floor(),
        _ => device.round(),
    };
    snapped / scale
}

fn shape(text: &SharedString, set: &Set, width: Option<Pixels>, window: &Window) -> Vec<WrappedLine> {
    window
        .text_system()
        .shape_text(text.clone(), set.size, &set.runs, width.filter(|_| set.wrap), None)
        .map(|lines| lines.into_vec())
        .unwrap_or_default()
}

impl Element for Lines {
    type RequestLayoutState = Rc<Set>;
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
        _: &mut App,
    ) -> (LayoutId, Rc<Set>) {
        let style = window.text_style();
        let rem = window.rem_size();
        let size = style.font_size.to_pixels(rem);
        let run = style.to_run(self.text.len());
        let runs = match &self.marked {
            Some((r, color)) if r.start < r.end && r.end <= self.text.len() => {
                let on = TextRun {
                    background_color: Some(*color),
                    ..run.clone()
                };
                [
                    (0, r.start, &run),
                    (r.start, r.end, &on),
                    (r.end, self.text.len(), &run),
                ]
                .into_iter()
                .filter(|(a, b, _)| a < b)
                .map(|(a, b, run)| TextRun {
                    len: b - a,
                    ..run.clone()
                })
                .collect()
            }
            _ => vec![run],
        };
        let set = Rc::new(Set {
            runs,
            size,
            height: style.line_height.to_pixels(size.into(), rem),
            align: style.text_align,
            wrap: style.white_space == WhiteSpace::Normal,
            seed: self.seed,
        });
        let (text, measured) = (self.text.clone(), set.clone());
        let key = (text.clone(), set.runs.clone(), size, set.height, set.wrap, set.seed);
        let id = window.request_keyed_measured_layout(Style::default(), key, move |known, available, window, _| {
            let width = known.width.or(match available.width {
                AvailableSpace::Definite(w) => Some(w),
                _ => None,
            });
            let mut out = Size::<Pixels>::default();
            for line in shape(&text, &measured, width, window) {
                let one = line.size(measured.height);
                out.height += one.height;
                out.width = out.width.max(one.width).ceil();
            }
            out.height = px(fit(f32::from(out.height), window.scale_factor(), measured.seed));
            out
        });
        (id, set)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Rc<Set>,
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        set: &mut Rc<Set>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        // Shaped again at the room it was given, which is what it was measured at, so that the lines are the ones counted.
        let lines = shape(&self.text, set, Some(bounds.size.width), window);
        let mut origin = bounds.origin;
        for line in &lines {
            line.paint_background(origin, set.height, set.align, Some(bounds), window, cx)
                .ok();
            line.paint(origin, set.height, set.align, Some(bounds), window, cx).ok();
            origin.y += line.size(set.height).height;
        }
        *self.layout.0.borrow_mut() = Some(Placed {
            lines,
            height: set.height,
            bounds,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::fit;
    use core::prelude::v1::test;

    #[test]
    fn a_block_is_the_nearest_whole_pixel_and_a_half_goes_by_the_seed() {
        assert_eq!(fit(24.375, 1., 0), 24., "a message of one line");
        assert_eq!(
            fit(390., 1., 1),
            390.,
            "sixteen lines of it add up, and are not 16 times 24"
        );
        assert_eq!(fit(19.5, 1., 0), 20., "a notice of one line, up");
        assert_eq!(fit(19.5, 1., 1), 19., "and down for the next");
        assert_eq!(fit(58.5, 1., 3), 58.);
    }

    #[test]
    fn at_twice_the_pixels_a_half_is_a_pixel() {
        assert_eq!(fit(19.5, 2., 1), 19.5);
        assert_eq!(fit(24.375, 2., 0), 24.5);
    }
}

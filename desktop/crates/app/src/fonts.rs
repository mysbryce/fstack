//! The fonts the page uses, built by `tools/fonts.py` and embedded in the binary.

use gpui_kit::{App, FontFeatures, SharedString};
use std::borrow::Cow;

/// `fstack Sans <size>` is Google Sans Flex cut at the optical size `<size>`, with Sarabun for Thai, as in the page's
/// font stack: Chrome sets that axis to the font size and GPUI cannot, so each size has its own family. And one
/// `fstack Mono`: JetBrains Mono with Sarabun. Merged families because GPUI on Windows falls back only to system fonts.
macro_rules! faces {
    ($($size:literal),*) => {
        /// The sizes in px that have a family. Keep in step with SIZES in tools/fonts.py.
        const SIZES: &[f32] = &[$($size as f32),*];
        const SANS: &[&[u8]] = &[$(
            include_bytes!(concat!("../fonts/fstack-sans-", $size, "-Regular.ttf")),
            include_bytes!(concat!("../fonts/fstack-sans-", $size, "-Medium.ttf")),
            include_bytes!(concat!("../fonts/fstack-sans-", $size, "-SemiBold.ttf")),
        )*];
    };
}
faces!(10, 11, 12, 13, 14, 15, 16, 18, 20, 24);

/// The one family of the mono faces.
pub const MONO: &str = "fstack Mono";

const MONO_FACES: [&[u8]; 3] = [
    include_bytes!("../fonts/fstack-mono-Regular.ttf"),
    include_bytes!("../fonts/fstack-mono-Medium.ttf"),
    include_bytes!("../fonts/fstack-mono-SemiBold.ttf"),
];

/// `tracking-tight` headings: SemiBold with each advance 0.025em shorter (tools/fonts.py), for the sizes the page uses.
macro_rules! tight {
    ($($size:literal),*) => {
        const TIGHT_SIZES: &[f32] = &[$($size as f32),*];
        const TIGHT: &[&[u8]] = &[$(include_bytes!(concat!("../fonts/fstack-sans-tight-", $size, "-SemiBold.ttf"))),*];
    };
}
tight!(15, 18, 24);

pub fn register(cx: &mut App) {
    let faces = SANS
        .iter()
        .chain(&MONO_FACES)
        .chain(TIGHT)
        .map(|face| Cow::Borrowed(*face))
        .collect();
    cx.text_system().add_fonts(faces).expect("the embedded fonts load");
}

/// OpenType features for every text. DirectWrite applies only the features it is given once there are any, and GPUI gives
/// it `liga`, `clig` and `calt`: without `kern` the text is about half a percent wider than the browser's, and lines
/// wrap at other words.
pub fn features() -> FontFeatures {
    FontFeatures(std::sync::Arc::new(vec![("kern".to_owned(), 1)]))
}

/// `tabular-nums`: figures of one width, so a clock or a count does not shift as it changes.
pub fn tabular() -> FontFeatures {
    FontFeatures(std::sync::Arc::new(vec![
        ("kern".to_owned(), 1),
        ("tnum".to_owned(), 1),
    ]))
}

fn nearest(sizes: &[f32], size: f32) -> f32 {
    sizes
        .iter()
        .copied()
        .min_by(|a, b| (a - size).abs().total_cmp(&(b - size).abs()))
        .expect("there are sizes")
}

/// The ascent and descent of the font in em, in the browser and in the family GPUI draws `size` px text with: the sans
/// families carry the metrics tools/fonts.py gives them (`line_metrics`), the browser's whole px at their own size.
pub fn metrics(size: f32, mono: bool) -> [(f32, f32); 2] {
    if mono {
        return [(1.02, 0.3); 2];
    }
    let real = (0.966, 0.286);
    let cut = nearest(SIZES, size);
    let whole = |em: f32| (em * cut).round();
    [real, ((whole(real.0) - 0.25) / cut, (whole(real.1) + 0.25) / cut)]
}

/// The family for tight text of `size` px: SemiBold only.
// shortcut: the tight faces are cut for 15, 18 and 24 px; at another text size the nearest one is a little off.
pub fn tight(size: f32) -> SharedString {
    format!("fstack Sans Tight {}", nearest(TIGHT_SIZES, size)).into()
}

/// The family for text of `size` px (the nearest size that has one).
pub fn sans(size: f32) -> SharedString {
    format!("fstack Sans {}", nearest(SIZES, size)).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_nearest_size() {
        assert_eq!(sans(12.), "fstack Sans 12");
        assert_eq!(sans(12.9), "fstack Sans 13");
        assert_eq!(sans(16.2), "fstack Sans 16");
        assert_eq!(sans(40.), "fstack Sans 24");
        assert_eq!(tight(17.), "fstack Sans Tight 18");
    }

    #[test]
    fn every_size_has_its_three_weights() {
        assert_eq!(SANS.len(), SIZES.len() * 3);
    }
}

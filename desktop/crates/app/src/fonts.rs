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
faces!(
    10, 11, 12, 13, 14, 15, 16, 18, 20, 24, // the default text size
    9.625, 10.5, 11.2, 12.25, 13.125, 15.75, 21, // a 14px root
    12.375, 13.5, 14.4, 16.875, 20.25, 27, // 18px
    13.75, 17.5, 18.75, 22.5, 30, 15.01 // 20px, and its text-xs
);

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
tight!(15, 18, 24, 13.125, 15.75, 21, 16.875, 20.25, 27, 18.75, 22.5, 30);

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
    let up = raise(cut);
    [real, ((whole(real.0) - up) / cut, (whole(real.1) + up) / cut)]
}

/// How much higher than its metrics a cut sets its text, in px. Keep in step with RAISE in tools/fonts.py.
fn raise(cut: f32) -> f32 {
    if cut == 12.25 || cut == 15.01 { 0.75 } else { 0.25 }
}

/// The family for tight text of `size` px: SemiBold only.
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
        assert_eq!(sans(0.875 * 18.), "fstack Sans 15.75");
        assert_eq!(sans(40.), "fstack Sans 30");
        assert_eq!(tight(17.), "fstack Sans Tight 16.875");
    }

    #[test]
    fn every_size_has_its_three_weights() {
        assert_eq!(SANS.len(), SIZES.len() * 3);
    }
}

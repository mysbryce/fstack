//! The fonts the page uses, built by `tools/fonts.py` and embedded in the binary.

use gpui_kit::{App, SharedString};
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
faces!(10, 11, 12, 13, 14, 15, 16, 18, 20);

const MONO: [&[u8]; 3] = [
    include_bytes!("../fonts/fstack-mono-Regular.ttf"),
    include_bytes!("../fonts/fstack-mono-Medium.ttf"),
    include_bytes!("../fonts/fstack-mono-SemiBold.ttf"),
];

pub fn register(cx: &mut App) {
    let faces = SANS.iter().chain(&MONO).map(|face| Cow::Borrowed(*face)).collect();
    cx.text_system().add_fonts(faces).expect("the embedded fonts load");
}

/// The family for text of `size` px (the nearest size that has one).
pub fn sans(size: f32) -> SharedString {
    let nearest = SIZES
        .iter()
        .copied()
        .min_by(|a, b| (a - size).abs().total_cmp(&(b - size).abs()));
    format!("fstack Sans {}", nearest.expect("there are sizes")).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_nearest_size() {
        assert_eq!(sans(12.), "fstack Sans 12");
        assert_eq!(sans(12.9), "fstack Sans 13");
        assert_eq!(sans(16.2), "fstack Sans 16");
        assert_eq!(sans(40.), "fstack Sans 20");
    }

    #[test]
    fn every_size_has_its_three_weights() {
        assert_eq!(SANS.len(), SIZES.len() * 3);
    }
}

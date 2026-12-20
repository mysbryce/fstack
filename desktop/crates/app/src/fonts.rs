//! The fonts the page uses, built by `tools/fonts.py` and embedded in the binary.

use gpui_kit::App;
use std::borrow::Cow;

/// `fstack Sans` is Google Sans Flex with Sarabun for Thai, and `fstack Mono` is JetBrains Mono with it, as in the page's
/// font stacks. One merged family each, because GPUI on Windows falls back only to system fonts.
const FACES: [&[u8]; 6] = [
    include_bytes!("../fonts/fstack-sans-Regular.ttf"),
    include_bytes!("../fonts/fstack-sans-Medium.ttf"),
    include_bytes!("../fonts/fstack-sans-SemiBold.ttf"),
    include_bytes!("../fonts/fstack-mono-Regular.ttf"),
    include_bytes!("../fonts/fstack-mono-Medium.ttf"),
    include_bytes!("../fonts/fstack-mono-SemiBold.ttf"),
];

pub fn register(cx: &mut App) {
    cx.text_system()
        .add_fonts(FACES.iter().map(|face| Cow::Borrowed(*face)).collect())
        .expect("the embedded fonts load");
}

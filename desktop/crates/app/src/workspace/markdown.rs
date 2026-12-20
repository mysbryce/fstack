//! `components/common/markdown.tsx` and the `.md` rules of `index.css`: agent output as GitHub-flavored Markdown.

use crate::ui::Ui;
use gpui_kit::*;

/// `<Md text={text} />` as a block the caller may style further (`border_t_1().px(..)`, `text_color(..)`). `id` tells this
/// use from the others on the page: it names the buttons and scroll areas inside.
// shortcut: placeholder until the renderer is written.
pub fn md(_ui: &Ui, _id: impl Into<SharedString>, text: &str) -> Div {
    div().child(text.to_owned())
}

//! How wide a text sets, for layouts the browser decides from content (a table's columns, a grid's `auto` column).

use crate::fonts;
use gpui_kit::*;

/// Which face a text is set in.
#[derive(Clone, Copy)]
pub enum Face {
    /// The page's sans at `size` px, with Thai from Sarabun.
    Sans,
    /// Sans with `tabular-nums`.
    Figures,
    Mono,
}

/// The width in px of `text` on one line.
pub fn text_width(window: &Window, text: &str, face: Face, weight: f32, size: f32) -> f32 {
    let mut face_font = font(match face {
        Face::Sans | Face::Figures => fonts::sans(size),
        Face::Mono => fonts::MONO.into(),
    });
    face_font.weight = FontWeight(weight);
    face_font.features = if matches!(face, Face::Figures) {
        fonts::tabular()
    } else {
        fonts::features()
    };
    let run = TextRun {
        len: text.len(),
        font: face_font,
        color: black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(text.to_owned().into(), px(size), &[run], None)
        .width
        .into()
}

/// The width of a column that is as wide as its widest text (`grid-cols-[auto_1fr]`). A box exactly as wide as its text
/// sometimes wraps the last letter, so it gets a pixel more.
pub fn widest(window: &Window, texts: impl IntoIterator<Item = String>, face: Face, size: f32) -> f32 {
    let widest = texts
        .into_iter()
        .map(|t| text_width(window, &t, face, 400., size))
        .fold(0., f32::max);
    widest.ceil() + 1.
}

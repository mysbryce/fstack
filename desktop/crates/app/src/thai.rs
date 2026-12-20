//! Line breaks inside Thai text.

use icu_segmenter::WordSegmenter;
use std::borrow::Cow;

fn is_thai(c: char) -> bool {
    ('\u{0E00}'..='\u{0E7F}').contains(&c)
}

/// `text` with a zero-width space at each word boundary inside Thai, so GPUI can wrap there as a browser does.
/// Thai is written without spaces and GPUI breaks lines only at spaces, so a long Thai run would overflow its box.
/// Copied text must drop U+200B again.
pub fn breakable(text: &str) -> Cow<'_, str> {
    if !text.chars().any(is_thai) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + text.len() / 4);
    let mut last = 0;
    for at in WordSegmenter::new_auto(Default::default()).segment_str(text) {
        let inside_thai =
            text[..at].chars().next_back().is_some_and(is_thai) && text[at..].chars().next().is_some_and(is_thai);
        if inside_thai {
            out.push_str(&text[last..at]);
            out.push('\u{200B}');
            last = at;
        }
    }
    out.push_str(&text[last..]);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_word_boundaries_in_thai_only() {
        assert_eq!(breakable("ภาษาไทย"), "ภาษา\u{200B}ไทย");
        assert_eq!(
            breakable("Sample docs ภาษาไทย (ok)"),
            "Sample docs ภาษา\u{200B}ไทย (ok)"
        );
    }

    #[test]
    fn leaves_other_text_alone() {
        assert!(matches!(breakable("Sample storefront"), Cow::Borrowed(_)));
    }
}

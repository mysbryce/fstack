//! `client/src/components/tabs/edit.ts` and the completion bookkeeping of `code-editor.tsx`: the parts of the editor that
//! are plain text work. Offsets are bytes of the text; the language server's columns are UTF-16 units (`utf16`).

use fstack_core::Suggestion;
use std::collections::BTreeSet;

/// The lines a selection covers, from 1; `None` when nothing is selected. Ending at a line's very start leaves it out.
pub fn selected_lines(text: &str, start: usize, end: usize) -> Option<(usize, usize)> {
    if start == end {
        return None;
    }
    let line_at = |i: usize| text[..i].matches('\n').count() + 1;
    let last = if text[..end].ends_with('\n') { end - 1 } else { end };
    Some((line_at(start), line_at(last)))
}

/// The bytes of lines `from` to `to` (from 1), up to the end of the last one: what selecting those lines covers.
pub fn line_bytes(text: &str, from: usize, to: usize) -> std::ops::Range<usize> {
    let (mut at, mut start, mut end) = (0, text.len(), text.len());
    for (i, line) in text.split('\n').enumerate() {
        if i + 1 == from {
            start = at;
        }
        if i + 1 == to {
            end = at + line.len();
        }
        at += line.len() + 1;
    }
    start..end
}

pub fn indent_unit(text: &str) -> String {
    if text.lines().any(|l| l.starts_with('\t')) {
        return "\t".into();
    }
    let spaces = text.lines().find_map(|l| {
        let n = l.len() - l.trim_start_matches(' ').len();
        (2..=4).contains(&n).then_some(n).filter(|_| !l.trim().is_empty())
    });
    " ".repeat(spaces.unwrap_or(2))
}

/// Words of the file that go on from `prefix`: those in its case first, then shorter ones; at most 8.
// shortcut: words of one length are ordered by code point, not by the locale's collation; use ICU's if it shows.
pub fn complete(words: &BTreeSet<String>, prefix: &str) -> Vec<String> {
    let low = prefix.to_lowercase();
    let mut found: Vec<&String> = words
        .iter()
        .filter(|w| w.as_str() != prefix && w.to_lowercase().starts_with(&low))
        .collect();
    found.sort_by_key(|w| (!w.starts_with(prefix), w.chars().count()));
    found.into_iter().take(8).cloned().collect()
}

/// The words of a text that a word of the file's own can complete: identifiers of three characters or more.
pub fn words_of(text: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut word = String::new();
    for c in text.chars().chain(std::iter::once(' ')) {
        if is_word(c) {
            word.push(c);
            continue;
        }
        // An identifier does not start with a digit.
        let name = word.trim_start_matches(|c: char| c.is_ascii_digit());
        if name.chars().count() >= 3 {
            found.insert(name.to_owned());
        }
        word.clear();
    }
    found
}

/// JavaScript's `\w` and `$`: what a word to complete is made of.
pub fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '$'
}

/// A server's suggestions for a word, cut down as the word grows: those in its case first, the server's order kept.
pub fn narrow(items: &[Suggestion], prefix: &str) -> Vec<Suggestion> {
    let low = prefix.to_lowercase();
    let key = |s: &Suggestion| s.label.trim_start_matches(|c: char| !is_word(c)).to_owned();
    let mut kept: Vec<&Suggestion> = items
        .iter()
        .filter(|s| key(s).to_lowercase().starts_with(&low))
        .collect();
    // The word typed out in full needs no menu.
    if kept.len() == 1 && kept[0].insert == prefix {
        return Vec::new();
    }
    kept.sort_by_key(|s| !key(s).starts_with(prefix));
    kept.into_iter().cloned().collect()
}

/// The word before the caret and where it sits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    /// The caret, and the start of its line.
    pub at: usize,
    pub start: usize,
    /// The word's start, the word, and the text before it on its line.
    pub from: usize,
    pub prefix: String,
    pub head: String,
    /// The line, from 0.
    pub line: usize,
}

pub fn word_at(text: &str, at: usize) -> Word {
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let before = &text[start..at];
    let prefix_len = before.len() - before.trim_end_matches(is_word).len();
    let (head, prefix) = before.split_at(before.len() - prefix_len);
    Word {
        at,
        start,
        from: at - prefix.len(),
        prefix: prefix.to_owned(),
        head: head.to_owned(),
        line: text[..start].matches('\n').count(),
    }
}

/// Whether a server's answer for one word still holds for another: the same spot, and the word grown from it.
pub fn same_spot(a: &Word, b: &Word) -> bool {
    a.line == b.line && a.head == b.head && b.prefix.starts_with(&a.prefix)
}

/// Whether typing at `head` opens the menu by itself: after `.`, `::` or `->`.
pub fn opens_menu(head: &str) -> bool {
    head.ends_with('.') || head.ends_with("::") || head.ends_with("->")
}

/// How many UTF-16 units `s` is: the language server's columns.
pub fn utf16(s: &str) -> usize {
    s.encode_utf16().count()
}

/// The byte offset in `line` that a UTF-16 column is at; the end of the line when the column is past it.
pub fn byte_of_column(line: &str, column: usize) -> usize {
    let mut units = 0;
    for (i, c) in line.char_indices() {
        if units >= column {
            return i;
        }
        units += c.len_utf16();
    }
    line.len()
}

#[cfg(test)]
mod tests {
    use super::{
        Word, byte_of_column, complete, indent_unit, line_bytes, narrow, opens_menu, same_spot, selected_lines, utf16,
        word_at, words_of,
    };
    use fstack_core::Suggestion;

    #[test]
    fn lines_are_selected_whole_up_to_the_end_of_the_last() {
        let text = "one\ntwo\nthree\n";
        assert_eq!(&text[line_bytes(text, 2, 3)], "two\nthree");
        assert_eq!(&text[line_bytes(text, 1, 1)], "one");
        let range = line_bytes(text, 2, 3);
        assert_eq!(selected_lines(text, range.start, range.end), Some((2, 3)));
    }

    #[test]
    fn selected_lines_leave_out_the_line_a_selection_ends_at_the_start_of() {
        let text = "one\ntwo\nthree\n";
        assert_eq!(selected_lines(text, 2, 2), None);
        assert_eq!(selected_lines(text, 0, 3), Some((1, 1)));
        assert_eq!(selected_lines(text, 5, 10), Some((2, 3)));
        // A selection of whole lines ends at the next line's start.
        assert_eq!(selected_lines(text, 0, 8), Some((1, 2)));
    }

    #[test]
    fn the_indent_unit_is_the_files_own() {
        assert_eq!(indent_unit("a\n\tb"), "\t");
        assert_eq!(indent_unit("def f():\n    return 1"), "    ");
        assert_eq!(indent_unit("none"), "  ");
        // One space, or five, is no indent of a file.
        assert_eq!(indent_unit("a\n b\n     c"), "  ");
    }

    #[test]
    fn words_of_the_file_complete_in_their_case_first_then_shorter() {
        let words = ["count", "Counter", "countAll", "cart", "co"].map(String::from).into();
        assert_eq!(complete(&words, "co"), ["count", "countAll", "Counter"]);
        assert_eq!(complete(&words, "count"), ["countAll", "Counter"]);
        assert!(complete(&words, "x").is_empty());
        assert_eq!(
            words_of("let total = 5; total += 2; x1 99a ab"),
            ["let", "total"].map(String::from).into()
        );
    }

    fn s(label: &str) -> Suggestion {
        Suggestion {
            label: label.into(),
            insert: label.into(),
            kind: None,
            detail: None,
            from: None,
        }
    }

    #[test]
    fn a_servers_suggestions_narrow_as_the_word_grows_its_case_first() {
        let items = ["Total", "toString", "other", "to-do", "total"].map(s);
        let labels = |prefix| narrow(&items, prefix).into_iter().map(|s| s.label).collect::<Vec<_>>();
        assert_eq!(labels("to"), ["toString", "to-do", "total", "Total"]);
        assert_eq!(labels("tot"), ["total", "Total"]);
        assert!(narrow(&[s("total")], "total").is_empty());
        // `?.name` still matches `name`.
        assert_eq!(narrow(&[s("?.name")], "na").len(), 1);
    }

    #[test]
    fn the_word_before_the_caret_and_whether_an_answer_still_holds() {
        let text = "let a = 1;\n  cart.to";
        let w = word_at(text, text.len());
        assert_eq!(
            w,
            Word {
                at: text.len(),
                start: 11,
                from: text.len() - 2,
                prefix: "to".into(),
                head: "  cart.".into(),
                line: 1
            }
        );
        let longer = word_at("let a = 1;\n  cart.tot", 21);
        assert!(same_spot(&w, &longer) && !same_spot(&longer, &w));
        assert!(!same_spot(&w, &word_at("let a = 1;\n  cat.to", 19)));
        assert!(opens_menu("a.") && opens_menu("A::") && opens_menu("p->") && !opens_menu("a "));
    }

    #[test]
    fn columns_are_utf16_units() {
        assert_eq!(utf16("a😀b"), 4);
        assert_eq!(byte_of_column("a😀b", 3), 5);
        assert_eq!(byte_of_column("ab", 9), 2);
        assert_eq!(byte_of_column("ไทย", 1), 3);
    }
}

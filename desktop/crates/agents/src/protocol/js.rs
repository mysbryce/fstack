//! JavaScript's string rules where `protocol.ts` leans on them: what `\s` and `trim` count as white space, and
//! `slice` counting UTF-16 units. Golden outputs are the TypeScript's, so these must agree with it to the character.

/// JavaScript's `\s`: Unicode's White_Space, less U+0085, plus U+FEFF.
pub fn is_space(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

/// `String.prototype.trim`.
pub fn trim(s: &str) -> &str {
    s.trim_matches(is_space)
}

/// `s.replace(/\s+/g, " ")`.
pub fn collapse(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut gap = false;
    for c in s.chars() {
        if !is_space(c) {
            out.push(c);
        } else if !gap {
            out.push(' ');
        }
        gap = is_space(c);
    }
    out
}

/// `s.length`: UTF-16 units.
pub fn len16(s: &str) -> usize {
    s.encode_utf16().count()
}

// shortcut: a slice through a surrogate pair gives U+FFFD where JavaScript keeps half of it, which no UTF-8 writer
// keeps either; upgrade only if a lone half must round-trip.

/// `s.slice(0, n)`.
pub fn head(s: &str, n: usize) -> String {
    let mut out = String::new();
    let mut used = 0;
    for c in s.chars() {
        let w = c.len_utf16();
        if used + w > n {
            if used < n {
                out.push('\u{fffd}');
            }
            break;
        }
        used += w;
        out.push(c);
    }
    out
}

/// `s.slice(-n)`.
pub fn tail(s: &str, n: usize) -> String {
    let skip = len16(s).saturating_sub(n);
    let mut out = String::new();
    let mut at = 0;
    for c in s.chars() {
        let w = c.len_utf16();
        if at >= skip {
            out.push(c);
        } else if at + w > skip {
            out.push('\u{fffd}');
        }
        at += w;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn space_is_the_javascript_one() {
        assert!(is_space('\u{feff}') && is_space('\u{a0}') && is_space('\u{2028}') && is_space('\t'));
        assert!(!is_space('\u{85}') && !is_space('\u{200b}') && !is_space('\u{180e}') && !is_space('x'));
        assert_eq!(trim("\u{feff} x\u{85}\n"), "x\u{85}");
        assert_eq!(collapse("a \t\n b\u{a0}\u{a0}c  "), "a b c ");
    }

    #[test]
    fn slices_count_utf16_units() {
        assert_eq!(len16("a🎉ก"), 4);
        assert_eq!(head("a🎉b", 3), "a🎉");
        assert_eq!(head("a🎉b", 2), "a\u{fffd}");
        assert_eq!(head("ab", 9), "ab");
        assert_eq!(tail("a🎉b", 2), "\u{fffd}b");
        assert_eq!(tail("a🎉b", 3), "🎉b");
        assert_eq!(tail("ab", 9), "ab");
    }
}

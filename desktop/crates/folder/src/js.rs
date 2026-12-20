//! The few JavaScript behaviours the port leans on, so results match the page's server: what `trim`, `path.resolve`,
//! `path.relative` and `Number` do.

use std::path::{Component, Path, PathBuf};

/// JavaScript's whitespace: Rust's differs (it has U+0085, and lacks the byte order mark).
pub fn is_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

pub fn trim(s: &str) -> &str {
    s.trim_matches(is_space)
}

/// `Number(s)`. shortcut: hex and `Infinity` read as NaN, when a caller needs them.
pub fn number(s: &str) -> f64 {
    let t = trim(s);
    if t.is_empty() {
        return 0.0;
    }
    // Rust reads "inf" and "nan" too; JavaScript does not.
    if t.chars().any(|c| c.is_alphabetic() && !matches!(c, 'e' | 'E')) {
        return f64::NAN;
    }
    t.parse().unwrap_or(f64::NAN)
}

/// `path.resolve(base, rel)`: joins, and removes `.` and `..` without touching the disk.
pub fn resolve(base: &Path, rel: impl AsRef<Path>) -> PathBuf {
    let mut out = PathBuf::new();
    let mut joined = base.join(rel);
    if !joined.is_absolute() {
        joined = std::env::current_dir().unwrap_or_default().join(joined);
    }
    for c in joined.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c.as_os_str()),
        }
    }
    out
}

/// `path.relative(from, to)` with `/` between parts; `to` itself when they share no root (another drive).
pub fn relative(from: &Path, to: &Path) -> String {
    let (a, b) = (resolve(from, ""), resolve(to, ""));
    let (a, b): (Vec<_>, Vec<_>) = (a.components().collect(), b.components().collect());
    // Windows paths do not care about case.
    let same = |x: &Component, y: &Component| {
        if cfg!(windows) {
            x.as_os_str().eq_ignore_ascii_case(y.as_os_str())
        } else {
            x == y
        }
    };
    let n = a.iter().zip(&b).take_while(|(x, y)| same(x, y)).count();
    if n == 0 {
        return to.to_string_lossy().into_owned();
    }
    let ups = std::iter::repeat_n("..".to_owned(), a.len() - n);
    let rest = b[n..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned());
    ups.chain(rest).collect::<Vec<_>>().join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_and_relates_without_the_disk() {
        let base = if cfg!(windows) {
            Path::new(r"C:\a\b")
        } else {
            Path::new("/a/b")
        };
        assert_eq!(resolve(base, "../c/./d"), base.parent().unwrap().join("c").join("d"));
        assert_eq!(relative(base, &base.join("x").join("y")), "x/y");
        assert_eq!(relative(base, base), "");
        assert_eq!(relative(base, &base.parent().unwrap().join("c")), "../c");
        assert_eq!(relative(base, &base.join("..")), "..");
    }

    #[test]
    fn numbers_and_spaces_read_as_javascript_does() {
        assert_eq!(number(" 12 "), 12.0);
        assert_eq!(number(""), 0.0);
        assert!(number("1x").is_nan() && number("inf").is_nan() && number("nan").is_nan());
        assert_eq!(number("1e1"), 10.0);
        assert_eq!(trim("\u{feff} a \u{a0}"), "a");
        assert_eq!(trim("\u{85}a"), "\u{85}a");
    }
}

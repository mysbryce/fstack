//! String order as the page's server gets it from `localeCompare` (ICU, the English locale), which sorts files, graph
//! nodes and completions. Byte order would put "B" before "a" and "_" after digits.

use icu_collator::options::{CollatorOptions, Strength};
use icu_collator::preferences::CollationNumericOrdering;
use icu_collator::{Collator, CollatorBorrowed, CollatorPreferences};
use std::cmp::Ordering;
use std::sync::LazyLock;

fn build(numeric: bool, base: bool) -> CollatorBorrowed<'static> {
    let mut prefs = CollatorPreferences::default();
    if numeric {
        prefs.numeric_ordering = Some(CollationNumericOrdering::True);
    }
    let mut options = CollatorOptions::default();
    if base {
        options.strength = Some(Strength::Primary);
    }
    Collator::try_new(prefs, options).expect("the collation data is compiled in")
}

static PLAIN: LazyLock<CollatorBorrowed<'static>> = LazyLock::new(|| build(false, false));
static NUMERIC: LazyLock<CollatorBorrowed<'static>> = LazyLock::new(|| build(true, false));
static BASE_NUMERIC: LazyLock<CollatorBorrowed<'static>> = LazyLock::new(|| build(true, true));

/// `a.localeCompare(b)`.
pub fn compare(a: &str, b: &str) -> Ordering {
    PLAIN.compare(a, b)
}

/// `a.localeCompare(b, undefined, { numeric: true })`: "file2" before "file10".
pub fn compare_numeric(a: &str, b: &str) -> Ordering {
    NUMERIC.compare(a, b)
}

/// `a.localeCompare(b, undefined, { numeric: true, sensitivity: "base" })`: case and accents do not count.
pub fn compare_base_numeric(a: &str, b: &str) -> Ordering {
    BASE_NUMERIC.compare(a, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_as_localecompare_does() {
        let mut names = [
            "b", "B", "a", "_x", "-x", ".x", "1", "10", "2", "a-b", "ab", "File10", "file2", "é", "e",
        ];
        names.sort_by(|a, b| compare_numeric(a, b));
        assert_eq!(
            names,
            [
                "_x", "-x", ".x", "1", "2", "10", "a", "a-b", "ab", "b", "B", "e", "é", "file2", "File10"
            ]
        );
        assert_eq!(compare_base_numeric("E", "é"), Ordering::Equal);
        assert_eq!(compare("a", "B"), Ordering::Less);
    }
}

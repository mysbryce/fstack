//! `useFormat` of `client/src/lib/prefs.ts`: the clock time and the compact count, as Chrome's `Intl` writes them.

use fstack_core::Locale;
use jiff::{Timestamp, tz::TimeZone};

/// `Intl.DateTimeFormat(tag, { hour: "2-digit", minute: "2-digit" })` in the system's time zone: "05:13 AM" in English
/// and "17:13" in Thai, which keeps the 24-hour clock.
pub fn time(locale: Locale, ms: u64) -> String {
    let Ok(at) = Timestamp::from_millisecond(i64::try_from(ms).unwrap_or(i64::MAX)) else {
        return String::new();
    };
    let at = at.to_zoned(TimeZone::system());
    let (hour, minute) = (at.hour(), at.minute());
    match locale {
        Locale::En => format!(
            "{:02}:{minute:02} {}",
            (hour + 11) % 12 + 1,
            if hour < 12 { "AM" } else { "PM" }
        ),
        Locale::Th => format!("{hour:02}:{minute:02}"),
    }
}

/// `Intl.NumberFormat(tag, { notation: "compact", maximumFractionDigits: 1 })`: 1234 is "1.2K", 12345678 is "12.3M".
// shortcut: Thai prints "K" and "M" too, as the page's headless Chrome does; real Thai units (พัน, ล้าน) wait for a Chrome that has them.
pub fn count(n: u64) -> String {
    const UNITS: [(f64, &str); 4] = [(1e12, "T"), (1e9, "B"), (1e6, "M"), (1e3, "K")];
    // Rounded to one decimal, half away from zero as `Intl` does; a result that reaches 1000 moves up a unit.
    let tenth = |v: f64| (v * 10.).round() / 10.;
    let n = n as f64;
    let mut found = None;
    for (i, (size, unit)) in UNITS.iter().enumerate() {
        if n >= *size {
            let v = tenth(n / size);
            found = Some(match (v >= 1000., i.checked_sub(1)) {
                (true, Some(up)) => (tenth(n / UNITS[up].0), UNITS[up].1),
                _ => (v, *unit),
            });
            break;
        }
    }
    match found {
        Some((v, unit)) => format!("{}{unit}", trim(v)),
        None => trim(tenth(n)),
    }
}

fn trim(v: f64) -> String {
    let text = format!("{v:.1}");
    text.strip_suffix(".0").unwrap_or(&text).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the page's Chrome printed for each of these.
    #[test]
    fn counts_are_chromes_compact_notation() {
        let cases = [
            (0, "0"),
            (5, "5"),
            (999, "999"),
            (1000, "1K"),
            (1234, "1.2K"),
            (9999, "10K"),
            (12345, "12.3K"),
            (99999, "100K"),
            (150_000, "150K"),
            (999_999, "1M"),
            (1_234_567, "1.2M"),
            (12_000_000, "12M"),
            (123_456_789, "123.5M"),
            (1_000_000_000, "1B"),
        ];
        for (n, want) in cases {
            assert_eq!(count(n), want, "{n}");
        }
    }

    #[test]
    fn the_clock_is_twelve_hours_in_english_and_twenty_four_in_thai() {
        // Noon UTC in a zone whose offset is a whole number of hours may fall on either side of midnight: compare shapes.
        let en = time(Locale::En, 1_700_000_001_000);
        let th = time(Locale::Th, 1_700_000_001_000);
        assert!(en.ends_with("AM") || en.ends_with("PM"), "{en}");
        assert_eq!(en.len(), 8);
        assert_eq!(th.len(), 5);
        assert_eq!(&en[2..3], ":");
        assert_eq!(&th[2..3], ":");
    }
}

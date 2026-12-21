//! What a failed turn means and how long to wait before trying again (server/runtime/retry.ts).

use fstack_core::{FailureKind, Rest};

use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp, Zoned};
use regex::Regex;
use std::sync::LazyLock;

/// Stands for "until the user changes something": a config that cannot work as set. JavaScript's largest date.
pub const FOREVER: u64 = 8_640_000_000_000_000;

fn re(pattern: &str) -> Regex {
    Regex::new(&format!("(?i){pattern}")).expect("a fixed pattern")
}

// Order matters: a quota message often also says "try again", and a bad model name is not a network fault.
static QUOTA: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"usage limit|hit your (usage )?limit|limit reached|limit exceeded|quota|resource_exhausted|rate.?limit|too many requests|\b429\b|insufficient (credit|balance|funds)|credit balance|out of credits",
    )
});
static FATAL: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"unrecognized_model|unknown model|invalid model|issue with the selected model|not recognized as a known model|model .*(not found|not supported|not available|does not exist)|invalid api key|api key|unauthori[sz]ed|\b40[13]\b|authenticat|not logged in|please (run )?/?login|log ?in again|could not start",
    )
});
static TRANSIENT: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"overloaded|\b(500|502|503|504|529)\b|unavailable|timed? ?out|deadline_exceeded|econnreset|econnrefused|etimedout|eai_again|enotfound|socket hang up|network|connection (error|reset|closed|refused)|stream (disconnected|error)|temporar|internal (server )?error|try again",
    )
});

pub fn classify_failure(error: &str) -> FailureKind {
    if QUOTA.is_match(error) {
        FailureKind::Quota
    } else if FATAL.is_match(error) {
        FailureKind::Fatal
    } else if TRANSIENT.is_match(error) {
        FailureKind::Transient
    } else {
        FailureKind::Unknown
    }
}

fn unit_ms(unit: &str) -> u64 {
    match unit.chars().next().map(|c| c.to_ascii_lowercase()) {
        Some('d') => 86_400_000,
        Some('h') => 3_600_000,
        Some('m') => 60_000,
        Some('s') => 1000,
        _ => 0,
    }
}

static EPOCH: LazyLock<Regex> = LazyLock::new(|| re(r"limit reached\|(\d{10})\b"));
static AFTER: LazyLock<Regex> = LazyLock::new(|| re(r"retry[- ]after:?\s*(\d+)\s*(?:s|sec|seconds?)?\b"));
static SPAN: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?:try again|retry|resets?|available|wait)\s+(?:in|after)\s+((?:\d+\s*(?:days?|d|hours?|hrs?|h|minutes?|mins?|m|seconds?|secs?|s)\b[\s,]*(?:and\s+)?)+)",
    )
});
static PART: LazyLock<Regex> = LazyLock::new(|| re(r"(\d+)\s*([a-z]+)"));
static CLOCK: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?:resets?|try again|available)\s+(?:at\s+)?(\d{1,2})(?::(\d{2}))?\s*(am|pm)?\b"));

/// The local time on `now`'s day (or the next, when that has passed) at `hour`:`minute`, as `setHours` reads it: an hour
/// past 23 rolls into the next day.
fn clock_time(now: u64, hour: i64, minute: i64) -> Option<u64> {
    let tz = TimeZone::system();
    let today = Timestamp::from_millisecond(now as i64)
        .ok()?
        .to_zoned(tz.clone())
        .date();
    let at = |date: jiff::civil::Date| -> Option<Zoned> {
        let day = date
            .at(0, 0, 0, 0)
            .checked_add(SignedDuration::from_secs(hour * 3600 + minute * 60))
            .ok()?;
        day.to_zoned(tz.clone()).ok()
    };
    let first = at(today)?;
    let found = if first.timestamp().as_millisecond() as u64 <= now {
        at(today.tomorrow().ok()?)?
    } else {
        first
    };
    Some(found.timestamp().as_millisecond() as u64)
}

/// When a limit message says it lifts, as a timestamp. Clock times are read in this machine's time zone.
pub fn reset_time(error: &str, now: u64) -> Option<u64> {
    // Older claude format: "Claude AI usage limit reached|1734567890".
    if let Some(c) = EPOCH.captures(error) {
        return Some(c[1].parse::<u64>().ok()? * 1000);
    }
    if let Some(c) = AFTER.captures(error) {
        return Some(now + c[1].parse::<u64>().ok()? * 1000);
    }
    if let Some(c) = SPAN.captures(error) {
        let ms: u64 = PART
            .captures_iter(&c[1])
            .map(|p| p[1].parse::<u64>().unwrap_or(0) * unit_ms(&p[2]))
            .sum();
        if ms > 0 {
            return Some(now + ms);
        }
    }
    let c = CLOCK.captures(error)?;
    if c.get(2).is_none() && c.get(3).is_none() {
        return None;
    }
    let mut hour = c[1].parse::<i64>().ok()?;
    match c.get(3).map(|m| m.as_str().to_ascii_lowercase()).as_deref() {
        Some("pm") => hour = hour % 12 + 12,
        Some(_) => hour %= 12,
        None => {}
    }
    clock_time(now, hour, c.get(2).map_or(0, |m| m.as_str().parse().unwrap_or(0)))
}

/// `delay` spread by 20% either way, by `unit` in 0..1.
pub fn jitter(delay: u64, unit: f64) -> u64 {
    (delay as f64 * (0.8 + unit * 0.4)).round() as u64
}

/// How long to wait before running the same turn again on the same CLI, or None to stop trying it. Waits by attempt;
/// quota and fatal failures are not retried in place.
pub fn retry_delay(kind: FailureKind, error: &str, attempt: u32, now: u64) -> Option<u64> {
    match kind {
        // A limit that lifts within two minutes is cheaper to wait out than to hand over.
        FailureKind::Quota => {
            let wait = reset_time(error, now)?.saturating_sub(now);
            (wait <= 120_000 && attempt < 2).then_some(wait.max(5000))
        }
        FailureKind::Transient => [10_000, 30_000].get(attempt as usize).copied(),
        FailureKind::Unknown => [10_000].get(attempt as usize).copied(),
        FailureKind::Fatal => None,
    }
}

/// Until when an orchestrator config rests after it gave up. Each strike in a row doubles the rest.
pub fn rest_until(kind: FailureKind, error: &str, strikes: u32, now: u64) -> u64 {
    let double = |base: u64, max: u64| now + (base.saturating_mul(1 << strikes.min(30))).min(max);
    match kind {
        FailureKind::Fatal => FOREVER,
        FailureKind::Quota => reset_time(error, now).unwrap_or_else(|| double(30 * 60_000, 4 * 3_600_000)),
        _ => double(5 * 60_000, 3_600_000),
    }
}

/// The first config that is not resting, so the primary is used again as soon as it can be. None when all rest.
pub fn pick_config(rests: &[Rest], count: usize, now: u64) -> Option<usize> {
    (0..count).find(|&i| rests.get(i).is_none_or(|r| r.until <= now))
}

/// Local clock time for notes: "14:05", with the weekday when it is not today.
pub fn clock(at: u64) -> String {
    let tz = TimeZone::system();
    let local = |ms: u64| {
        Timestamp::from_millisecond(ms as i64)
            .unwrap_or_default()
            .to_zoned(tz.clone())
    };
    let (then, today) = (local(at), local(crate::state::now_ms()));
    let day = if then.date() == today.date() {
        String::new()
    } else {
        format!(
            "{} ",
            ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][then.weekday().to_monday_zero_offset() as usize]
        )
    };
    format!("{day}{:02}:{:02}", then.hour(), then.minute())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A local date and time as milliseconds, as `new Date(y, m, d, h, min).getTime()` gives them.
    fn local(y: i16, mo: i8, d: i8, h: i8, min: i8) -> u64 {
        let at = jiff::civil::date(y, mo, d).at(h, min, 0, 0);
        at.to_zoned(TimeZone::system()).unwrap().timestamp().as_millisecond() as u64
    }

    #[test]
    fn the_jitter_spreads_a_wait_by_20_percent_either_way() {
        assert_eq!(
            (jitter(10_000, 0.0), jitter(10_000, 0.5), jitter(10_000, 1.0)),
            (8_000, 10_000, 12_000)
        );
    }

    #[test]
    fn sorts_failures_into_what_retrying_can_and_cannot_fix() {
        use FailureKind::*;
        let kind = classify_failure;
        assert_eq!(kind("Claude AI usage limit reached|1734567890"), Quota);
        assert_eq!(kind("You've hit your usage limit. Try again in 2 hours."), Quota);
        assert_eq!(kind("429 Too Many Requests"), Quota);
        assert_eq!(kind("RESOURCE_EXHAUSTED: quota exceeded"), Quota);
        assert_eq!(kind("unknown model \"gpt-9\""), Fatal);
        // What claude, codex and agy print for a model that does not exist.
        assert_eq!(
            kind(
                "There's an issue with the selected model (claude-bogus-9). It may not exist or you may not have access to it."
            ),
            Fatal
        );
        assert_eq!(
            kind("The 'gpt-bogus-9' model is not supported when using Codex with a ChatGPT account."),
            Fatal
        );
        assert_eq!(
            kind(
                "invalid model selection (--model \"bogus-9\" --effort \"\"): model bogus-9 is not recognized as a known model"
            ),
            Fatal
        );
        assert_eq!(kind("Invalid API key · Please run /login"), Fatal);
        assert_eq!(kind("could not start agy: spawn agy ENOENT"), Fatal);
        assert_eq!(kind("API Error: 529 Overloaded"), Transient);
        assert_eq!(kind("stream disconnected before completion"), Transient);
        assert_eq!(kind("read ECONNRESET"), Transient);
        assert_eq!(kind("codex exited with code 1"), Unknown);
    }

    #[test]
    fn reads_when_a_limit_lifts() {
        let now = local(2026, 12, 17, 13, 0);
        assert_eq!(
            reset_time("usage limit reached|1734567890", now),
            Some(1_734_567_890_000)
        );
        assert_eq!(reset_time("Retry-After: 20", now), Some(now + 20_000));
        assert_eq!(
            reset_time("Try again in 2 hours 5 minutes.", now),
            Some(now + 2 * 3_600_000 + 5 * 60_000)
        );
        assert_eq!(
            reset_time("Your limit resets 3pm", now),
            Some(local(2026, 12, 17, 15, 0))
        );
        assert_eq!(reset_time("available at 09:30", now), Some(local(2026, 12, 18, 9, 30)));
        assert_eq!(reset_time("limit reached, sorry", now), None);
        // A bare number is not a time.
        assert_eq!(reset_time("resets 3 things", now), None);
    }

    #[test]
    fn retries_in_place_only_what_a_short_wait_can_fix() {
        use FailureKind::*;
        let now = 1_000_000;
        assert_eq!(retry_delay(Transient, "", 0, now), Some(10_000));
        assert_eq!(retry_delay(Transient, "", 1, now), Some(30_000));
        assert_eq!(retry_delay(Transient, "", 2, now), None);
        assert_eq!(retry_delay(Unknown, "", 0, now), Some(10_000));
        assert_eq!(retry_delay(Unknown, "", 1, now), None);
        assert_eq!(retry_delay(Fatal, "", 0, now), None);
        assert_eq!(retry_delay(Quota, "rate limit, retry after 30s", 0, now), Some(30_000));
        assert_eq!(retry_delay(Quota, "rate limit, retry after 30s", 2, now), None);
        assert_eq!(retry_delay(Quota, "usage limit, try again in 3 hours", 0, now), None);
        assert_eq!(retry_delay(Quota, "usage limit", 0, now), None);
    }

    #[test]
    fn rests_a_failing_config_longer_with_each_strike_and_a_fatal_one_for_good() {
        use FailureKind::*;
        assert_eq!(rest_until(Fatal, "", 0, 0), FOREVER);
        assert_eq!(rest_until(Quota, "try again in 2 hours", 0, 0), 2 * 3_600_000);
        assert_eq!(rest_until(Quota, "usage limit", 0, 0), 30 * 60_000);
        assert_eq!(rest_until(Quota, "usage limit", 1, 0), 60 * 60_000);
        assert_eq!(rest_until(Quota, "usage limit", 9, 0), 4 * 3_600_000);
        assert_eq!(rest_until(Transient, "", 0, 0), 5 * 60_000);
        assert_eq!(rest_until(Unknown, "", 9, 0), 3_600_000);
    }

    #[test]
    fn prefers_the_primary_as_soon_as_it_is_rested() {
        let rests = |until: &[u64]| {
            until
                .iter()
                .map(|&until| Rest { until, strikes: 0 })
                .collect::<Vec<_>>()
        };
        assert_eq!(pick_config(&rests(&[]), 3, 10), Some(0));
        assert_eq!(pick_config(&rests(&[20]), 3, 10), Some(1));
        assert_eq!(pick_config(&rests(&[20, 20]), 3, 10), Some(2));
        assert_eq!(pick_config(&rests(&[20, 5, 20]), 3, 10), Some(1));
        assert_eq!(pick_config(&rests(&[20, 20, 20]), 3, 10), None);
        assert_eq!(pick_config(&rests(&[20, 20]), 3, 30), Some(0));
    }

    #[test]
    fn names_the_weekday_only_when_it_is_not_today() {
        let now = crate::state::now_ms();
        assert_eq!(clock(now).len(), 5);
        assert_eq!(clock(now + 3 * 86_400_000).len(), 9);
    }
}

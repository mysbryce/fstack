//! Streamed text at an even pace. A CLI writes in bursts, so a card runs a little behind what has arrived and gives it
//! out a word at a time, faster the more there is to give.

use super::markdown::is_item;
use icu_segmenter::WordSegmenter;
use std::time::Duration;

/// How far behind the CLI a card runs, in seconds: longer than the usual wait between two bursts.
const LAG: f32 = 0.6;
/// How long the pace takes to follow a change, in seconds. A quarter of `LAG` settles without swinging.
const EASE: f32 = LAG / 4.;
/// The slowest pace, in characters a second, so the last words do not crawl.
const SLOWEST: f32 = 40.;
/// The most a turn that has ended waits for its last words, in seconds.
const FINISH: f32 = 0.35;

/// A text that is still being written, and how much of it is on the card.
#[derive(Default)]
pub struct Flow {
    text: String,
    /// How many bytes of `text` are shown. It is always the end of a word.
    shown: usize,
    /// Characters given out but not shown yet: less than the next word has.
    due: f32,
    /// Characters a second.
    pace: f32,
}

impl Flow {
    /// `text` whole, for a card that was already there when the page opened.
    pub fn whole(text: &str) -> Flow {
        let mut flow = Flow::default();
        flow.set(text);
        flow.shown = text.len();
        flow
    }

    /// What has arrived so far. A text that does not go on from the last one starts again.
    pub fn set(&mut self, text: &str) {
        if !text.starts_with(&self.text) {
            *self = Flow::default();
        }
        self.text.push_str(&text[self.text.len()..]);
    }

    pub fn shown(&self) -> &str {
        &self.text[..self.shown]
    }

    pub fn done(&self) -> bool {
        self.shown == self.text.len()
    }

    /// The turn is over: the rest is out within `FINISH`. `reply` is what it said in the end, which can have a few words
    /// more than was streamed.
    pub fn finish(&mut self, reply: Option<&str>) {
        if let Some(reply) = reply.filter(|r| r.starts_with(&self.text)) {
            self.set(reply);
        }
        self.pace = self.pace.max(self.left() / FINISH);
    }

    fn left(&self) -> f32 {
        self.text[self.shown..].chars().count() as f32 - self.due
    }

    /// `passed` went by. Whether there is more on the card than before.
    pub fn advance(&mut self, passed: Duration, ended: bool) -> bool {
        if self.done() {
            (self.due, self.pace) = (0., 0.);
            return false;
        }
        let (secs, before) = (passed.as_secs_f32(), self.shown);
        if !ended {
            self.pace += (self.left() / LAG - self.pace) * (secs / EASE).min(1.);
        }
        self.pace = self.pace.max(SLOWEST);
        self.due += self.pace * secs;
        while !self.done() {
            let next = unit(
                &self.text[self.shown..],
                self.shown == 0 || self.shown().ends_with('\n'),
            );
            let len = self.text[self.shown..][..next].chars().count() as f32;
            if len > self.due {
                break;
            }
            self.shown += next;
            self.due -= len;
        }
        if self.done() {
            // Time that went by with nothing to say is not owed to the next words.
            self.due = 0.;
        }
        self.shown != before
    }
}

/// How many bytes of `rest` come next: a word, or the Markdown that would show its marks if it came in parts.
fn unit(rest: &str, line_start: bool) -> usize {
    let mut lines = rest.split_inclusive('\n');
    let line = lines.next().unwrap_or_default();
    let mut from = 0;
    if line_start {
        if line.starts_with('|') {
            // A table is one from its second line on.
            let rule = lines
                .next()
                .filter(|l| l.starts_with('|') && !l.contains(char::is_alphanumeric));
            return line.len() + rule.map_or(0, str::len);
        }
        if line.trim_start().starts_with("```") || !line.contains(char::is_alphanumeric) {
            return line.len();
        }
        from = marks(line);
    }
    let text = &line[from..];
    for (open, close) in [("**", "**"), ("`", "`"), ("[", ")")] {
        if let Some(end) = text.strip_prefix(open).and_then(|inner| inner.find(close)) {
            return from + open.len() + end + close.len();
        }
    }
    let word = WordSegmenter::new_dictionary(Default::default())
        .segment_str(text)
        .find(|&at| at > 0);
    from + word.unwrap_or(text.len())
}

/// How long the marks that open a line are: `- `, `2. `, `## `, `> `, and the space before them.
fn marks(line: &str) -> usize {
    let mut at = 0;
    loop {
        let rest = line[at..].trim_start_matches([' ', '\t']);
        let mark = rest.split_inclusive(' ').next().unwrap_or_default();
        if !(is_item(rest) || (mark.ends_with(' ') && mark.trim_end().trim_matches(['#', '>']).is_empty())) {
            return line.len() - rest.len();
        }
        at = line.len() - rest.len() + mark.len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Duration = Duration::from_millis(16);

    fn units(text: &str) -> Vec<&str> {
        let (mut at, mut out) = (0, Vec::new());
        while at < text.len() {
            let len = unit(&text[at..], at == 0 || text[..at].ends_with('\n'));
            out.push(&text[at..at + len]);
            at += len;
        }
        out
    }

    #[test]
    fn a_word_or_a_mark_of_markdown_comes_whole() {
        assert_eq!(units("Run it now"), ["Run", " ", "it", " ", "now"]);
        assert_eq!(units("ภาษาไทยดี"), ["ภาษา", "ไทย", "ดี"]);
        assert_eq!(units("a **b c** `d e`\n"), ["a", " ", "**b c**", " ", "`d e`", "\n"]);
        assert_eq!(units("- ran [x](y) ok"), ["- ran", " ", "[x](y)", " ", "ok"]);
        assert_eq!(
            units("  2. two\n## Head\n> q"),
            ["  2. two", "\n", "## Head", "\n", "> q"]
        );
        assert_eq!(
            units("```rust\nlet a\n```\n---\n"),
            ["```rust\n", "let", " ", "a", "\n", "```\n", "---\n"]
        );
        assert_eq!(
            units("| a | b |\n|---|---|\n| 1 | 2 |\n"),
            ["| a | b |\n|---|---|\n", "| 1 | 2 |\n"]
        );
        // A mark that is never closed is text.
        assert_eq!(units("**open"), ["*", "*", "open"]);
    }

    #[test]
    fn bursts_come_out_evenly_and_all_of_it_comes() {
        let words: String = (0..400).map(|n| format!("word{} ", n % 10)).collect();
        let (mut flow, mut steps) = (Flow::default(), Vec::new());
        // A burst of 60 characters every 300 ms: 200 a second.
        for n in 0..300 {
            if n % 19 == 0 {
                flow.set(&words[..(n / 19 + 1) * 60]);
            }
            let before = flow.shown().len();
            flow.advance(FRAME, false);
            assert!(flow.text.starts_with(flow.shown()));
            steps.push(flow.shown().len() - before);
        }
        // Once under way no wait is longer than 100 ms, and no step is more than a few words.
        let settled = &steps[60..];
        let wait = settled.split(|&s| s > 0).map(<[usize]>::len).max().unwrap();
        assert!(wait <= 6, "{wait} frames with nothing new: {settled:?}");
        assert!(settled.iter().all(|&s| s <= 18), "{settled:?}");
        // The rest follows in about a second, and in `FINISH` when the turn ends.
        let mut frames = 0;
        while !flow.done() {
            flow.advance(FRAME, false);
            frames += 1;
        }
        assert!(frames < 120, "{frames}");
    }

    #[test]
    fn a_long_wait_is_not_made_up_for_by_the_next_words() {
        let mut flow = Flow::default();
        flow.set("Done, with");
        flow.advance(Duration::from_secs(5), false);
        assert!(flow.done());
        flow.set("Done, with more");
        flow.advance(FRAME, false);
        assert_eq!(flow.shown(), "Done, with");
    }

    #[test]
    fn a_turn_that_ends_shows_the_rest_at_once_and_a_new_text_starts_again() {
        let mut flow = Flow::default();
        flow.set(&"a long answer ".repeat(200));
        flow.advance(FRAME, false);
        flow.finish(Some(&"a long answer ".repeat(201)));
        let mut frames = 0;
        while !flow.done() {
            flow.advance(FRAME, true);
            frames += 1;
        }
        assert!((10..30).contains(&frames), "{frames}");
        assert_eq!(flow.shown().len(), 201 * 14);
        flow.set("another one");
        assert_eq!(flow.shown(), "");
        assert_eq!(Flow::whole("open already").shown(), "open already");
    }
}

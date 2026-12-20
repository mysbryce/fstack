//! Gathers what the user typed to coding agents, for /learn-my-flow (server/agents/learn.ts).

use crate::node::{resolve, truthy};
use crate::protocol::js::{head, len16, tail, trim};
use fstack_core::{LogEntry, LogKind};
use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// Where /learn-my-flow keeps the history it gathered and the skills the agent drafts from it, kept out of git.
pub const LEARNED_DIR: &str = ".fstack/learned";
pub const HISTORY_FILE: &str = ".fstack/learned/history.md";

/// Characters of one message, of the reply end before it, of one conversation, and of the whole history.
const MESSAGE_MAX: usize = 2000;
const REPLY_MAX: usize = 300;
const CHAT_MAX: usize = 12_000;
const HISTORY_MAX: usize = 150_000;

/// Keys people paste by mistake: the history goes to a model, so they are masked.
static SECRET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?-u)\b(sk-[\w-]{20,}|gh[pousr]_\w{20,}|github_pat_\w{20,}|AKIA[0-9A-Z]{16}|xox[abpr]-[\w-]{10,}|AIza[\w-]{35})",
    )
    .unwrap()
});

/// One message the user typed, with the end of the agent's reply it answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Said {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply: Option<String>,
}

/// What one line of a transcript adds. `skip`: a program ran this conversation, not a person.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Item {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub skip: bool,
}

/// A conversation: where it ran and what the user said in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Folded {
    #[serde(rename = "where")]
    pub place: String,
    pub said: Vec<Said>,
}

pub struct Chat {
    pub source: String,
    pub place: String,
    /// Milliseconds since 1970.
    pub at: f64,
    pub said: Vec<Said>,
}

fn texts(blocks: &Value, kinds: &[&str]) -> String {
    match blocks {
        Value::Array(list) => {
            let parts: Vec<&str> = list
                .iter()
                .filter(|b| b["type"].as_str().is_some_and(|t| kinds.contains(&t)))
                .filter_map(|b| b["text"].as_str())
                .collect();
            trim(&parts.join("\n")).to_string()
        }
        Value::String(s) => trim(s).to_string(),
        _ => String::new(),
    }
}

/// A typed message as the user wrote it: a / command keeps its name and arguments, harness notes are dropped.
fn typed(text: &str) -> Option<String> {
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<command-name>([^<]*)</command-name>").unwrap());
    static ARGS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<command-args>([^<]*)</command-args>").unwrap());
    if let Some(name) = NAME.captures(text) {
        let args = ARGS.captures(text).map_or("", |a| a.get(1).map_or("", |m| m.as_str()));
        return Some(trim(&format!("{} {args}", &name[1])).to_string());
    }
    (!text.is_empty() && !text.starts_with('<') && !text.starts_with("[Request interrupted")).then(|| text.to_string())
}

fn said_by(user: String, cwd: Option<String>) -> Option<Item> {
    (!user.is_empty()).then_some(Item {
        user: Some(user),
        cwd,
        ..Item::default()
    })
}

fn reply_by(reply: String, cwd: Option<String>) -> Option<Item> {
    (!reply.is_empty()).then_some(Item {
        reply: Some(reply),
        cwd,
        ..Item::default()
    })
}

/// A line of a Claude Code transcript. `claude -p` (how fstack and other programs run it) marks its lines "sdk-cli".
pub fn claude_item(line: &str) -> Option<Item> {
    if !line.contains(r#""type":"user""#) && !line.contains(r#""type":"assistant""#) {
        return None;
    }
    let d: Value = serde_json::from_str(line).ok()?;
    if truthy(d.get("isSidechain")) {
        return None;
    }
    if d["entrypoint"] == "sdk-cli" {
        return Some(Item {
            skip: true,
            ..Item::default()
        });
    }
    let content = &d["message"]["content"];
    let cwd = d["cwd"].as_str().map(String::from);
    if d["type"] == "assistant" {
        return reply_by(texts(content, &["text"]), cwd);
    }
    if d["type"] != "user" || truthy(d.get("isMeta")) || truthy(d.get("isCompactSummary")) {
        return None;
    }
    if let Some(blocks) = content
        .as_array()
        .filter(|b| b.iter().any(|b| b["type"] == "tool_result"))
    {
        // The one tool result the user wrote: their answers to the agent's multiple-choice questions.
        static ANSWER: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"questions have been answered|has answered your questions").unwrap());
        let answer = blocks
            .iter()
            .map(|b| texts(&b["content"], &["text"]))
            .find(|t| ANSWER.is_match(t));
        return answer.and_then(|a| said_by(a, cwd));
    }
    typed(&texts(content, &["text"])).and_then(|user| said_by(user, cwd))
}

/// A line of a Codex session. `codex exec` (how fstack runs it) and subagent threads are not the user typing.
pub fn codex_item(line: &str) -> Option<Item> {
    let d: Value = serde_json::from_str(line).ok()?;
    let p = &d["payload"];
    if d["type"] == "session_meta" {
        let program = p["originator"] == "codex_exec"
            || truthy(p.get("parent_thread_id"))
            || (truthy(p.get("thread_source")) && p["thread_source"] != "user");
        return Some(if program {
            Item {
                skip: true,
                ..Item::default()
            }
        } else {
            Item {
                cwd: p["cwd"].as_str().map(String::from),
                ..Item::default()
            }
        });
    }
    if d["type"] != "response_item" || p["type"] != "message" {
        return None;
    }
    let text = texts(&p["content"], &["input_text", "output_text"]);
    if p["role"] == "assistant" {
        return reply_by(text, None);
    }
    // The first user item is the AGENTS.md and environment the CLI sends itself.
    if p["role"] != "user" || text.starts_with("# AGENTS.md") {
        return None;
    }
    typed(&text).and_then(|user| said_by(user, None))
}

/// Folds a conversation's items into what the user said; None for one a program ran.
pub fn fold(items: impl IntoIterator<Item = Option<Item>>) -> Option<Folded> {
    let (mut place, mut reply) = (String::new(), String::new());
    let mut said = vec![];
    for it in items.into_iter().flatten() {
        if it.skip {
            return None;
        }
        if place.is_empty() {
            place = it.cwd.unwrap_or_default();
        }
        if let Some(r) = it.reply.filter(|r| !r.is_empty()) {
            reply = r;
        }
        if let Some(user) = it.user.filter(|u| !u.is_empty()) {
            let reply = std::mem::take(&mut reply);
            said.push(Said {
                text: user,
                reply: (!reply.is_empty()).then_some(reply),
            });
        }
    }
    Some(Folded { place, said })
}

/// The user's messages in an fstack workspace's log, each after the reply it answered.
pub fn fstack_said(log: &[LogEntry]) -> Vec<Said> {
    let items = log.iter().map(|e| {
        if e.handoff == Some(true) {
            None
        } else if e.kind == LogKind::Reply {
            reply_by(e.text.clone(), None)
        } else if e.kind == LogKind::Message && e.from == "user" {
            said_by(e.text.clone(), None)
        } else {
            None
        }
    });
    fold(items).map(|f| f.said).unwrap_or_default()
}

/// A transcript one line at a time; None when a program ran it or the file cannot be read.
fn read_chat(file: &Path, item: fn(&str) -> Option<Item>) -> Option<Folded> {
    let mut input = BufReader::new(File::open(file).ok()?);
    let (mut items, mut buf) = (vec![], vec![]);
    loop {
        buf.clear();
        if input.read_until(b'\n', &mut buf).ok()? == 0 {
            return fold(items);
        }
        let line = String::from_utf8_lossy(&buf);
        let it = item(line.trim_end_matches(['\n', '\r']));
        if it.as_ref().is_some_and(|i| i.skip) {
            return None;
        }
        items.push(it);
    }
}

fn one(s: &str, max: usize, end: bool) -> String {
    let cut = match (len16(s) > max, end) {
        (false, _) => s.to_string(),
        (true, true) => format!("…{}", tail(s, max)),
        (true, false) => format!("{}…", head(s, max)),
    };
    SECRET.replace_all(&cut, "[secret]").into_owned()
}

/// The day of a time in milliseconds, as `YYYY-MM-DD` (the first ten characters of `toISOString`).
// shortcut: years 0000 to 9999 only, which every file's modification time is in.
fn day(ms: f64) -> String {
    let z = (ms / 86_400_000.0).floor() as i64 + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    format!("{:04}-{m:02}-{d:02}", yoe + era * 400 + i64::from(m <= 2))
}

/// A conversation as the agent reads it: its newest messages, up to CHAT_MAX characters.
pub fn render(chat: &Chat) -> String {
    let mut blocks: Vec<String> = vec![];
    let mut size = 0;
    for s in chat.said.iter().rev() {
        let reply = s.reply.as_ref().map(|r| format!("agent: {}", one(r, REPLY_MAX, true)));
        let block = [reply, Some(format!("user: {}", one(&s.text, MESSAGE_MAX, false)))]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("\n");
        if !blocks.is_empty() && size + len16(&block) > CHAT_MAX {
            break;
        }
        size += len16(&block);
        blocks.insert(0, block);
    }
    let place = if chat.place.is_empty() { "?" } else { &chat.place };
    format!(
        "## {} · {place} · {}\n\n{}\n",
        chat.source,
        day(chat.at),
        blocks.join("\n\n")
    )
}

/// An fstack workspace as the history reads it: its name and folder, and its log.
pub struct HistoryWorkspace<'a> {
    pub name: &'a str,
    pub cwd: &'a str,
    pub log: &'a [LogEntry],
}

enum Origin<'a> {
    Fstack(&'a HistoryWorkspace<'a>),
    Claude(PathBuf),
    Codex(PathBuf),
}

/// The files of a folder that end in `.jsonl`, with their times, `depth` folders down (`None`: at any depth). Names that
/// start with a dot and links are left out.
fn jsonl(dir: &Path, depth: Option<u32>) -> Vec<(PathBuf, f64)> {
    let mut entries: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    let mut out = vec![];
    for e in entries {
        let (name, Ok(kind)) = (e.file_name(), e.file_type()) else {
            continue;
        };
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        let deeper = depth.is_none_or(|d| d > 0);
        if kind.is_dir() && deeper {
            out.extend(jsonl(&e.path(), depth.map(|d| d - 1)));
        } else if kind.is_file() && depth.is_none_or(|d| d == 0) && name.to_string_lossy().ends_with(".jsonl") {
            let modified = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
            out.extend(modified.map(|t| (e.path(), t.as_secs_f64() * 1000.0)));
        }
    }
    out
}

/// Everything the user typed to coding agents on this machine, newest conversation first, up to HISTORY_MAX characters:
/// fstack's workspaces, Claude Code and Codex. agy keeps its history in a binary format and is left out. It reads files
/// until it has enough, so run it off the UI's thread.
pub fn gather_history(home: &Path, workspaces: &[HistoryWorkspace]) -> String {
    let mut sources: Vec<(f64, Origin)> = workspaces
        .iter()
        .map(|w| (w.log.last().map_or(0.0, |e| e.at as f64), Origin::Fstack(w)))
        .chain(
            jsonl(&home.join(".claude/projects"), Some(1))
                .into_iter()
                .map(|(f, at)| (at, Origin::Claude(f))),
        )
        .chain(
            jsonl(&home.join(".codex/sessions"), None)
                .into_iter()
                .map(|(f, at)| (at, Origin::Codex(f))),
        )
        .collect();
    // A stable sort, so files with the same time stay in the order above.
    sources.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut chats: Vec<String> = vec![];
    let mut size = 0;
    for (at, origin) in sources {
        let (source, folded) = match origin {
            Origin::Fstack(w) => (
                "fstack",
                Some(Folded {
                    place: format!("{} ({})", w.name, w.cwd),
                    said: fstack_said(w.log),
                }),
            ),
            Origin::Claude(file) => ("claude", read_chat(&file, claude_item)),
            Origin::Codex(file) => ("codex", read_chat(&file, codex_item)),
        };
        let Some(Folded { place, said }) = folded.filter(|c| !c.said.is_empty()) else {
            continue;
        };
        let text = render(&Chat {
            source: source.into(),
            place,
            at,
            said,
        });
        if size + len16(&text) > HISTORY_MAX {
            break;
        }
        size += len16(&text);
        chats.push(text);
    }
    let lead = [
        "# What the user typed to coding agents",
        "",
        "Newest conversation first. In each, \"agent:\" is the end of the reply the user answered and \"user:\" is what they typed.",
        "",
    ];
    lead.iter()
        .map(|s| s.to_string())
        .chain(chats)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether the folder holding `rel` (relative to `cwd`) really is inside `cwd`: a symbolic link or junction on the way
/// could lead anywhere. The last part is not followed, so a link itself counts as inside.
pub(crate) fn inside(cwd: &Path, rel: &str) -> bool {
    let target = resolve(&cwd.join(rel));
    match (fs::canonicalize(cwd), target.parent().map(fs::canonicalize)) {
        (Ok(root), Some(Ok(dir))) => dir.starts_with(root),
        _ => false,
    }
}

/// The real path of `rel` (relative to `cwd`) when it, followed through every link and junction, stays inside the
/// folder, and is not in .git. Anything else, or a path that does not exist, is None.
// shortcut: this is `within` of server/folder/files.ts, which the folder crate (Phase 4) also has; use that one once both are in.
pub(crate) fn within(cwd: &Path, rel: &str) -> Option<PathBuf> {
    if rel.split(['\\', '/']).any(|part| part == ".git") {
        return None;
    }
    let root = fs::canonicalize(cwd).ok()?;
    let full = fs::canonicalize(resolve(&root.join(rel))).ok()?;
    full.starts_with(&root).then_some(full)
}

/// Makes `dir` (under .fstack, relative to `cwd`) with a .gitignore of *, then writes `files` into it. False when it
/// leads outside.
// shortcut: this is `writeIgnored` of server/folder/changes.ts, which the folder crate (Phase 4) also has; use that one once both are in.
pub(crate) fn write_ignored(cwd: &Path, dir: &str, files: &[(&str, &str)]) -> io::Result<bool> {
    for d in [".fstack", dir] {
        if !inside(cwd, d) {
            return Ok(false);
        }
        fs::create_dir_all(cwd.join(d))?;
    }
    for (name, text) in std::iter::once((".gitignore", "*\n")).chain(files.iter().copied()) {
        let rel = format!("{dir}/{name}");
        if !inside(cwd, &rel) {
            return Ok(false);
        }
        // A link left in its place is removed, not followed: create_new writes only a new file.
        match fs::remove_file(cwd.join(&rel)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(cwd.join(&rel))?
            .write_all(text.as_bytes())?;
    }
    Ok(true)
}

/// Writes the history into the workspace folder, in a folder git ignores. False when that folder leads outside.
pub fn write_history(cwd: &Path, history: &str) -> io::Result<bool> {
    write_ignored(cwd, LEARNED_DIR, &[("history.md", history)])
}

/// The task /learn-my-flow gives a session. `focus`: what the user typed after the command.
pub fn learn_prompt(focus: &str) -> String {
    let mut lines = vec![
        format!("Learn how the user works. {HISTORY_FILE} holds what they typed to coding agents across their projects, newest first, each after the end of the reply it answered. Read all of it, then write skills that let an agent work the way they do and decide as they would when they are not there."),
        String::new(),
        "- my-flow: their general workflow, for every task. Cover how they start and scope work, what they decide themselves and what they hand over, the checks they want before work counts as done, how they review, commit and ship, how they want replies (language, length, format), and the corrections they repeat. Add a \"Deciding for them\" section: the choices they make again and again, so an agent can make them without asking.".into(),
        "- One more skill for each kind of work with habits of its own (a stack, a kind of project, a task such as reviews or releases), only where the history shows enough of it. Its description says when it applies.".into(),
        format!("- Write each one as {LEARNED_DIR}/<name>/SKILL.md: frontmatter with name (lowercase letters, digits and -) and description (what it does and when to use it, so a CLI loads it at the right moment), then steps and rules an agent follows. State rules as what to do, with the reason when the history shows one. Write in English and quote the user's own words where they say it best."),
        "- Keep only patterns that show up more than once. Leave out one-off requests, facts about a single project, names, paths, secrets and personal details.".into(),
        format!("- Write only inside {LEARNED_DIR}/, and replace skills you wrote there before."),
        String::new(),
        "When done, list the skills with one line each. The user reviews them in the workspace settings, under Skills, and installs each for this workspace or for every project.".into(),
    ];
    if !focus.is_empty() {
        lines.extend([String::new(), format!("The user adds: {focus}")]);
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::fixture;
    use serde_json::json;

    fn claude(extra: Value) -> String {
        let mut d = json!({ "cwd": "/p", "entrypoint": "cli" });
        d.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        d.to_string()
    }

    fn said(text: &str, reply: Option<&str>) -> Said {
        Said {
            text: text.into(),
            reply: reply.map(String::from),
        }
    }

    #[test]
    fn claude_item_keeps_typed_text_commands_and_answers_to_questions_after_the_reply_they_answer() {
        let lines = [
            claude(
                json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": "Which one?" }, { "type": "tool_use" }] } }),
            ),
            claude(json!({ "type": "user", "message": { "content": "the first" } })),
            claude(
                json!({ "type": "user", "message": { "content": "<command-name>/ponytail</command-name><command-args>full</command-args>" } }),
            ),
            claude(json!({ "type": "user", "message": { "content": "<task-notification>done</task-notification>" } })),
            claude(json!({ "type": "user", "isMeta": true, "message": { "content": "skill text" } })),
            claude(
                json!({ "type": "user", "isCompactSummary": true, "message": { "content": "This session is being continued" } }),
            ),
            claude(
                json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "content": "file text" }] } }),
            ),
            claude(
                json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "content": [{ "type": "text", "text": "Your questions have been answered: \"Q\"=\"A\"" }] }] } }),
            ),
        ];
        let folded = fold(lines.iter().map(|l| claude_item(l))).unwrap();
        assert_eq!(folded.place, "/p");
        assert_eq!(
            folded.said,
            [
                said("the first", Some("Which one?")),
                said("/ponytail full", None),
                said("Your questions have been answered: \"Q\"=\"A\"", None)
            ]
        );
    }

    #[test]
    fn claude_item_skips_a_conversation_a_program_ran_with_claude_p() {
        let line = claude(
            json!({ "type": "user", "entrypoint": "sdk-cli", "message": { "content": "You are the orchestrator" } }),
        );
        assert_eq!(fold([claude_item(&line)]), None);
    }

    fn codex(kind: &str, payload: Value) -> String {
        json!({ "type": kind, "payload": payload }).to_string()
    }

    fn meta(extra: Value) -> String {
        let mut p = json!({ "cwd": "/c", "originator": "Codex Desktop", "thread_source": "user" });
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        codex("session_meta", p)
    }

    fn msg(role: &str, text: &str) -> String {
        let kind = if role == "user" { "input_text" } else { "output_text" };
        codex(
            "response_item",
            json!({ "type": "message", "role": role, "content": [{ "type": kind, "text": text }] }),
        )
    }

    #[test]
    fn codex_item_keeps_what_the_user_typed_not_the_instructions_the_cli_sends_itself() {
        let lines = [
            meta(json!({})),
            msg("user", "# AGENTS.md instructions"),
            msg("user", "fix it"),
            msg("assistant", "Done."),
        ];
        assert_eq!(
            fold(lines.iter().map(|l| codex_item(l))),
            Some(Folded {
                place: "/c".into(),
                said: vec![said("fix it", None)]
            })
        );
    }

    #[test]
    fn codex_item_skips_codex_exec_and_subagent_threads() {
        let run = |extra| fold([meta(extra), msg("user", "x")].iter().map(|l| codex_item(l)));
        assert_eq!(run(json!({ "originator": "codex_exec" })), None);
        assert_eq!(run(json!({ "thread_source": "subagent" })), None);
    }

    fn log_entry(kind: &str, from: &str, text: &str, handoff: bool) -> LogEntry {
        let mut e = json!({ "id": 0, "at": 0, "kind": kind, "from": from, "text": text });
        if handoff {
            e["handoff"] = json!(true);
        }
        serde_json::from_value(e).unwrap()
    }

    #[test]
    fn fstack_said_keeps_the_users_messages_after_the_replies_they_answer() {
        let log = [
            log_entry("message", "user", "build it", false),
            log_entry("message", "app", "learn", false),
            log_entry("reply", "orchestrator", "Which colour?", false),
            log_entry("reply", "orchestrator", "handoff", true),
            log_entry("message", "user", "black", false),
        ];
        assert_eq!(
            fstack_said(&log),
            [said("build it", None), said("black", Some("Which colour?"))]
        );
    }

    #[test]
    fn render_keeps_the_newest_messages_and_masks_keys() {
        let mut list: Vec<Said> = (0..20)
            .map(|i| said(&format!("{i} {}", "x".repeat(1500)), None))
            .collect();
        list.push(said("key sk-abcdefghijklmnopqrstuvwxyz123", None));
        let text = render(&Chat {
            source: "claude".into(),
            place: "/p".into(),
            at: 0.0,
            said: list,
        });
        assert!(text.starts_with("## claude · /p · 1970-01-01"));
        assert!(text.contains("key [secret]"));
        assert!(!text.contains("user: 0 "));
    }

    #[test]
    fn write_history_writes_the_history_and_keeps_its_folder_out_of_git() {
        let dir = tempfile::tempdir().unwrap();
        let read = |p: &str| fs::read_to_string(dir.path().join(p)).unwrap();
        assert!(write_history(dir.path(), "# history").unwrap());
        assert_eq!(read(HISTORY_FILE), "# history");
        assert_eq!(read(".fstack/learned/.gitignore"), "*\n");
        assert!(write_history(dir.path(), "# again").unwrap());
        assert_eq!(read(HISTORY_FILE), "# again");
    }

    #[test]
    fn a_folder_that_leads_outside_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path().join("work");
        fs::create_dir(&cwd).unwrap();
        assert!(!write_ignored(&cwd, "../out", &[("a.md", "x")]).unwrap());
        assert!(!dir.path().join("out").exists());
        assert!(within(&cwd, "..").is_none());
        fs::create_dir_all(cwd.join(".git")).unwrap();
        assert!(within(&cwd, ".git").is_none());
        assert!(within(&cwd, "missing").is_none());
        assert!(within(&cwd, ".").is_some());
    }

    #[test]
    fn days_are_counted_from_the_epoch() {
        assert_eq!(day(0.0), "1970-01-01");
        assert_eq!(day(86_399_999.0), "1970-01-01");
        assert_eq!(day(86_400_000.0), "1970-01-02");
        assert_eq!(day(951_782_400_000.0), "2000-02-29");
        assert_eq!(day(4_102_444_800_000.0), "2100-01-01");
        assert_eq!(day(-1.0), "1969-12-31");
    }

    fn golden() -> Value {
        serde_json::from_slice(&fs::read(fixture("learn.json")).unwrap()).unwrap()
    }

    fn as_value(item: Option<Item>) -> Value {
        item.map_or(Value::Null, |i| serde_json::to_value(i).unwrap())
    }

    #[test]
    fn items_and_conversations_match_the_typescript() {
        let g = golden();
        for (key, item) in [
            ("claudeItems", claude_item as fn(&str) -> Option<Item>),
            ("codexItems", codex_item),
        ] {
            for case in g[key].as_array().unwrap() {
                let line = case["line"].as_str().unwrap();
                assert_eq!(as_value(item(line)), case["item"], "{line}");
            }
        }
        for case in g["folds"].as_array().unwrap() {
            let item = if case["agent"] == "claude" {
                claude_item
            } else {
                codex_item
            };
            let lines = case["lines"]
                .as_array()
                .unwrap()
                .iter()
                .map(|l| item(l.as_str().unwrap()));
            assert_eq!(
                serde_json::to_value(fold(lines)).unwrap(),
                case["said"],
                "{}",
                case["name"]
            );
        }
        let log: Vec<LogEntry> = g["fstack"]["log"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| {
                log_entry(
                    e["kind"].as_str().unwrap(),
                    e["from"].as_str().unwrap(),
                    e["text"].as_str().unwrap(),
                    e["handoff"] == true,
                )
            })
            .collect();
        assert_eq!(serde_json::to_value(fstack_said(&log)).unwrap(), g["fstack"]["said"]);
    }

    #[test]
    fn rendering_and_the_prompt_match_the_typescript() {
        let g = golden();
        for case in g["renders"].as_array().unwrap() {
            let c = &case["chat"];
            let said: Vec<Said> = c["said"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| said(s["text"].as_str().unwrap(), s["reply"].as_str()))
                .collect();
            let chat = Chat {
                source: c["source"].as_str().unwrap().into(),
                place: c["where"].as_str().unwrap().into(),
                at: c["at"].as_f64().unwrap(),
                said,
            };
            assert_eq!(render(&chat), case["text"].as_str().unwrap(), "{}", c["at"]);
        }
        for case in g["prompts"].as_array().unwrap() {
            assert_eq!(
                learn_prompt(case["focus"].as_str().unwrap()),
                case["text"].as_str().unwrap()
            );
        }
    }

    fn set_time(file: &Path, secs: u64) {
        let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
        File::options()
            .write(true)
            .open(file)
            .unwrap()
            .set_modified(at)
            .unwrap();
    }

    fn write(file: &Path, lines: &[String], secs: u64) {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, lines.join("\n")).unwrap();
        set_time(file, secs);
    }

    #[test]
    fn the_history_lists_the_newest_conversation_first_and_leaves_out_what_a_program_ran() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let day = 86_400;
        let user = |t: &str| claude(json!({ "type": "user", "message": { "content": t } }));
        write(&h.join(".claude/projects/a/old.jsonl"), &[user("old claude")], 10 * day);
        write(&h.join(".claude/projects/a/new.jsonl"), &[user("new claude")], 30 * day);
        write(
            &h.join(".claude/projects/a/sdk.jsonl"),
            &[claude(
                json!({ "type": "user", "entrypoint": "sdk-cli", "message": { "content": "orchestrator" } }),
            )],
            31 * day,
        );
        write(
            &h.join(".claude/projects/a/empty.jsonl"),
            &["not json".to_string()],
            32 * day,
        );
        write(&h.join(".claude/projects/.hidden/h.jsonl"), &[user("hidden")], 33 * day);
        write(&h.join(".claude/projects/top.jsonl"), &[user("too shallow")], 34 * day);
        write(
            &h.join(".codex/sessions/2026/12/c.jsonl"),
            &[meta(json!({})), msg("user", "codex says")],
            20 * day,
        );
        let log = [log_entry("message", "user", "in fstack", false)];
        let workspace = HistoryWorkspace {
            name: "store",
            cwd: "/store",
            log: &log,
        };
        let out = gather_history(h, &[workspace]);
        let at = |needle: &str| out.find(needle).unwrap_or_else(|| panic!("{needle} in {out}"));
        assert!(out.starts_with("# What the user typed to coding agents\n\nNewest conversation first."));
        // The workspace's log has time 0, so it comes last.
        assert!(
            at("new claude") < at("codex says")
                && at("codex says") < at("old claude")
                && at("old claude") < at("in fstack")
        );
        for left_out in ["orchestrator", "hidden", "too shallow"] {
            assert!(!out.contains(left_out), "{left_out}");
        }
        assert!(out.contains("## fstack · store (/store) · 1970-01-01"));
        assert!(out.contains("## claude · /p · 1970-01-31"));
    }

    #[test]
    fn the_history_stops_when_it_is_long_enough() {
        let home = tempfile::tempdir().unwrap();
        let user = |t: &str| claude(json!({ "type": "user", "message": { "content": t } }));
        for i in 0..20u64 {
            let lines: Vec<String> = (0..6).map(|n| user(&format!("{i}-{n} {}", "x".repeat(1900)))).collect();
            write(
                &home.path().join(format!(".claude/projects/p/{i}.jsonl")),
                &lines,
                1000 + i,
            );
        }
        let out = gather_history(home.path(), &[]);
        assert!(len16(&out) < HISTORY_MAX + 500);
        assert!(out.contains("19-5 ") && !out.contains("\nuser: 0-0 "));
    }
}

//! Reading an agent's reply: the `<dispatch>`, `<shared>`, `<plan>`, `<report>` and `<member>` blocks in it, with the
//! format checks that make the caller refuse a reply. This is `parseDispatches` of `server/agents/protocol.ts`.

use super::js::{head, is_space, trim};
use fstack_core::{AgentKind, MemberVerb, Permission, PlanBlock, PlanItem, Report, ReportStatus, SharedVisibility};
use markdown::{ParseOptions, mdast::Node};
use regex::{Captures, Regex};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, ops::Range, sync::LazyLock};

/// `agent` is any text the orchestrator wrote: a wrong one is an error, but the block is still read, so the caller can
/// hold it back. `shared` is `On` or `Off`, never `Auto`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dispatch {
    pub to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<SharedVisibility>,
    /// `Full` or nothing: what the orchestrator allows for that one turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission: Option<Permission>,
    pub body: String,
}

/// The orchestrator's `<member>` tag as written. `agent` is text for the same reason as a dispatch's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberTag {
    pub to: String,
    pub action: MemberVerb,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Parsed {
    /// What remains for the reader once every complete block is taken out.
    pub rest: String,
    pub dispatches: Vec<Dispatch>,
    /// The orchestrator's `<member>` tags, in order.
    pub members: Vec<MemberTag>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<String>,
    /// The orchestrator's plan: tasks not started yet, and the goal when it gives one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<PlanBlock>,
    /// A worker's report. A report with an unknown status stays in `rest`, so nothing in it is lost.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<Report>,
    /// Format mistakes. When there are any, the caller acts on none of the blocks.
    pub errors: Vec<String>,
}

pub const RESERVED_NAMES: [&str; 3] = ["orchestrator", "user", "app"];
pub const MEMBER_ACTIONS: [&str; 3] = ["stop", "reset", "remove"];
const ATTRS: [&str; 6] = ["to", "agent", "model", "effort", "shared", "permission"];

pub fn agent_name(agent: AgentKind) -> &'static str {
    match agent {
        AgentKind::Claude => "claude",
        AgentKind::Codex => "codex",
        AgentKind::Agy => "agy",
        AgentKind::Api => "api",
    }
}

/// Every CLI's name, in the order of `AGENTS`.
pub fn agent_names(separator: &str) -> String {
    AgentKind::ALL.map(agent_name).join(separator)
}

fn is_agent(name: &str) -> bool {
    AgentKind::ALL.map(agent_name).contains(&name)
}

/// `NAME_RE`: a nickname is lowercase letters, digits, - or _, at most 32, and starts with a letter or digit.
pub fn valid_name(name: &str) -> bool {
    let ok = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    name.len() <= 32 && name.starts_with(ok) && name.chars().all(|c| ok(c) || c == '_' || c == '-')
}

// JavaScript's `\s`, which the patterns below are written with.
const SPACE: &str = r"\t\n\v\f\r \x{a0}\x{1680}\x{2000}-\x{200a}\x{2028}\x{2029}\x{202f}\x{205f}\x{3000}\x{feff}";
// The tag names are matched in ASCII only, as JavaScript's `i` flag does without `u`. A name that goes on
// (`<dispatch-x>`, `<plan_b>`) is another tag: JavaScript says `(?![\w-])`, which the regex crate lacks, so a pattern
// takes the character after the name, or the end, which is all a test needs.
const END: &str = r"(?:[^A-Za-z0-9_-]|$)";

fn re(pattern: &str) -> Regex {
    Regex::new(&pattern.replace(r"\s", &format!("[{SPACE}]"))).expect("a fixed pattern")
}

struct Patterns {
    block: Regex,
    shared: Regex,
    plan: Regex,
    member: Regex,
    report: Regex,
    attr: Regex,
    /// A protocol tag, opening or closing, inside a block.
    inner: Regex,
    /// A tag that is protocol where it stands: a code fence around it means it was shown, not sent.
    tag: Regex,
    dispatch_in_body: Regex,
    member_close: Regex,
    dispatch_open: Regex,
    dispatch_close: Regex,
    report_any: Regex,
    shared_any: Regex,
    plan_any: Regex,
    mark: Regex,
    blank_lines: Regex,
    task_prefix: Regex,
    task_owner: Regex,
}

static RE: LazyLock<Patterns> = LazyLock::new(|| {
    let (d, s, p, m, r) = (
        "(?i-u:dispatch)",
        "(?i-u:shared)",
        "(?i-u:plan)",
        "(?i-u:member)",
        "(?i-u:report)",
    );
    // A tag with attributes: the name, then `>` or a character that is not part of a longer name, then up to `>`.
    let open = |name: &str| format!(r"<{name}(?:>|(?P<attrs>[^>A-Za-z0-9_-][^>]*)>)");
    Patterns {
        block: re(&format!(r"{}(?P<body>(?s:.)*?)</{d}>", open(d))),
        shared: re(&format!(r"<{s}>(?P<body>(?s:.)*?)</{s}>")),
        plan: re(&format!(r"{}(?P<body>(?s:.)*?)</{p}>", open(p))),
        member: re(&open(m)),
        report: re(&format!(
            r#"<{r}\s+(?i-u:status)\s*=\s*(?:"(?P<dq>[^"]*)"|'(?P<sq>[^']*)')\s*>(?P<body>(?s:.)*?)</{r}>"#
        )),
        attr: re(r#"^\s*(?P<key>[A-Za-z_-]+)\s*=\s*(?:"(?P<dq>[^"]*)"|'(?P<sq>[^']*)')"#),
        inner: re(&format!(r"<\s*/?\s*(?:{d}|{s}|{p}|{r}|{m}){END}")),
        tag: re(&format!(
            r"</?{d}{END}|</?{s}>|</?{p}{END}|<{m}[^>A-Za-z0-9_-][^>]*(?-u:\b)(?i-u:action)\s*="
        )),
        dispatch_in_body: re(&format!("<{d}{END}")),
        member_close: re(&format!(r"<\s*/\s*{m}{END}")),
        dispatch_open: re(&format!(r"<\s*{d}{END}")),
        dispatch_close: re(&format!(r"<\s*/\s*{d}{END}")),
        report_any: re(&format!(r"<\s*/?\s*{r}{END}")),
        shared_any: re(&format!(r"<\s*/?\s*{s}{END}")),
        plan_any: re(&format!(r"<\s*/?\s*{p}{END}")),
        mark: re(r"\x00([0-9]+)\x00"),
        blank_lines: re(r"\n{3,}"),
        task_prefix: re(r"^\s*(?:[-*•]|[0-9]+[.)])?\s*(?:\[[ xX]?\]\s*)?"),
        task_owner: re(r"^@(?P<owner>[A-Za-z0-9][A-Za-z0-9_-]{0,31})\s+(?P<title>[^\n\r\x{2028}\x{2029}]+)$"),
    }
});

/// One task line: "@owner title", where the owner is optional. List markers and checkboxes are dropped.
pub fn parse_task_line(line: &str) -> Option<PlanItem> {
    let unmarked = RE.task_prefix.replace(line, "");
    let s = trim(&unmarked);
    let (owner, title) = match RE.task_owner.captures(s) {
        Some(m) => (m["owner"].to_lowercase(), trim(&m["title"]).to_string()),
        None => (String::new(), s.to_string()),
    };
    (!title.is_empty()).then(|| PlanItem {
        owner,
        title: head(&title, 300),
    })
}

/// A span of the reply that Markdown shows as code, with whether it is a fenced or indented block.
struct Code {
    range: Range<usize>,
    block: bool,
}

// Code is content, not protocol: an agent may show a block without sending it. What counts as code is what the
// feed's Markdown renderer shows as code, so both read a reply the same way. Without raw HTML, so a multi-line block
// is not an HTML block that swallows the code after it.
// shortcut: markdown-rs 1.0.0 is micromark's port, but 7 of 30,000 random token soups read differently: a list item
// that starts with indented code right under a paragraph line, and a pipe-less line under a table. Upgrade when a real
// reply shows one (fix it in markdown-rs, or read the tree with another parser).
fn code_ranges(text: &str) -> Vec<Code> {
    fn walk(node: &Node, out: &mut Vec<Code>) {
        match (node, node.position()) {
            (Node::Code(_) | Node::InlineCode(_), Some(p)) => out.push(Code {
                range: p.start.offset..p.end.offset,
                block: matches!(node, Node::Code(_)),
            }),
            _ => node.children().into_iter().flatten().for_each(|n| walk(n, out)),
        }
    }
    let mut options = ParseOptions::gfm();
    options.constructs.html_flow = false;
    options.constructs.html_text = false;
    let mut out = Vec::new();
    // Plain Markdown has no syntax error: only MDX has.
    if let Ok(tree) = markdown::to_mdast(text, &options) {
        walk(&tree, &mut out);
    }
    out.sort_by_key(|c| c.range.start);
    out
}

fn visibility(v: &str) -> Option<SharedVisibility> {
    match trim(v).to_lowercase().as_str() {
        "yes" | "on" | "true" => Some(SharedVisibility::On),
        "no" | "off" | "false" => Some(SharedVisibility::Off),
        _ => None,
    }
}

fn read_attrs(raw: &str, allowed: &[&str]) -> Result<HashMap<String, String>, String> {
    let mut attrs = HashMap::new();
    let mut pos = 0;
    while !trim(&raw[pos..]).is_empty() {
        let Some(m) = RE.attr.captures(&raw[pos..]) else {
            let at = head(trim(&raw[pos..]), 40);
            return Err(format!(
                "cannot read the attributes at \"{at}\": write each one as name=\"value\""
            ));
        };
        let key = m["key"].to_lowercase();
        if !allowed.contains(&key.as_str()) {
            return Err(format!(
                "unknown attribute \"{}\" (allowed: {})",
                &m["key"],
                allowed.join(", ")
            ));
        }
        if attrs.contains_key(&key) {
            return Err(format!("attribute \"{key}\" appears twice"));
        }
        let value = m.name("dq").or(m.name("sq")).map_or("", |v| v.as_str());
        attrs.insert(key, trim(value).to_string());
        pos += m[0].len();
    }
    Ok(attrs)
}

/// The code spans were swapped for `\0N\0` marks while the blocks were read: put them back.
fn restore(s: &str, hidden: &[(String, bool)]) -> String {
    RE.mark
        .replace_all(s, |m: &Captures| {
            m[1].parse()
                .ok()
                .and_then(|i: usize| hidden.get(i))
                .map_or("", |h| &h.0)
        })
        .into_owned()
}

/// The label an error about a tag carries: who it is to, when that could be read.
fn labelled(
    attrs: &Result<HashMap<String, String>, String>,
    with_to: impl Fn(&str) -> String,
    without: &str,
) -> String {
    match attrs.as_ref().ok().and_then(|a| a.get("to")).filter(|t| !t.is_empty()) {
        Some(to) => with_to(to),
        None => without.to_string(),
    }
}

/// One `<dispatch>` block, the `n`th: a mistake is an error, but the block is still read, for the caller to hold back.
fn read_dispatch(
    m: &Captures,
    n: usize,
    unhide: &dyn Fn(&str) -> String,
    errors: &mut Vec<String>,
    dispatches: &mut Vec<Dispatch>,
) {
    let raw_body = &m["body"];
    let attrs = read_attrs(&unhide(m.name("attrs").map_or("", |a| a.as_str())), &ATTRS);
    let label = labelled(&attrs, |to| format!("Block {n} (to=\"{to}\")"), &format!("Block {n}"));
    let mut fail = |why: &str| errors.push(format!("{label}: {why}"));
    let body = trim(&unhide(raw_body)).to_string();
    let attrs = match attrs {
        Ok(attrs) => attrs,
        Err(why) => return fail(&why),
    };
    let to = attrs.get("to").map(|t| t.to_lowercase());
    match to.as_deref() {
        None | Some("") => fail("missing to=\"NICKNAME\""),
        Some("user") => fail("text for the user goes outside dispatch blocks"),
        Some(to) if !valid_name(to) || to == "app" => fail(&format!(
            "\"{}\" is not a valid nickname: use lowercase letters, digits, - or _ (at most 32)",
            attrs["to"]
        )),
        Some(_) => {}
    }
    let agent = attrs.get("agent").map(|a| a.to_lowercase());
    if agent.as_ref().is_some_and(|a| !is_agent(a)) {
        fail(&format!("agent must be {}", agent_names(", ")));
    }
    if attrs.get("shared").is_some_and(|v| visibility(v).is_none()) {
        fail("shared must be \"yes\" or \"no\"");
    }
    let full = attrs.get("permission").map(|v| v.eq_ignore_ascii_case("full"));
    if full == Some(false) {
        fail("permission must be \"full\", or left out");
    }
    if RE.dispatch_in_body.is_match(raw_body) {
        fail("a dispatch block cannot contain another one");
    }
    if body.is_empty() {
        fail("the message is empty");
    }
    for k in ["agent", "model", "effort"] {
        if attrs.get(k).is_some_and(|v| v.is_empty()) {
            fail(&format!("{k} is empty: leave it out to use the default"));
        }
    }
    if let Some(to) = to.filter(|t| !t.is_empty()) {
        if dispatches.iter().any(|d| d.to == to) {
            fail(&format!(
                "a second block for \"{to}\": put everything for one session in one block"
            ));
        }
        dispatches.push(Dispatch {
            to,
            agent: agent.filter(|a| !a.is_empty()),
            model: attrs.get("model").filter(|v| !v.is_empty()).cloned(),
            effort: attrs.get("effort").map(|v| v.to_lowercase()).filter(|v| !v.is_empty()),
            shared: attrs.get("shared").and_then(|v| visibility(v)),
            permission: (full == Some(true)).then_some(Permission::Full),
            body,
        });
    }
}

/// One `<member>` tag. As with a dispatch, a mistake is an error, and the tag is still read when it can be.
fn read_member(m: &Captures, unhide: &dyn Fn(&str) -> String, errors: &mut Vec<String>, members: &mut Vec<MemberTag>) {
    // One tag, self-closing: the `/` before `>` is no attribute.
    let raw = trim_end_slash(m.name("attrs").map_or("", |a| a.as_str()));
    let attrs = read_attrs(&unhide(raw), &["to", "action", "agent"]);
    let label = labelled(&attrs, |to| format!("<member to=\"{to}\">"), "<member>");
    let mut fail = |why: &str| errors.push(format!("{label}: {why}"));
    let attrs = match attrs {
        Ok(attrs) => attrs,
        Err(why) => return fail(&why),
    };
    let to = attrs.get("to").map(|t| t.to_lowercase());
    let agent = attrs.get("agent").map(|a| a.to_lowercase());
    match to.as_deref() {
        None | Some("") => fail("missing to=\"NICKNAME\""),
        Some(to) if !valid_name(to) || RESERVED_NAMES.contains(&to) => {
            fail(&format!("\"{}\" is not a worker's nickname", attrs["to"]));
        }
        Some(_) => {}
    }
    let action = match attrs.get("action").map(|a| a.to_lowercase()).as_deref() {
        Some("stop") => Some(MemberVerb::Stop),
        Some("reset") => Some(MemberVerb::Reset),
        Some("remove") => Some(MemberVerb::Remove),
        _ => {
            fail(&format!("action must be {}", MEMBER_ACTIONS.join(", ")));
            None
        }
    };
    if agent.is_some() && action != Some(MemberVerb::Reset) {
        fail("agent goes only with action=\"reset\"");
    } else if agent.as_ref().is_some_and(|a| !is_agent(a)) {
        fail(&format!("agent must be {}", agent_names(", ")));
    }
    if let Some(to) = to.filter(|t| !t.is_empty()) {
        if members.iter().any(|x| x.to == to) {
            fail(&format!(
                "a second <member> tag for \"{to}\": one action per worker per reply"
            ));
        } else if let Some(action) = action {
            members.push(MemberTag {
                to,
                action,
                agent: agent.filter(|a| !a.is_empty()),
            });
        }
    }
}

/// Pulls `<dispatch>` and `<shared>` blocks out of an agent's reply and checks their format strictly.
pub fn parse_dispatches(text: &str) -> Parsed {
    // NUL marks hidden code below: one in the reply itself would be read as a mark.
    let text = text.replace('\0', "\u{fffd}");
    let mut errors: Vec<String> = Vec::new();
    // Each code span, and whether it is a block.
    let mut hidden: Vec<(String, bool)> = Vec::new();
    let mut masked = String::new();
    let mut at = 0;
    for code in code_ranges(&text) {
        let Some(span) = text.get(code.range.clone()).filter(|_| code.range.start >= at) else {
            continue;
        };
        masked.push_str(&text[at..code.range.start]);
        masked.push_str(&format!("\0{}\0", hidden.len()));
        hidden.push((span.to_string(), code.block));
        at = code.range.end;
    }
    masked.push_str(&text[at..]);
    let unhide = |s: &str| restore(s, &hidden);

    // A protocol tag inside another block would be cut out or swallowed by it: refuse the reply instead.
    // Any opening or closing protocol tag counts, stray closers like </report> included.
    let nested = [
        (&RE.block, "a <dispatch> block"),
        (&RE.shared, "the <shared> block"),
        (&RE.plan, "the <plan> block"),
        (&RE.report, "the <report> block"),
    ];
    for (re, what) in nested {
        for _ in re.captures_iter(&masked).filter(|m| RE.inner.is_match(&m["body"])) {
            errors.push(format!(
                "{what} contains another protocol tag: write blocks one after another, never inside each other"
            ));
        }
    }

    let mut report = None;
    let mut rest = RE
        .report
        .replace_all(&masked, |m: &Captures| {
            let status = trim(m.name("dq").or(m.name("sq")).map_or("", |s| s.as_str())).to_lowercase();
            let status = match status.as_str() {
                "done" => ReportStatus::Done,
                "partial" => ReportStatus::Partial,
                "blocked" => ReportStatus::Blocked,
                "failed" => ReportStatus::Failed,
                _ => return m[0].to_string(),
            };
            report = Some(Report {
                status,
                body: trim(&unhide(&m["body"])).to_string(),
            }); // the last one wins
            String::new()
        })
        .into_owned();
    let mut shared_bodies = Vec::new();
    rest = RE
        .shared
        .replace_all(&rest, |m: &Captures| {
            shared_bodies.push(trim(&unhide(&m["body"])).to_string());
            ""
        })
        .into_owned();
    if shared_bodies.len() > 1 {
        errors.push(format!(
            "{} <shared> blocks: write at most one per reply",
            shared_bodies.len()
        ));
    }

    let mut plans = Vec::new();
    rest = RE
        .plan
        .replace_all(&rest, |m: &Captures| {
            // Inline code in an attribute was masked with the rest: put it back.
            match read_attrs(&unhide(m.name("attrs").map_or("", |a| a.as_str())), &["goal"]) {
                Err(why) => errors.push(format!("<plan>: {why}")),
                Ok(attrs) => {
                    let items = unhide(&m["body"]).split('\n').filter_map(parse_task_line).collect();
                    plans.push(PlanBlock {
                        goal: attrs.get("goal").cloned(),
                        items,
                    });
                }
            }
            ""
        })
        .into_owned();
    if plans.len() > 1 {
        errors.push(format!("{} <plan> blocks: write at most one per reply", plans.len()));
    }

    let mut dispatches = Vec::new();
    let mut n = 0;
    rest = RE
        .block
        .replace_all(&rest, |m: &Captures| {
            n += 1;
            read_dispatch(m, n, &unhide, &mut errors, &mut dispatches);
            ""
        })
        .into_owned();

    let mut members = Vec::new();
    rest = RE
        .member
        .replace_all(&rest, |m: &Captures| {
            read_member(m, &unhide, &mut errors, &mut members);
            ""
        })
        .into_owned();
    if RE.member_close.is_match(&rest) {
        errors.push(r#"write <member to="NICKNAME" action="..."/> as one tag, with no </member>"#.into());
    }

    if RE.dispatch_open.is_match(&rest) {
        errors.push("a <dispatch> tag has no matching </dispatch> (or its > is missing)".into());
    } else if RE.dispatch_close.is_match(&rest) {
        errors.push("a </dispatch> has no opening <dispatch> tag, or is not written exactly </dispatch>".into());
    }
    if RE.report_any.is_match(&rest) {
        errors.push(
            "a <report> tag has no matching </report>, or its status is not one of done, partial, blocked, failed"
                .into(),
        );
    }
    // Spaces inside a tag (< /shared>, </ plan >) make it unmatched too.
    if RE.shared_any.is_match(&rest) {
        errors.push("a <shared> tag has no matching pair".into());
    }
    if RE.plan_any.is_match(&rest) {
        errors.push("a <plan> tag has no matching pair".into());
    }
    for m in RE.mark.captures_iter(&rest) {
        let Some((piece, block)) = m[1].parse::<usize>().ok().and_then(|i| hidden.get(i)) else {
            continue;
        };
        // Fenced, or inline code over several lines: a block there is shown, not sent, which is likely not what was meant.
        if (*block || piece.contains('\n')) && RE.tag.is_match(piece) {
            errors.push(
                "a dispatch, shared, plan or member block is inside a code fence or inline code, so it was not sent: write blocks as plain text".into(),
            );
            break;
        }
    }

    Parsed {
        rest: trim(&RE.blank_lines.replace_all(&unhide(&rest), "\n\n")).to_string(),
        dispatches,
        members,
        shared: shared_bodies.pop(),
        plan: plans.pop(),
        report,
        errors,
    }
}

/// `raw.replace(/\/\s*$/, "")`: the `/` that ends a self-closing tag, and the white space after it.
fn trim_end_slash(raw: &str) -> &str {
    let t = raw.trim_end_matches(is_space);
    t.strip_suffix('/').unwrap_or(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn errors(text: &str) -> Vec<String> {
        parse_dispatches(text).errors
    }

    /// The first error holds `needle`.
    fn first_error_has(text: &str, needle: &str) {
        let all = errors(text);
        assert!(
            all.first().is_some_and(|e| e.contains(needle)),
            "{text:?} gave {all:?}, not {needle:?}"
        );
    }

    /// Some error holds `needle`.
    fn error_has(text: &str, needle: &str) {
        let all = errors(text);
        assert!(
            all.iter().any(|e| e.contains(needle)),
            "{text:?} gave {all:?}, not {needle:?}"
        );
    }

    fn dispatch(to: &str, body: &str) -> Dispatch {
        Dispatch {
            to: to.into(),
            agent: None,
            model: None,
            effort: None,
            shared: None,
            permission: None,
            body: body.into(),
        }
    }

    #[test]
    fn pulls_dispatch_blocks_out_and_keeps_the_text_for_the_user() {
        let reply = [
            "Plan: api first, then ui.",
            "<dispatch to=\"API\" agent=\"Codex\" model=\"gpt-6.3-astra\" effort=\"High\">",
            "Build POST /login.",
            "</dispatch>",
            "",
            "",
            "",
            "<dispatch to='db'>Add a users table.</dispatch>",
            "<dispatch   to=\"ui\">Wire the form to <code>/login</code>.</dispatch>",
            "Waiting for both.",
        ]
        .join("\n");
        let r = parse_dispatches(&reply);
        assert_eq!(r.rest, "Plan: api first, then ui.\n\nWaiting for both.");
        assert!(r.errors.is_empty());
        let api = Dispatch {
            agent: Some("codex".into()),
            model: Some("gpt-6.3-astra".into()),
            effort: Some("high".into()),
            ..dispatch("api", "Build POST /login.")
        };
        let ui = dispatch("ui", "Wire the form to <code>/login</code>.");
        assert_eq!(r.dispatches, [api, dispatch("db", "Add a users table."), ui]);
    }

    #[test]
    fn treats_code_as_content_so_inline_code_and_fences_are_not_protocol() {
        let text = "Use `<dispatch to=\"x\">` to message a worker.";
        assert_eq!(
            parse_dispatches(text),
            Parsed {
                rest: text.into(),
                dispatches: vec![],
                members: vec![],
                shared: None,
                plan: None,
                report: None,
                errors: vec![]
            }
        );
        let body = "Run:\n```sh\nnpm test -- --grep '</dispatch>'\n```\nthen report.";
        let r = parse_dispatches(&format!("<dispatch to=\"api\">{body}</dispatch>"));
        assert!(r.errors.is_empty());
        assert_eq!(r.dispatches[0].body, body);
    }

    #[test]
    fn reports_every_format_mistake_and_keeps_the_text_readable() {
        first_error_has("<dispatch to=\"a\">hi", "no matching </dispatch>");
        first_error_has("hi</dispatch>", "no opening");
        first_error_has(
            "<dispatch to=\"a\" modle=\"x\">hi</dispatch>",
            "unknown attribute \"modle\"",
        );
        first_error_has("<dispatch to=\"a\" to=\"b\">hi</dispatch>", "appears twice");
        first_error_has("<dispatch to=a>hi</dispatch>", "cannot read the attributes");
        first_error_has("<dispatch>hi</dispatch>", "missing to=");
        first_error_has("<dispatch to=\"user\">hi</dispatch>", "outside dispatch blocks");
        first_error_has("<dispatch to=\"App\">hi</dispatch>", "not a valid nickname");
        first_error_has("<dispatch to=\"Bad Name\">hi</dispatch>", "not a valid nickname");
        first_error_has("<dispatch to=\"a\" agent=\"gpt\">hi</dispatch>", "agent must be");
        first_error_has("<dispatch to=\"a\" shared=\"maybe\">hi</dispatch>", "shared must be");
        first_error_has("<dispatch to=\"a\">  </dispatch>", "empty");
        first_error_has(
            "<dispatch to=\"a\">x</dispatch><dispatch to=\"A\">y</dispatch>",
            "second block for \"a\"",
        );
        first_error_has("<shared>a</shared><shared>b</shared>", "2 <shared> blocks");
        first_error_has("<shared>a", "no matching pair");
        assert!(!errors("<dispatch to=\"a\">x <dispatch to=\"b\">y</dispatch>").is_empty());

        let fenced = "Sending:\n```\n<dispatch to=\"a\">x</dispatch>\n```";
        let r = parse_dispatches(fenced);
        assert!(r.errors[0].contains("inside a code fence"));
        assert!(r.dispatches.is_empty());
        assert_eq!(r.rest, fenced);

        // Errors name the block they are about, and the good blocks are still parsed for the caller to hold back.
        let mixed = parse_dispatches("<dispatch to=\"a\">ok</dispatch>\n<dispatch to=\"b\" agent=\"x\">no</dispatch>");
        assert_eq!(
            mixed.errors,
            ["Block 2 (to=\"b\"): agent must be claude, codex, agy, api"]
        );
        assert_eq!(mixed.dispatches.len(), 2);
    }

    #[test]
    fn takes_the_shared_block_as_the_new_shared_context_and_reads_shared_on_dispatches() {
        let r = parse_dispatches(
            &[
                "Plan ready.",
                "<shared>\nGoal: ship login\nOwner: api\n</shared>",
                "<dispatch to=\"rev\" shared=\"no\" effort=\"high\">Review it.</dispatch>",
                "<dispatch to=\"api\" shared=\"YES\">Build it.</dispatch>",
                "<dispatch to=\"ui\">Draw it.</dispatch>",
            ]
            .join("\n"),
        );
        assert_eq!(r.rest, "Plan ready.");
        assert_eq!(r.shared.as_deref(), Some("Goal: ship login\nOwner: api"));
        let seen: Vec<_> = r
            .dispatches
            .iter()
            .map(|d| (d.to.as_str(), d.shared, d.effort.as_deref()))
            .collect();
        let (on, off) = (Some(SharedVisibility::On), Some(SharedVisibility::Off));
        assert_eq!(
            seen,
            [("rev", off, Some("high")), ("api", on, None), ("ui", None, None)]
        );
        assert_eq!(parse_dispatches("no blocks").shared, None);
        assert_eq!(parse_dispatches("<shared></shared>").shared.as_deref(), Some(""));
    }

    #[test]
    fn takes_a_workers_report_out_of_the_reply() {
        let r = parse_dispatches(
            "Ran the suite twice.\n<report status=\"Done\">\nchanged: server/auth.ts\ncheck: npm test 24/24 pass\n</report>",
        );
        assert_eq!(r.rest, "Ran the suite twice.");
        let report = Report {
            status: ReportStatus::Done,
            body: "changed: server/auth.ts\ncheck: npm test 24/24 pass".into(),
        };
        assert_eq!(r.report, Some(report));
        assert!(r.errors.is_empty());

        // An unknown status keeps the block in the text, so the sender still gets all of it.
        let odd = parse_dispatches("<report status='finished'>x</report>");
        assert_eq!(odd.report, None);
        assert_eq!(odd.rest, "<report status='finished'>x</report>");
        // A report shown in a code fence is an example, not a report.
        assert_eq!(
            parse_dispatches("```\n<report status=\"done\">x</report>\n```").report,
            None
        );
    }

    #[test]
    fn reads_a_plan_and_its_task_lines() {
        let r = parse_dispatches(
            "Plan set.\n<plan goal=\"Ship login\">\n- @api POST /login endpoint\n2. [ ] Login form\n\n</plan>",
        );
        assert!(r.errors.is_empty());
        assert_eq!(r.rest, "Plan set.");
        let item = |owner: &str, title: &str| PlanItem {
            owner: owner.into(),
            title: title.into(),
        };
        let plan = PlanBlock {
            goal: Some("Ship login".into()),
            items: vec![item("api", "POST /login endpoint"), item("", "Login form")],
        };
        assert_eq!(r.plan, Some(plan));
        first_error_has("<plan owner=\"x\">a</plan>", "unknown attribute \"owner\"");
        first_error_has("<plan>a</plan><plan>b</plan>", "2 <plan> blocks");
        first_error_has("<plan>a", "<plan> tag has no matching pair");
        assert_eq!(parse_task_line("   "), None);
        assert_eq!(parse_task_line("* [x] @UI_2 fix nav"), Some(item("ui_2", "fix nav")));
    }

    #[test]
    fn refuses_protocol_tags_inside_another_block() {
        assert!(!errors("<dispatch to=\"api\">Do it.\n<shared>half a block</dispatch>").is_empty());
        let nested = "contains another protocol tag";
        error_has(
            "<dispatch to=\"api\">Do it.\n<shared>new goal</shared></dispatch>",
            nested,
        );
        error_has("<shared>goal <dispatch to=\"api\">x</dispatch></shared>", nested);
        // In code it is content.
        assert!(errors("<dispatch to=\"api\">Write `<shared>` blocks.</dispatch>").is_empty());
    }

    #[test]
    fn a_report_cannot_swallow_other_protocol_tags() {
        error_has(
            "<report status=\"done\"><shared>oops</report>\n<dispatch to=\"api\">Go.</dispatch>",
            "contains another protocol tag",
        );
    }

    #[test]
    fn an_unclosed_report_or_a_malformed_closing_tag_is_refused() {
        error_has(
            "<report status=\"done\">unclosed <dispatch to=\"api\" agent=\"claude\">Build.</dispatch>",
            "<report> tag has no matching",
        );
        error_has(
            "<dispatch to=\"api\">Go.</dispatch>\n</ dispatch>",
            "not written exactly",
        );
    }

    #[test]
    fn a_stray_closing_tag_inside_a_complete_block_is_refused() {
        error_has(
            "<shared>hello</report></shared><dispatch to=\"api\" agent=\"claude\">Build.</dispatch>",
            "contains another protocol tag",
        );
    }

    #[test]
    fn any_report_tag_inside_a_block_and_inline_code_in_a_plan_goal() {
        error_has(
            "<shared>text<report></shared><dispatch to=\"api\" agent=\"claude\">Build.</dispatch>",
            "another protocol tag",
        );
        let r = parse_dispatches("<plan goal=\"Fix `api`\">\n- [ ] @api Patch\n</plan>");
        assert!(r.errors.is_empty());
        assert_eq!(r.plan.and_then(|p| p.goal).as_deref(), Some("Fix `api`"));
    }

    #[test]
    fn a_longer_closing_fence_still_closes_and_custom_tags_that_only_start_with_a_protocol_name_are_text() {
        let fenced = parse_dispatches("Example:\n```\n<dispatch to=\"api\">Build.</dispatch>\n````\nDone.");
        assert!(fenced.dispatches.is_empty());
        let custom = parse_dispatches(
            "<dispatch to=\"api\" agent=\"claude\">Render a <report-table> and a <plan-view>.</dispatch>",
        );
        assert!(custom.errors.is_empty());
        assert_eq!(custom.dispatches.len(), 1);
    }

    #[test]
    fn blocks_in_a_blockquoted_fence_or_multi_line_inline_code_are_not_sent() {
        let quoted = parse_dispatches("> ```\n> <dispatch to=\"api\" agent=\"claude\">Build.</dispatch>\n> ```");
        assert!(quoted.dispatches.is_empty());
        assert!(quoted.errors.join("\n").contains("inside a code fence"));
        let inline = parse_dispatches("See `<dispatch to=\"api\">\nBuild.</dispatch>` for the form.");
        assert!(inline.dispatches.is_empty());
        assert!(inline.errors.join("\n").contains("inline code"));
        assert!(errors("Run ``a ` b`` and `npm test`.").is_empty());
    }

    #[test]
    fn blocks_in_list_fences_or_indented_code_are_not_sent_and_empty_settings_are_refused() {
        let listed = parse_dispatches(
            "Steps:\n\n- Example:\n  ~~~xml\n  <dispatch to=\"api\" agent=\"claude\">Build.</dispatch>\n  ~~~",
        );
        assert!(listed.dispatches.is_empty());
        let indented = parse_dispatches(
            "Example:\n\n    <dispatch to=\"api\" agent=\"claude\">\n    Build.\n    </dispatch>\n\nDone.",
        );
        assert!(indented.dispatches.is_empty());
        error_has("<dispatch to=\"api\" model=\"\">Build.</dispatch>", "model is empty");
        error_has("<dispatch to=\"api\" effort=\" \">Build.</dispatch>", "effort is empty");
        error_has(
            "<dispatch to=\"api\" permission=\"edit\">Build.</dispatch>",
            "permission must be \"full\", or left out",
        );
        let full = parse_dispatches("<dispatch to=\"api\" permission=\"Full\">Build.</dispatch>");
        assert_eq!(full.dispatches[0].permission, Some(Permission::Full));
    }

    #[test]
    fn code_as_the_markdown_renderer_sees_it_nested_quoted_indented_and_unclosed_fences_are_not_sent() {
        for text in [
            "- > ~~~xml\n  > <dispatch to=\"api\" agent=\"claude\">Build.</dispatch>\n  > ~~~",
            ">     <dispatch to=\"api\" agent=\"claude\">do it</dispatch>",
            "Example:\n\n~~~\n<dispatch to=\"api\" agent=\"claude\">Build.</dispatch>\n",
        ] {
            let r = parse_dispatches(text);
            assert!(r.dispatches.is_empty(), "{text}");
            assert!(r.errors.join("\n").contains("code fence or inline code"), "{text}");
        }
        // A dispatch inside a list item is still a dispatch.
        let listed = parse_dispatches("1. Send:\n\n    <dispatch to=\"api\" agent=\"claude\">Build.</dispatch>");
        assert_eq!(listed.dispatches.len(), 1);
    }

    #[test]
    fn a_multi_line_block_does_not_hide_the_code_or_the_inline_code_next_to_it() {
        // An example right after a block is code, as the feed shows it.
        let shared = parse_dispatches(
            "<shared>\nUse pnpm.\n</shared>\n```xml\n<dispatch to=\"api\" agent=\"claude\">Build.</dispatch>\n```",
        );
        assert!(shared.dispatches.is_empty());
        assert!(shared.errors.join("\n").contains("code fence or inline code"));
        // Inline code naming a tag inside a block's message is fine.
        let brief =
            parse_dispatches("<dispatch to=\"api\" agent=\"claude\">\nTell me what `<shared>` means.\n</dispatch>");
        assert!(brief.errors.is_empty());
        assert_eq!(brief.dispatches[0].body, "Tell me what `<shared>` means.");
        // A quoted report after a real one is an example: the real status stands.
        let report = parse_dispatches(
            "<report status=\"blocked\">\nneeds a key\n</report>\nA finished one reads `<report status=\"done\">ok</report>`.",
        );
        assert_eq!(report.report.map(|r| r.status), Some(ReportStatus::Blocked));
        // A NUL in the reply is text, not a mark of hidden code.
        parse_dispatches("odd \u{0}7\u{0} bytes `x`");
    }

    #[test]
    fn reads_member_tags_and_refuses_malformed_ones() {
        let ok = parse_dispatches(
            "Done.\n<member to=\"api\" action=\"reset\" agent=\"codex\"/>\n<member to=\"ui\" action=\"remove\" />",
        );
        let tag = |to: &str, action, agent: Option<&str>| MemberTag {
            to: to.into(),
            action,
            agent: agent.map(Into::into),
        };
        assert_eq!(
            ok.members,
            [
                tag("api", MemberVerb::Reset, Some("codex")),
                tag("ui", MemberVerb::Remove, None)
            ]
        );
        assert!(ok.errors.is_empty());
        assert_eq!(ok.rest, "Done.");
        let bad = parse_dispatches(
            "<member to=\"a\" action=\"stop\" agent=\"codex\"/> <member to=\"b\" action=\"kill\"/> <member to=\"orchestrator\" action=\"stop\"/> <member to=\"c\" action=\"stop\"></member>",
        );
        assert_eq!(bad.errors.len(), 4);
        let all = bad.errors.join("\n");
        for needle in [
            "agent goes only with action=\"reset\"",
            "action must be stop, reset, remove",
            "not a worker's nickname",
            "no </member>",
        ] {
            assert!(all.contains(needle), "{needle}");
        }
        // SVG has a <stop> tag, and code is content: neither is a member action.
        let svg = parse_dispatches("```svg\n<stop offset=\"0\"/>\n<member name=\"x\"/>\n```");
        assert!(svg.members.is_empty() && svg.errors.is_empty());
    }

    #[test]
    fn nicknames_follow_the_name_pattern() {
        assert!(valid_name("api") && valid_name("a-b_c9") && valid_name(&"a".repeat(32)));
        assert!(!valid_name("") && !valid_name("A") && !valid_name("_a") && !valid_name(&"a".repeat(33)));
    }

    #[test]
    fn never_panics_on_what_an_agent_might_write() {
        // Token soup of the characters the readers care about: a panic here would take a turn down with it.
        let pieces = [
            "<dispatch to=\"a\">",
            "</dispatch>",
            "<shared>",
            "```",
            "`",
            "\n",
            "> ",
            "- ",
            "<member ",
            "/>",
            "ก",
            "🎉",
            "\0",
        ];
        let mut seed = 7u32;
        for _ in 0..300 {
            let text: String = (0..12)
                .map(|_| {
                    seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                    pieces[(seed >> 16) as usize % pieces.len()]
                })
                .collect();
            parse_dispatches(&text);
        }
    }
}

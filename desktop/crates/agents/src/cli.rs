//! The command line for each CLI at each permission level, what its streamed output means, and its model lists
//! (server/agents/cli.ts). Running the command and reading its pipes is the runtime's work.

use crate::node::{joined, show, text, truthy};
use crate::protocol::js::{head, len16, trim};
use fstack_core::{AgentCatalog, AgentKind, CatalogModel, Permission, Usage};
use regex::Regex;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::Path;
use std::sync::LazyLock;

/// agy only takes the prompt as an argument; Windows caps a command line at 32767 chars.
pub const AGY_ARG_LIMIT: usize = 24_000;

/// The fgraph commands that only read the code graph, which a read-only session may run too.
pub const GRAPH_READS: [&str; 3] = ["fgraph find", "fgraph show", "fgraph file"];

#[derive(Debug, Clone)]
pub struct TurnSpec {
    pub agent: AgentKind,
    pub model: String,
    pub effort: String,
    pub permission: Permission,
    /// Command prefixes allowed at the edit and auto levels.
    pub allow: Vec<String>,
    /// The CLI's own session/thread/conversation id from an earlier turn, or None for a new one.
    pub resume_id: Option<String>,
    pub prompt: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub bin: String,
    pub args: Vec<String>,
    /// The prompt goes through stdin when the CLI supports it, so it is not bound by the Windows command-line limit.
    pub stdin: Option<String>,
}

fn strings<const N: usize>(list: [&str; N]) -> impl Iterator<Item = String> {
    list.into_iter().map(String::from)
}

/// `write_prompt_file` saves a prompt too long for agy's command line and returns where.
pub fn build_command(spec: &TurnSpec, write_prompt_file: impl FnOnce(&str) -> String) -> Command {
    let TurnSpec {
        agent,
        model,
        effort,
        permission,
        allow,
        resume_id,
        prompt,
    } = spec;
    let allowed: Vec<String> = match permission {
        Permission::Read => GRAPH_READS.iter().map(|p| p.to_string()).collect(),
        Permission::Edit | Permission::Auto => allow.iter().cloned().chain(["fgraph".to_string()]).collect(),
        Permission::Full => vec![],
    };
    let option = |flag: &str, value: &String| (!value.is_empty()).then(|| [flag.to_string(), value.clone()]);
    match agent {
        AgentKind::Claude => {
            let mut args: Vec<String> = strings([
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
                "--include-partial-messages",
            ])
            .collect();
            // Streams text and thinking as it is generated instead of one block per message.
            args.extend(option("--model", model).into_iter().flatten());
            args.extend(option("--effort", effort).into_iter().flatten());
            match permission {
                Permission::Read => {}
                Permission::Edit => args.extend(strings(["--permission-mode", "acceptEdits"])),
                Permission::Auto => args.extend(strings(["--permission-mode", "auto"])),
                Permission::Full => args.push("--dangerously-skip-permissions".into()),
            }
            if !allowed.is_empty() {
                // claude runs commands with Bash, or PowerShell on Windows: each has its own rules.
                args.push("--allowedTools".into());
                args.extend(
                    allowed
                        .iter()
                        .flat_map(|p| [format!("Bash({p}:*)"), format!("PowerShell({p}:*)")]),
                );
            }
            match resume_id {
                Some(id) => args.extend(["--resume".to_string(), id.clone()]),
                None => args.extend(["--session-id".to_string(), uuid::Uuid::new_v4().to_string()]),
            }
            Command {
                bin: "claude".into(),
                args,
                stdin: Some(prompt.clone()),
            }
        }
        AgentKind::Codex => {
            let mut flags: Vec<String> = strings(["--json", "--skip-git-repo-check"]).collect();
            // Nobody is there to approve, except codex's own reviewer at the auto level.
            flags.extend(match permission {
                Permission::Auto => strings(["-c", "approval_policy=on-request"]),
                _ => strings(["-c", "approval_policy=never"]),
            });
            flags.extend(option("-m", model).into_iter().flatten());
            if !effort.is_empty() {
                flags.extend(["-c".to_string(), format!("model_reasoning_effort={effort}")]);
            }
            match permission {
                Permission::Read => flags.extend(strings(["-c", "sandbox_mode=read-only"])),
                Permission::Edit => flags.extend(strings(["-c", "sandbox_mode=workspace-write"])),
                // What --approve-for-me sets: `exec resume` does not take the flag.
                Permission::Auto => flags.extend(strings([
                    "-c",
                    "approvals_reviewer=auto_review",
                    "-c",
                    "sandbox_mode=workspace-write",
                ])),
                Permission::Full => flags.push("--dangerously-bypass-approvals-and-sandbox".into()),
            }
            let mut args = vec!["exec".to_string()];
            if let Some(id) = resume_id {
                args.extend(["resume".to_string(), id.clone()]);
            }
            args.extend(flags);
            args.push("-".into());
            Command {
                bin: "codex".into(),
                args,
                stdin: Some(prompt.clone()),
            }
        }
        AgentKind::Agy => {
            // JavaScript counts the limit in UTF-16 units.
            let message = if len16(prompt) > AGY_ARG_LIMIT {
                format!(
                    "This turn's message is too long to pass inline. Read this whole file and treat its content as the message:\n{}",
                    write_prompt_file(prompt)
                )
            } else {
                prompt.clone()
            };
            let mut args: Vec<String> = strings(["--output-format", "stream-json"]).collect();
            args.extend(option("--model", model).into_iter().flatten());
            args.extend(option("--effort", effort).into_iter().flatten());
            match permission {
                Permission::Read => args.extend(strings(["--mode", "plan"])),
                // shortcut: agy has no reviewer here, so the orchestrator decides. Its own --mode auto needs Windows 11
                // 24H2, and elsewhere warns and runs in its default mode: use it once fstack can tell that it works.
                Permission::Edit | Permission::Auto => args.extend(strings(["--mode", "accept-edits"])),
                Permission::Full => args.push("--dangerously-skip-permissions".into()),
            }
            if !allowed.is_empty() {
                // For this session only, never saved to agy's settings.
                let allow: Vec<String> = allowed.iter().map(|p| format!("command({p})")).collect();
                args.extend([
                    "--settings".to_string(),
                    json!({ "permissions": { "allow": allow } }).to_string(),
                ]);
            }
            if let Some(id) = resume_id {
                args.extend(["--conversation".to_string(), id.clone()]);
            }
            args.push(format!("--print={message}"));
            Command {
                bin: "agy".into(),
                args,
                stdin: None,
            }
        }
        AgentKind::Api => {
            let stdin = json!({
                "model": model, "effort": effort, "permission": permission,
                "allow": allowed, "resumeId": resume_id, "prompt": prompt,
            });
            // fstack's own agent runs as `fstack api-turn`, one process a turn, so stop and retries work as for a CLI.
            let bin = std::env::current_exe().map_or_else(|_| "fstack".into(), |p| p.to_string_lossy().into_owned());
            Command {
                bin,
                args: vec!["api-turn".into()],
                stdin: Some(stdin.to_string()),
            }
        }
    }
}

/// What the CLI's output says, in the order it says it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TurnEvent {
    SessionId(String),
    /// The model the CLI reports it runs.
    Model(String),
    /// The / command names claude listed for this folder, for `remember_commands`.
    Commands {
        cwd: String,
        names: Vec<String>,
    },
    Append(String),
    /// Reasoning text, for CLIs that show it.
    Thinking(String),
    Activity(String),
    Usage(Usage),
    Done {
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
}

fn describe_tool(name: Option<&Value>, input: Option<&Value>) -> String {
    const KEYS: [&str; 9] = [
        "command",
        "file_path",
        "path",
        "Path",
        "pattern",
        "url",
        "query",
        "description",
        "CommandLine",
    ];
    let detail = KEYS.iter().find_map(|k| input.and_then(|i| i.get(k)).and_then(text));
    let line = match detail {
        Some(d) => format!("{} {d}", show(name)),
        None => show(name),
    };
    if len16(&line) > 200 {
        format!("{}…", head(&line, 199))
    } else {
        line
    }
}

fn tokens(v: &Value) -> u64 {
    v.as_u64().unwrap_or(0)
}

/// claude counts what it wrote to its cache and read from it apart from the rest of the input.
fn claude_input(u: &Value) -> u64 {
    tokens(&u["input_tokens"]) + tokens(&u["cache_creation_input_tokens"]) + tokens(&u["cache_read_input_tokens"])
}

/// agy too: its `input_tokens` leaves out what it read from the cache.
fn agy_input(u: &Value) -> u64 {
    tokens(&u["input_tokens"]) + tokens(&u["cache_read_tokens"])
}

/// Reads the parsed JSON lines of one CLI's output, one at a time. It keeps what it needs between lines.
pub struct Parser {
    agent: AgentKind,
    /// claude: text that already arrived as deltas must not be appended again when its full message lands.
    streamed: bool,
    /// codex: the last message, which is the reply.
    last: String,
    /// agy: the steps whose tool was already shown.
    seen_tools: HashSet<String>,
    /// codex: the tools it ran this turn.
    tools: u64,
    /// How long the conversation is: the input of the turn's last request, 0 when the CLI has not said. A turn's own
    /// usage adds up every request, and each tool call is one more request with the whole conversation in it.
    pub context: u64,
    /// codex and agy: what the conversation has used in all, which is what they report. The caller sets it to what it
    /// was when the last turn ended.
    pub total: Usage,
}

impl Parser {
    pub fn new(agent: AgentKind) -> Self {
        Self {
            agent,
            streamed: false,
            last: String::new(),
            seen_tools: HashSet::new(),
            tools: 0,
            context: 0,
            total: Usage::default(),
        }
    }

    pub fn parse(&mut self, e: &Value) -> Vec<TurnEvent> {
        let mut out = vec![];
        match self.agent {
            AgentKind::Claude => self.claude(e, &mut out),
            AgentKind::Codex => self.codex(e, &mut out),
            AgentKind::Agy => self.agy(e, &mut out),
            AgentKind::Api => api(e, &mut out),
        }
        for e in &out {
            // The api agent says what each request used, as it goes.
            if let TurnEvent::Usage(u) = e
                && (self.context == 0 || self.agent == AgentKind::Api)
            {
                self.context = u.input;
            }
        }
        out
    }

    /// This turn's part of what the whole conversation has used.
    fn own(&mut self, total: Usage) -> Usage {
        let before = std::mem::replace(&mut self.total, total.clone());
        // Less than before is a count that started over.
        if total.input < before.input {
            return total;
        }
        Usage {
            input: total.input - before.input,
            cached: total.cached.saturating_sub(before.cached),
            output: total.output.saturating_sub(before.output),
        }
    }

    fn claude(&mut self, e: &Value, out: &mut Vec<TurnEvent>) {
        let nested = truthy(e.get("parent_tool_use_id"));
        match e["type"].as_str() {
            Some("system") if e["subtype"] == "init" => {
                if let Some(id) = text(&e["session_id"]) {
                    out.push(TurnEvent::SessionId(id.into()));
                }
                if let (Some(cwd), Some(names)) = (text(&e["cwd"]), e["slash_commands"].as_array()) {
                    let names = names
                        .iter()
                        .filter_map(Value::as_str)
                        .take(500)
                        .map(String::from)
                        .collect();
                    out.push(TurnEvent::Commands { cwd: cwd.into(), names });
                }
                if let Some(model) = text(&e["model"]) {
                    out.push(TurnEvent::Model(model.into()));
                }
            }
            Some("stream_event") if !nested => {
                let event = &e["event"];
                let delta = if event["type"] == "content_block_delta" {
                    &event["delta"]
                } else {
                    &Value::Null
                };
                if delta["type"] == "text_delta"
                    && let Some(t) = text(&delta["text"])
                {
                    self.streamed = true;
                    out.push(TurnEvent::Append(t.into()));
                } else if delta["type"] == "thinking_delta"
                    && let Some(t) = text(&delta["thinking"])
                {
                    out.push(TurnEvent::Thinking(t.into()));
                }
            }
            Some("assistant") => {
                for block in e["message"]["content"].as_array().into_iter().flatten() {
                    if block["type"] == "text"
                        && let Some(t) = text(&block["text"])
                    {
                        let shown = if self.streamed && !nested {
                            "\n\n".into()
                        } else {
                            format!("{t}\n\n")
                        };
                        out.push(TurnEvent::Append(shown));
                    } else if block["type"] == "tool_use" {
                        out.push(TurnEvent::Activity(describe_tool(
                            block.get("name"),
                            block.get("input"),
                        )));
                    }
                }
                if !nested {
                    self.streamed = false;
                    // A message the CLI wrote itself, such as an error, used nothing.
                    self.context = match claude_input(&e["message"]["usage"]) {
                        0 => self.context,
                        input => input,
                    };
                }
            }
            Some("result") => {
                let u = &e["usage"];
                out.push(TurnEvent::Usage(Usage {
                    input: claude_input(u),
                    cached: tokens(&u["cache_read_input_tokens"]),
                    output: tokens(&u["output_tokens"]),
                }));
                let error = truthy(e.get("is_error")).then(|| {
                    text(&e["result"])
                        .or(text(&e["subtype"]))
                        .unwrap_or("error")
                        .to_string()
                });
                out.push(TurnEvent::Done {
                    text: e["result"].as_str().unwrap_or("").into(),
                    error,
                });
            }
            _ => {}
        }
    }

    fn codex(&mut self, e: &Value, out: &mut Vec<TurnEvent>) {
        let item = &e["item"];
        match e["type"].as_str() {
            Some("thread.started") => {
                if let Some(id) = e["thread_id"].as_str() {
                    out.push(TurnEvent::SessionId(id.into()));
                }
            }
            Some("item.started") if item["type"] == "command_execution" => {
                out.push(TurnEvent::Activity(format!("$ {}", show(item.get("command")))));
            }
            Some("item.completed") => {
                if let Some("command_execution" | "file_change" | "mcp_tool_call" | "web_search") =
                    item["type"].as_str()
                {
                    self.tools += 1;
                }
                match item["type"].as_str() {
                    Some("agent_message") => {
                        self.last = item["text"].as_str().unwrap_or("").into();
                        out.push(TurnEvent::Append(format!("{}\n\n", self.last)));
                    }
                    Some("file_change") => {
                        let paths: Vec<String> = item["changes"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|c| c.get("path").map_or_else(String::new, joined))
                            .collect();
                        out.push(TurnEvent::Activity(format!("edit {}", paths.join(", "))));
                    }
                    Some("reasoning") if text(&item["text"]).is_some() => {
                        out.push(TurnEvent::Thinking(format!(
                            "{}\n\n",
                            item["text"].as_str().unwrap_or("")
                        )));
                    }
                    Some("mcp_tool_call") => {
                        out.push(TurnEvent::Activity(format!(
                            "{}.{}",
                            show(item.get("server")),
                            show(item.get("tool"))
                        )));
                    }
                    Some("web_search") => {
                        out.push(TurnEvent::Activity(format!(
                            "web_search {}",
                            item.get("query").map_or_else(String::new, joined)
                        )));
                    }
                    Some("error") => out.push(TurnEvent::Activity(format!("error {}", show(item.get("message"))))),
                    _ => {}
                }
            }
            Some("turn.completed") => {
                let u = &e["usage"];
                let own = self.own(Usage {
                    input: tokens(&u["input_tokens"]),
                    cached: tokens(&u["cached_input_tokens"]),
                    output: tokens(&u["output_tokens"]),
                });
                // shortcut: codex gives no usage per request, so this is the turn's mean one; read the last one's own
                // when `codex exec` prints it.
                self.context = own.input / (self.tools + 1);
                out.push(TurnEvent::Usage(own));
                out.push(TurnEvent::Done {
                    text: self.last.clone(),
                    error: None,
                });
            }
            Some("turn.failed") => {
                let error = e["error"]["message"].as_str().unwrap_or("turn failed");
                out.push(TurnEvent::Done {
                    text: self.last.clone(),
                    error: Some(error.into()),
                });
            }
            Some("error") => out.push(TurnEvent::Activity(format!("error {}", show(e.get("message"))))),
            _ => {}
        }
    }

    fn agy(&mut self, e: &Value, out: &mut Vec<TurnEvent>) {
        match e["event"].as_str() {
            Some("init") => {
                if let Some(id) = e["conversation_id"].as_str() {
                    out.push(TurnEvent::SessionId(id.into()));
                }
            }
            Some("step_update") => {
                let s = &e["step_update"];
                if s["usage"].is_object() {
                    self.context = agy_input(&s["usage"]);
                }
                if s["step_type"] == "agent_response"
                    && let Some(t) = text(&s["text_delta"])
                {
                    out.push(TurnEvent::Append(t.into()));
                } else if s["step_type"] == "tool" && self.seen_tools.insert(show(s.get("step_index"))) {
                    let parameters = s.get("tool_info").and_then(|i| i.get("parameters"));
                    out.push(TurnEvent::Activity(describe_tool(s.get("tool_name"), parameters)));
                }
            }
            Some("result") => {
                let r = &e["result"];
                let u = &r["usage"];
                let own = self.own(Usage {
                    input: agy_input(u),
                    cached: tokens(&u["cache_read_tokens"]),
                    output: tokens(&u["output_tokens"]),
                });
                out.push(TurnEvent::Usage(own));
                let error = if r["status"] == "SUCCESS" {
                    None
                } else {
                    text(&r["error"]).or(r["status"].as_str())
                };
                let mut reply = r["response"].as_str().unwrap_or("").to_string();
                // agy ends its turn at the first action it may not take, and says so on stderr alone.
                let denied = r["denied_actions"].as_array().into_iter().flatten();
                let denied: Vec<&str> = denied.filter_map(|a| text(&a["action"])).collect();
                if reply.is_empty() && error.is_none() && !denied.is_empty() {
                    reply = format!(
                        "agy stopped here, its work may not be done: this workspace's permission does not allow what it tried ({}). \
                         Allow the command in the workspace's settings, or give the work again without it.",
                        denied.join(", ")
                    );
                }
                out.push(TurnEvent::Done {
                    text: reply,
                    error: error.map(String::from),
                });
            }
            _ => {}
        }
    }
}

/// The lines the `api` agent writes (`fstack api-turn`).
fn api(e: &Value, out: &mut Vec<TurnEvent>) {
    let string = |k: &str| e[k].as_str().unwrap_or("").to_string();
    match e["type"].as_str() {
        Some("session") => out.push(TurnEvent::SessionId(string("id"))),
        Some("model") => out.push(TurnEvent::Model(string("id"))),
        Some("text") => out.push(TurnEvent::Append(string("text"))),
        Some("thinking") => out.push(TurnEvent::Thinking(string("text"))),
        Some("tool") => out.push(TurnEvent::Activity(string("text"))),
        Some("usage") => out.push(TurnEvent::Usage(Usage {
            input: tokens(&e["input"]),
            cached: tokens(&e["cached"]),
            output: tokens(&e["output"]),
        })),
        Some("done") => out.push(TurnEvent::Done {
            text: string("text"),
            error: e["error"].as_str().map(String::from),
        }),
        _ => {}
    }
}

const CLAUDE_EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
const AGY_EFFORTS: [&str; 6] = ["none", "low", "medium", "high", "xhigh", "max"];

fn model(id: &str, label: &str, efforts: Option<Vec<String>>) -> CatalogModel {
    CatalogModel {
        id: id.into(),
        label: label.into(),
        efforts,
    }
}

fn owned(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

pub fn claude_catalog() -> AgentCatalog {
    AgentCatalog {
        models: [
            ("fable", "Fable"),
            ("opus", "Opus"),
            ("sonnet", "Sonnet"),
            ("haiku", "Haiku"),
        ]
        .map(|(id, name)| model(id, &format!("{name} (latest)"), None))
        .into(),
        efforts: owned(&CLAUDE_EFFORTS),
    }
}

/// The models codex lists for the user, from the cache it keeps in its home folder.
pub fn codex_catalog(home: &Path) -> AgentCatalog {
    let read = || -> Result<Value, String> {
        let file = std::fs::read(home.join(".codex").join("models_cache.json")).map_err(|e| e.to_string())?;
        serde_json::from_slice(&file).map_err(|e| e.to_string())
    };
    let raw = match read() {
        Ok(raw) => raw,
        Err(err) => {
            eprintln!("codex model list unavailable: {err}");
            return AgentCatalog {
                models: vec![],
                efforts: owned(&["low", "medium", "high", "xhigh"]),
            };
        }
    };
    // A level is a name, or an object with the name as `effort`.
    let levels = |m: &Value| -> Vec<String> {
        m["supported_reasoning_levels"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|l| l["effort"].as_str().or(l.as_str()))
            .map(String::from)
            .collect()
    };
    let list: Vec<&Value> = raw["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["visibility"] == "list")
        .collect();
    let mut efforts: Vec<String> = vec![];
    for level in list.iter().flat_map(|m| levels(m)) {
        if !efforts.contains(&level) {
            efforts.push(level);
        }
    }
    let models = list
        .iter()
        .filter_map(|m| {
            let id = m["slug"].as_str()?;
            Some(model(id, m["display_name"].as_str().unwrap_or(id), Some(levels(m))))
        })
        .collect();
    AgentCatalog { models, efforts }
}

/// The command that lists agy's models, one line per model and effort, on stdout.
pub fn agy_models_command() -> Command {
    Command {
        bin: "agy".into(),
        args: vec!["models".into()],
        stdin: None,
    }
}

static EFFORT_NOTE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\([^)]*\)$").unwrap());

/// `agy models` lists one line per model and effort ("gemini-4-neon-high<TAB>Gemini 4 Neon (High)"), while agy takes
/// the model and the effort apart (--model gemini-4-neon --effort high). Lines that differ only by that ending become
/// one model with the efforts it was listed with; a model listed without one takes no effort.
pub fn agy_models(stdout: &str) -> AgentCatalog {
    let mut models: Vec<CatalogModel> = vec![];
    for line in stdout
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .filter(|l| l.contains('\t'))
    {
        let mut parts = line.split('\t').map(trim);
        let (id, label) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        let effort = AGY_EFFORTS.iter().find(|e| id.ends_with(&format!("-{e}")));
        let base = effort.map_or(id, |e| &id[..id.len() - e.len() - 1]);
        let efforts = effort.map(|e| e.to_string());
        match models.iter_mut().find(|m| m.id == base) {
            Some(known) => known.efforts.get_or_insert_default().extend(efforts),
            None => {
                let label = if effort.is_some() {
                    EFFORT_NOTE.replace(label, "").into_owned()
                } else {
                    label.to_string()
                };
                models.push(model(base, &label, Some(efforts.into_iter().collect())));
            }
        }
    }
    let rank = |e: &String| AGY_EFFORTS.iter().position(|x| x == e);
    for m in &mut models {
        m.efforts.get_or_insert_default().sort_by_key(rank);
    }
    let used: Vec<&str> = AGY_EFFORTS
        .into_iter()
        .filter(|e| models.iter().any(|m| m.efforts.iter().flatten().any(|x| x == e)))
        .collect();
    AgentCatalog {
        models,
        efforts: owned(if used.is_empty() { &AGY_EFFORTS } else { &used }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::fixture;

    fn run(agent: AgentKind, events: &[Value]) -> Vec<TurnEvent> {
        let mut parser = Parser::new(agent);
        events.iter().flat_map(|e| parser.parse(e)).collect()
    }

    /// The text, thinking, activity, usage and ending of a run, as `collect` of cli.test.ts gathers them.
    #[derive(Default, Debug, PartialEq)]
    struct Collected {
        text: String,
        thinking: String,
        activity: Vec<String>,
        usage: Vec<Usage>,
        done: Option<(String, Option<String>)>,
    }

    fn collect(agent: AgentKind, events: &[Value]) -> Collected {
        let mut out = Collected::default();
        for event in run(agent, events) {
            match event {
                TurnEvent::Append(t) => out.text += &t,
                TurnEvent::Thinking(t) => out.thinking += &t,
                TurnEvent::Activity(t) => out.activity.push(t),
                TurnEvent::Usage(u) => out.usage.push(u),
                TurnEvent::Done { text, error } => out.done = Some((text, error)),
                _ => {}
            }
        }
        out
    }

    fn usage(input: u64, cached: u64, output: u64) -> Usage {
        Usage { input, cached, output }
    }

    #[test]
    fn claude_streamed_text_is_not_appended_twice_when_the_full_message_arrives() {
        let delta =
            |d: Value| json!({ "type": "stream_event", "event": { "type": "content_block_delta", "delta": d } });
        let out = collect(
            AgentKind::Claude,
            &[
                delta(json!({ "type": "thinking_delta", "thinking": "Let me check." })),
                delta(json!({ "type": "text_delta", "text": "Hel" })),
                delta(json!({ "type": "text_delta", "text": "lo" })),
                json!({ "type": "assistant", "message": { "content": [
                    { "type": "text", "text": "Hello" },
                    { "type": "tool_use", "name": "Read", "input": { "file_path": "a.ts" } },
                ] } }),
                // A later message that arrived without deltas still shows.
                json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": "Done" }] } }),
                json!({ "type": "result", "result": "Done", "usage": {
                    "input_tokens": 10, "cache_creation_input_tokens": 5, "cache_read_input_tokens": 100, "output_tokens": 7 } }),
            ],
        );
        assert_eq!(out.text, "Hello\n\nDone\n\n");
        assert_eq!(out.thinking, "Let me check.");
        assert_eq!(out.activity, ["Read a.ts"]);
        assert_eq!(out.usage, [usage(115, 100, 7)]);
        assert_eq!(out.done, Some(("Done".into(), None)));
    }

    #[test]
    fn claudes_heartbeats_are_no_events_so_they_do_not_count_as_output_for_the_hang_watch() {
        let out = collect(
            AgentKind::Claude,
            &[
                json!({ "type": "tool_progress", "tool_use_id": "t1", "tool_name": "Bash", "elapsed_time_seconds": 3 }),
                json!({ "type": "system", "subtype": "status", "status": "requesting" }),
            ],
        );
        assert_eq!(
            (
                out.text.as_str(),
                out.thinking.as_str(),
                out.activity.len(),
                out.usage.len()
            ),
            ("", "", 0, 0)
        );
        assert_eq!(out.done, None);
    }

    #[test]
    fn codex_reasoning_items_become_thinking_and_usage_is_read_from_turn_completed() {
        let out = collect(
            AgentKind::Codex,
            &[
                json!({ "type": "item.completed", "item": { "type": "reasoning", "text": "Plan the fix" } }),
                json!({ "type": "item.completed", "item": { "type": "agent_message", "text": "Fixed." } }),
                json!({ "type": "turn.completed", "usage": { "input_tokens": 200, "cached_input_tokens": 150, "output_tokens": 20 } }),
            ],
        );
        assert_eq!(out.thinking, "Plan the fix\n\n");
        assert_eq!(out.usage, [usage(200, 150, 20)]);
        assert_eq!(out.done, Some(("Fixed.".into(), None)));
    }

    #[test]
    fn agy_usage_comes_with_the_result() {
        let out = collect(
            AgentKind::Agy,
            &[
                json!({ "event": "step_update", "step_update": { "step_type": "agent_response", "text_delta": "391" } }),
                json!({ "event": "result", "result": { "status": "SUCCESS", "response": "391",
                    "usage": { "input_tokens": 10894, "output_tokens": 161, "cache_read_tokens": 0 } } }),
            ],
        );
        assert_eq!(out.text, "391");
        assert_eq!(out.usage, [usage(10894, 0, 161)]);
    }

    #[test]
    fn codex_and_agy_report_the_whole_conversation_and_a_turn_counts_its_own_part() {
        // Two turns of one conversation, as codex-cli 0.177 and agy 1.6 reported them.
        let codex = |input: u64, cached: u64, output: u64| {
            json!({ "type": "turn.completed",
                "usage": { "input_tokens": input, "cached_input_tokens": cached, "output_tokens": output } })
        };
        let agy = |input: u64, cached: u64, output: u64| {
            json!({ "event": "result", "result": { "status": "SUCCESS", "response": "ok",
                "usage": { "input_tokens": input, "cache_read_tokens": cached, "output_tokens": output } } })
        };
        for (agent, first, second, turns) in [
            (
                AgentKind::Codex,
                codex(34956, 17319, 211),
                codex(52611, 34950, 228),
                [usage(34956, 17319, 211), usage(17655, 17631, 17)],
            ),
            (
                AgentKind::Agy,
                agy(14897, 10111, 368),
                agy(17335, 20726, 405),
                [usage(25008, 10111, 368), usage(13053, 10615, 37)],
            ),
        ] {
            let mut parser = Parser::new(agent);
            let one = parser.parse(&first);
            assert!(one.contains(&TurnEvent::Usage(turns[0].clone())), "{one:?}");
            let mut next = Parser::new(agent);
            next.total = parser.total;
            let two = next.parse(&second);
            assert!(two.contains(&TurnEvent::Usage(turns[1].clone())), "{two:?}");
            // A conversation whose count is not known, or started over, counts whole.
            next.total = usage(99999, 0, 0);
            let lost = next.parse(&first);
            assert!(lost.contains(&TurnEvent::Usage(turns[0].clone())), "{lost:?}");
        }
    }

    #[test]
    fn a_conversation_is_as_long_as_its_last_request_not_as_the_turns_sum() {
        let size = |agent: AgentKind, events: &[Value]| {
            let mut parser = Parser::new(agent);
            for e in events {
                parser.parse(e);
            }
            parser.context
        };
        let claude = |input: u64, cached: u64| {
            json!({ "type": "assistant", "message": { "content": [],
                "usage": { "input_tokens": 2, "cache_creation_input_tokens": input, "cache_read_input_tokens": cached } } })
        };
        let result = json!({ "type": "result", "result": "ok",
            "usage": { "input_tokens": 6, "cache_creation_input_tokens": 26386, "cache_read_input_tokens": 112841 } });
        let mut subagent = claude(900_000, 0);
        subagent["parent_tool_use_id"] = json!("t");
        let turn = [
            claude(26009, 20184),
            claude(271, 46193),
            subagent,
            claude(106, 46464),
            result.clone(),
        ];
        assert_eq!(size(AgentKind::Claude, &turn), 46572);
        // One that never said is as long as the turn's sum.
        assert_eq!(size(AgentKind::Claude, &[result]), 139233);

        let tool = json!({ "type": "item.completed", "item": { "type": "command_execution" } });
        let done = json!({ "type": "turn.completed", "usage": { "input_tokens": 72000 } });
        assert_eq!(size(AgentKind::Codex, &[tool.clone(), tool, done]), 24000);

        let step = |input: u64, cached: u64| {
            json!({ "event": "step_update", "step_update": { "step_type": "agent_response",
                "usage": { "input_tokens": input, "cache_read_tokens": cached } } })
        };
        let done = json!({ "event": "result", "result": { "status": "SUCCESS", "usage": { "input_tokens": 14897 } } });
        assert_eq!(size(AgentKind::Agy, &[step(12344, 0), step(2553, 10111), done]), 12664);

        let used = |input: u64| json!({ "type": "usage", "input": input, "cached": 0, "output": 1 });
        assert_eq!(size(AgentKind::Api, &[used(10), used(30)]), 30);
    }

    #[test]
    fn an_agy_turn_that_a_denied_action_ended_says_so() {
        let result = |response: &str| {
            json!({ "event": "result", "result": { "status": "SUCCESS", "response": response,
                "denied_actions": [{ "action": "command", "display_name": "Bash" }] } })
        };
        let (text, error) = collect(AgentKind::Agy, &[result("")]).done.unwrap();
        assert!(
            text.starts_with("agy stopped here") && text.contains("(command)"),
            "{text}"
        );
        assert_eq!(error, None);
        // One that went on after it has its own words.
        assert_eq!(collect(AgentKind::Agy, &[result("Done.")]).done.unwrap().0, "Done.");
    }

    fn spec(agent: AgentKind, permission: Permission) -> TurnSpec {
        TurnSpec {
            agent,
            model: String::new(),
            effort: String::new(),
            permission,
            allow: vec!["npm test".into(), "git status".into()],
            resume_id: None,
            prompt: "hi".into(),
        }
    }

    fn args(agent: AgentKind, permission: Permission) -> Vec<String> {
        build_command(&spec(agent, permission), |_| String::new()).args
    }

    fn after(list: &[String], flag: &str, n: usize) -> Vec<String> {
        let at = list.iter().position(|a| a == flag).unwrap();
        list[at + 1..at + 1 + n].to_vec()
    }

    #[test]
    fn allowed_commands_and_fgraph_reach_claude_and_agy_and_read_only_gets_fgraphs_reads_alone() {
        let claude = args(AgentKind::Claude, Permission::Edit);
        assert_eq!(
            after(&claude, "--allowedTools", 6),
            [
                "Bash(npm test:*)",
                "PowerShell(npm test:*)",
                "Bash(git status:*)",
                "PowerShell(git status:*)",
                "Bash(fgraph:*)",
                "PowerShell(fgraph:*)"
            ]
        );
        let agy = args(AgentKind::Agy, Permission::Edit);
        let settings: Value = serde_json::from_str(&after(&agy, "--settings", 1)[0]).unwrap();
        assert_eq!(
            settings,
            json!({ "permissions": { "allow": ["command(npm test)", "command(git status)", "command(fgraph)"] } })
        );
        let read = args(AgentKind::Claude, Permission::Read);
        assert_eq!(
            after(&read, "--allowedTools", 2),
            ["Bash(fgraph find:*)", "PowerShell(fgraph find:*)"]
        );
        assert!(!read.contains(&"Bash(npm test:*)".to_string()));
        // Full needs no list.
        assert!(!args(AgentKind::Claude, Permission::Full).contains(&"--allowedTools".to_string()));
        assert!(!args(AgentKind::Agy, Permission::Full).contains(&"--settings".to_string()));
    }

    #[test]
    fn auto_hands_approvals_to_the_clis_own_reviewer_and_agy_keeps_to_edits() {
        let claude = args(AgentKind::Claude, Permission::Auto);
        assert_eq!(after(&claude, "--permission-mode", 1), ["auto"]);
        assert_eq!(after(&claude, "--allowedTools", 1), ["Bash(npm test:*)"]);
        let codex = args(AgentKind::Codex, Permission::Auto);
        for value in [
            "approval_policy=on-request",
            "approvals_reviewer=auto_review",
            "sandbox_mode=workspace-write",
        ] {
            assert!(codex.contains(&value.to_string()), "{value} is missing: {codex:?}");
        }
        assert!(!codex.contains(&"approval_policy=never".to_string()));
        assert!(args(AgentKind::Codex, Permission::Edit).contains(&"approval_policy=never".to_string()));
        assert_eq!(
            args(AgentKind::Agy, Permission::Auto),
            args(AgentKind::Agy, Permission::Edit)
        );
    }

    #[test]
    fn agys_per_effort_model_lines_become_one_model_with_the_efforts_it_takes() {
        let out = [
            "Fetching available models...",
            "gemini-4-neon-high\tGemini 4 Neon (High)",
            "gemini-4-neon-xhigh\tGemini 4 Neon (XHigh)",
            "gemini-4-neon-low\tGemini 4 Neon (Low)",
            "gemini-4-carbon-medium\tGemini 4 Carbon (Medium)",
            "gemini-pro-orchestrator-neon\tOrchestrator (Neon)",
            "claude-opus-5-5-low\tClaude Opus 5.5 (Low)",
            "",
        ]
        .join("\r\n");
        let m = |id: &str, label: &str, efforts: &[&str]| model(id, label, Some(owned(efforts)));
        let catalog = agy_models(&out);
        assert_eq!(
            catalog.models,
            [
                m("gemini-4-neon", "Gemini 4 Neon", &["low", "high", "xhigh"]),
                m("gemini-4-carbon", "Gemini 4 Carbon", &["medium"]),
                m("gemini-pro-orchestrator-neon", "Orchestrator (Neon)", &[]),
                m("claude-opus-5-5", "Claude Opus 5.5", &["low"]),
            ]
        );
        assert_eq!(catalog.efforts, ["low", "medium", "high", "xhigh"]);
        // No list (agy missing or offline): no models, every effort agy knows.
        assert_eq!(
            agy_models(""),
            AgentCatalog {
                models: vec![],
                efforts: owned(&AGY_EFFORTS)
            }
        );
    }

    #[test]
    fn the_codex_list_is_what_its_cache_shows_to_the_user() {
        let home = tempfile::tempdir().unwrap();
        // No cache: no models, and the efforts codex has had.
        assert_eq!(codex_catalog(home.path()).efforts, ["low", "medium", "high", "xhigh"]);
        std::fs::create_dir(home.path().join(".codex")).unwrap();
        let cache = json!({ "models": [
            { "slug": "a", "display_name": "A", "visibility": "list", "supported_reasoning_levels": [{ "effort": "low" }, { "effort": "high" }] },
            { "slug": "hidden", "visibility": "hide", "supported_reasoning_levels": [{ "effort": "max" }] },
            { "slug": "b", "visibility": "list", "supported_reasoning_levels": ["high", "medium"] },
            { "slug": "c", "display_name": "C", "visibility": "list" },
            { "display_name": "no slug", "visibility": "list" },
        ] });
        std::fs::write(home.path().join(".codex/models_cache.json"), cache.to_string()).unwrap();
        let catalog = codex_catalog(home.path());
        let m = |id: &str, label: &str, efforts: &[&str]| model(id, label, Some(owned(efforts)));
        assert_eq!(
            catalog.models,
            [
                m("a", "A", &["low", "high"]),
                m("b", "b", &["high", "medium"]),
                m("c", "C", &[])
            ]
        );
        assert_eq!(catalog.efforts, ["low", "high", "medium"]);
    }

    // The goldens: what the TypeScript gives for the same input. desktop/tools/agents.ts writes them.
    fn golden(path: &str) -> Value {
        serde_json::from_slice(&std::fs::read(fixture(path)).unwrap()).unwrap()
    }

    #[test]
    fn command_lines_match_the_typescript() {
        let cases = golden("commands.json");
        assert!(cases.as_array().unwrap().len() > 200);
        for case in cases.as_array().unwrap() {
            let input = &case["input"];
            let agent: AgentKind = serde_json::from_value(input["agent"].clone()).unwrap();
            let prompt = match &input["prompt"] {
                Value::String(s) => s.clone(),
                p => p["repeat"]
                    .as_str()
                    .unwrap()
                    .repeat(p["times"].as_u64().unwrap() as usize),
            };
            let spec = TurnSpec {
                agent,
                model: input["model"].as_str().unwrap().into(),
                effort: input["effort"].as_str().unwrap().into(),
                permission: serde_json::from_value(input["permission"].clone()).unwrap(),
                allow: serde_json::from_value(input["allow"].clone()).unwrap(),
                resume_id: input["resumeId"].as_str().map(String::from),
                prompt,
            };
            let mut cmd = build_command(&spec, |_| "<prompt file>".into());
            let expected = &case["command"];
            if agent == AgentKind::Api {
                // The program and its arguments are the TypeScript's own; the stdin is the contract.
                assert_eq!(cmd.args, ["api-turn"]);
            } else if let Some(at) = cmd.args.iter().position(|a| a == "--session-id") {
                // A new conversation gets a new id each time.
                uuid::Uuid::parse_str(&cmd.args[at + 1]).unwrap();
                cmd.args[at + 1] = "<uuid>".into();
            }
            let got = if agent == AgentKind::Api {
                json!({ "stdin": cmd.stdin })
            } else {
                json!({ "bin": cmd.bin, "args": cmd.args, "stdin": cmd.stdin })
            };
            let label = format!(
                "{} {}",
                expected,
                input.to_string().chars().take(200).collect::<String>()
            );
            assert_eq!(&got, expected, "{label}");
        }
    }

    /// Each line of a stream the way turn.ts reads it: one that is not JSON is output, not an event.
    fn events(agent: AgentKind, text: &str) -> Vec<Value> {
        let mut parser = Parser::new(agent);
        text.lines()
            .filter(|l| l.starts_with('{'))
            .flat_map(|l| parser.parse(&serde_json::from_str(l).unwrap()))
            .map(|e| serde_json::to_value(e).unwrap())
            .collect()
    }

    #[test]
    fn streams_parse_as_the_typescript_parses_them() {
        let mut seen = 0;
        for file in std::fs::read_dir(fixture("streams")).unwrap() {
            let path = file.unwrap().path();
            let Some(name) = path.file_name().unwrap().to_str().unwrap().strip_suffix(".events.json") else {
                continue;
            };
            let golden = golden(&format!("streams/{name}.events.json"));
            let agent: AgentKind = serde_json::from_value(golden["agent"].clone()).unwrap();
            let stream = std::fs::read_to_string(fixture(&format!("streams/{name}.jsonl"))).unwrap();
            assert_eq!(Value::Array(events(agent, &stream)), golden["events"], "{name}");
            seen += 1;
        }
        // Three real turns, one of each CLI, and the hand-made ones.
        assert!(seen >= 10, "{seen} streams");
    }

    #[test]
    fn model_lists_match_the_typescript() {
        for case in golden("agy-models.json").as_array().unwrap() {
            let catalog = agy_models(case["stdout"].as_str().unwrap());
            assert_eq!(serde_json::to_value(catalog).unwrap(), case["catalog"]);
        }
    }

    #[test]
    fn the_command_lines_of_the_cli_programs_are_plain_names() {
        for agent in [AgentKind::Claude, AgentKind::Codex, AgentKind::Agy] {
            let cmd = build_command(&spec(agent, Permission::Read), |_| String::new());
            assert_eq!(cmd.bin, serde_json::to_value(agent).unwrap().as_str().unwrap());
        }
        assert_eq!(agy_models_command().args, ["models"]);
    }
}

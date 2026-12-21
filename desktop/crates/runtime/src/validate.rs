//! Reading what the app sends: the checks of server/validate.ts, with the same refusals and the same locale keys.

use fstack_agents::protocol::agent_name;
use fstack_agents::protocol::{RESERVED_NAMES, valid_name};
use fstack_core::{
    AgentConfig, AgentKind, BoardEdit, Locale, Params, Permission, RosterEntry, SharedVisibility, TaskStatus,
    WorkspaceConfig, translate,
};
use serde_json::Value;
use std::collections::HashSet;
use std::fmt;
use std::path::Path;

/// A refusal: the status the Bun server answers with, and the locale key (with what fills its `{name}`s) that says why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    pub status: u16,
    pub key: String,
    pub params: Option<Params>,
}

impl ApiError {
    pub fn new(status: u16, key: &str) -> Self {
        Self {
            status,
            key: key.into(),
            params: None,
        }
    }

    pub fn with(status: u16, key: &str, params: Params) -> Self {
        Self {
            status,
            key: key.into(),
            params: Some(params),
        }
    }

    /// An error of the app itself, not of what it was sent.
    pub fn server(err: impl fmt::Display) -> Self {
        Self::with(500, "err.app", params!("message" => err.to_string()))
    }

    pub fn message(&self, locale: Locale) -> String {
        translate(locale, &self.key, self.params.as_ref())
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message(Locale::En))
    }
}

impl std::error::Error for ApiError {}

impl From<fstack_api::InvalidProvider> for ApiError {
    fn from(e: fstack_api::InvalidProvider) -> Self {
        Self::with(400, e.key, e.params)
    }
}

impl From<fstack_folder::git::GitError> for ApiError {
    fn from(e: fstack_folder::git::GitError) -> Self {
        Self::with(409, e.key, e.params)
    }
}

fn field(name: &str) -> Params {
    params!("field" => name)
}

/// A string of at most `max` UTF-16 units.
pub fn str(v: &Value, name: &str, max: usize) -> Result<String, ApiError> {
    match v {
        Value::String(s) if s.encode_utf16().count() <= max => Ok(s.clone()),
        _ => Err(ApiError::with(400, "err.text", field(name))),
    }
}

/// `str(v ?? "", ...)`: a field that may be left out.
pub fn str_or_empty(v: &Value, name: &str, max: usize) -> Result<String, ApiError> {
    if v.is_null() {
        Ok(String::new())
    } else {
        str(v, name, max)
    }
}

/// The default `str` limit.
pub const TEXT_MAX: usize = 20_000;

fn whole(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| n.fract() == 0.0)
}

pub fn agent_config(v: &Value, name: &str) -> Result<AgentConfig, ApiError> {
    let agent = v["agent"].as_str().and_then(crate::state::agent_kind);
    let Some(agent) = agent else {
        return Err(ApiError::with(400, "err.agent", field(name)));
    };
    Ok(AgentConfig {
        agent,
        model: str_or_empty(&v["model"], &format!("{name}.model"), 200)?.trim().into(),
        effort: str_or_empty(&v["effort"], &format!("{name}.effort"), 40)?.trim().into(),
    })
}

pub fn parse_config(body: &Value) -> Result<WorkspaceConfig, ApiError> {
    let name = str(&body["name"], "name", 120)?.trim().to_string();
    if name.is_empty() {
        return Err(ApiError::new(400, "err.name"));
    }
    let cwd = str(&body["cwd"], "cwd", 1000)?.trim().to_string();
    if !Path::new(&cwd).is_dir() {
        return Err(ApiError::with(400, "err.folder", params!("path" => cwd)));
    }
    let permission: Permission =
        serde_json::from_value(body["permission"].clone()).map_err(|_| ApiError::new(400, "err.permission"))?;
    let Some(list) = body["roster"].as_array() else {
        return Err(ApiError::with(400, "err.list", field("roster")));
    };
    let mut roster: Vec<RosterEntry> = vec![];
    for (i, r) in list.iter().enumerate() {
        let rname = str(&r["name"], &format!("roster[{i}].name"), 32)?.trim().to_lowercase();
        if !valid_name(&rname) || RESERVED_NAMES.contains(&rname.as_str()) {
            return Err(ApiError::with(400, "err.nick", params!("name" => rname)));
        }
        let shared: SharedVisibility = serde_json::from_value(if r["shared"].is_null() {
            "".into()
        } else {
            r["shared"].clone()
        })
        .map_err(|_| ApiError::with(400, "err.shared", field(&format!("roster[{i}].shared"))))?;
        let AgentConfig { agent, model, effort } = agent_config(r, &format!("roster[{i}]"))?;
        roster.push(RosterEntry {
            name: rname,
            agent,
            model,
            effort,
            shared,
        });
    }
    if roster.iter().map(|r| &r.name).collect::<HashSet<_>>().len() != roster.len() {
        return Err(ApiError::new(400, "err.dupNick"));
    }
    let orchestrator = agent_config(&body["orchestrator"], "orchestrator")?;
    let fallbacks = match body["fallbacks"].as_array() {
        Some(list) => list
            .iter()
            .enumerate()
            .map(|(i, f)| agent_config(f, &format!("fallbacks[{i}]")))
            .collect::<Result<_, _>>()?,
        None => vec![],
    };
    // Older clients send no list: every CLI, as before.
    let agents: Vec<AgentKind> = match body.get("agents") {
        None => AgentKind::ALL.to_vec(),
        Some(Value::Array(list)) => AgentKind::ALL
            .into_iter()
            .filter(|a| list.iter().any(|x| x.as_str() == Some(agent_name(*a))))
            .collect(),
        Some(_) => vec![],
    };
    for a in std::iter::once(&orchestrator)
        .chain(&fallbacks)
        .map(|c| c.agent)
        .chain(roster.iter().map(|r| r.agent))
    {
        if !agents.contains(&a) {
            return Err(ApiError::with(400, "err.agentOff", params!("agent" => agent_name(a))));
        }
    }
    Ok(WorkspaceConfig {
        name,
        cwd,
        permission,
        allow: allow_list(&body["allow"])?,
        instructions: str_or_empty(&body["instructions"], "instructions", TEXT_MAX)?,
        orchestrator,
        fallbacks,
        roster,
        agents,
        budget: budget(&body["budget"])?,
        max_workers: max_workers(body.get("maxWorkers"))?,
        review: body["review"] == true,
    })
}

/// Command prefixes: plain words only, since each goes inside a CLI's own rule syntax, e.g. `Bash(npm test:*)`.
pub fn allow_list(v: &Value) -> Result<Vec<String>, ApiError> {
    let bad = || ApiError::with(400, "err.list", field("allow"));
    let list = match v {
        Value::Null => return Ok(vec![]),
        Value::Array(list) if list.len() <= 100 => list,
        _ => return Err(bad()),
    };
    let mut found: Vec<String> = vec![];
    for (i, x) in list.iter().enumerate() {
        let p = str(x, &format!("allow[{i}]"), 200)?
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if !p.is_empty() {
            found.push(p);
        }
    }
    if let Some(bad) = found
        .iter()
        .find(|p| p.contains(['(', ')', '*', ';', '&', '|', '<', '>', '`', '$', '"', '\'', '\\']))
    {
        return Err(ApiError::with(400, "err.allow", params!("command" => bad.as_str())));
    }
    let mut seen = HashSet::new();
    found.retain(|p| seen.insert(p.clone()));
    Ok(found)
}

pub fn max_workers(v: Option<&Value>) -> Result<u32, ApiError> {
    match v {
        None => Ok(6),
        Some(v) => whole(v)
            .filter(|n| (0.0..=50.0).contains(n))
            .map(|n| n as u32)
            .ok_or_else(|| ApiError::new(400, "err.maxWorkers")),
    }
}

pub fn budget(v: &Value) -> Result<u64, ApiError> {
    match v {
        Value::Null => Ok(0),
        Value::String(s) if s.is_empty() => Ok(0),
        v => whole(v)
            .filter(|n| (0.0..=1e12).contains(n))
            .map(|n| n as u64)
            .ok_or_else(|| ApiError::new(400, "err.budget")),
    }
}

pub fn parse_board_edit(b: &Value) -> Result<BoardEdit, ApiError> {
    let id = || {
        whole(&b["id"])
            .map(|n| n as u64)
            .ok_or_else(|| ApiError::with(400, "err.text", field("id")))
    };
    match b["op"].as_str() {
        Some("goal") => Ok(BoardEdit::Goal {
            goal: str(&b["goal"], "goal", 500)?,
        }),
        Some("remove") => Ok(BoardEdit::Remove { id: id()? }),
        Some("status") => {
            let status: TaskStatus = serde_json::from_value(b["status"].clone())
                .map_err(|_| ApiError::with(400, "err.text", field("status")))?;
            Ok(BoardEdit::Status { id: id()?, status })
        }
        Some("add") => {
            let title = str(&b["title"], "title", 300)?.trim().to_string();
            if title.is_empty() {
                return Err(ApiError::new(400, "err.emptyMessage"));
            }
            let owner = str_or_empty(&b["owner"], "owner", 32)?.to_lowercase();
            if !owner.is_empty() && (!valid_name(&owner) || owner == "user" || owner == "app") {
                return Err(ApiError::with(400, "err.nick", params!("name" => owner)));
            }
            Ok(BoardEdit::Add { title, owner })
        }
        _ => Err(ApiError::with(400, "err.text", field("op"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn config(extra: Value) -> Value {
        let mut base = json!({
            "name": " Team ", "cwd": std::env::temp_dir(), "permission": "edit",
            "roster": [{ "name": "Api", "agent": "codex", "model": " m ", "effort": "" }],
            "orchestrator": { "agent": "claude", "model": "", "effort": "" },
        });
        base.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        base
    }

    fn key(r: Result<WorkspaceConfig, ApiError>) -> String {
        r.unwrap_err().key
    }

    #[test]
    fn reads_a_workspace_the_way_the_server_does() {
        let c = parse_config(&config(json!({}))).unwrap();
        assert_eq!(
            (c.name.as_str(), c.roster[0].name.as_str(), c.roster[0].model.as_str()),
            ("Team", "api", "m")
        );
        assert_eq!((c.max_workers, c.budget, c.review, c.agents.len()), (6, 0, false, 4));
        assert_eq!(c.roster[0].shared, SharedVisibility::Auto);
    }

    #[test]
    fn refuses_what_the_server_refuses() {
        assert_eq!(key(parse_config(&config(json!({ "name": "  " })))), "err.name");
        assert_eq!(
            key(parse_config(&config(json!({ "cwd": "/no/such/folder/here" })))),
            "err.folder"
        );
        assert_eq!(
            key(parse_config(&config(json!({ "permission": "root" })))),
            "err.permission"
        );
        assert_eq!(key(parse_config(&config(json!({ "roster": "x" })))), "err.list");
        let nick = json!([{ "name": "User", "agent": "codex" }]);
        assert_eq!(key(parse_config(&config(json!({ "roster": nick })))), "err.nick");
        let dup = json!([{ "name": "a", "agent": "codex" }, { "name": "A", "agent": "agy" }]);
        assert_eq!(key(parse_config(&config(json!({ "roster": dup })))), "err.dupNick");
        assert_eq!(
            key(parse_config(&config(json!({ "agents": ["claude"] })))),
            "err.agentOff"
        );
        assert_eq!(
            key(parse_config(&config(json!({ "maxWorkers": 51 })))),
            "err.maxWorkers"
        );
        // A key that is there with null is a value, not a missing one.
        assert_eq!(
            key(parse_config(&config(json!({ "maxWorkers": null })))),
            "err.maxWorkers"
        );
        assert_eq!(key(parse_config(&config(json!({ "agents": null })))), "err.agentOff");
        assert_eq!(key(parse_config(&config(json!({ "budget": 1.5 })))), "err.budget");
        assert_eq!(
            key(parse_config(&config(json!({ "allow": ["rm $HOME"] })))),
            "err.allow"
        );
        let shared = json!([{ "name": "a", "agent": "codex", "shared": "yes" }]);
        assert_eq!(key(parse_config(&config(json!({ "roster": shared })))), "err.shared");
        assert_eq!(parse_config(&config(json!({ "name": 3 }))).unwrap_err().status, 400);
    }

    #[test]
    fn cleans_the_allowed_commands() {
        assert_eq!(
            allow_list(&json!([" npm   test ", "npm test", ""])).unwrap(),
            ["npm test"]
        );
        assert_eq!(allow_list(&Value::Null).unwrap(), Vec::<String>::new());
        assert!(allow_list(&json!("npm")).is_err());
    }

    #[test]
    fn a_command_with_a_character_that_could_widen_its_rule_is_refused() {
        for c in ['(', ')', '*', ';', '&', '|', '<', '>', '`', '$', '"', '\'', '\\'] {
            let line = format!("npm test{c}x");
            let err = allow_list(&json!([line])).unwrap_err();
            assert_eq!(err.key, "err.allow", "{c:?}");
        }
        // Brackets and braces are not refused: only the characters the CLIs' own rule syntax reads.
        assert_eq!(
            allow_list(&json!(["ls [a]", "echo {x}"])).unwrap(),
            ["ls [a]", "echo {x}"]
        );
    }

    #[test]
    fn reads_board_edits() {
        assert_eq!(
            parse_board_edit(&json!({ "op": "goal", "goal": "x" })).unwrap(),
            BoardEdit::Goal { goal: "x".into() }
        );
        let add = parse_board_edit(&json!({ "op": "add", "title": " T ", "owner": "API" })).unwrap();
        assert_eq!(
            add,
            BoardEdit::Add {
                title: "T".into(),
                owner: "api".into()
            }
        );
        assert_eq!(
            parse_board_edit(&json!({ "op": "add", "title": "T", "owner": "user" }))
                .unwrap_err()
                .key,
            "err.nick"
        );
        assert_eq!(
            parse_board_edit(&json!({ "op": "status", "id": 1, "status": "bogus" }))
                .unwrap_err()
                .key,
            "err.text"
        );
        assert_eq!(
            parse_board_edit(&json!({ "op": "remove", "id": 1.5 })).unwrap_err().key,
            "err.text"
        );
        assert_eq!(parse_board_edit(&json!({ "op": "nope" })).unwrap_err().key, "err.text");
    }

    #[test]
    fn says_why_in_the_users_language() {
        let e = ApiError::with(400, "err.agent", field("orchestrator"));
        assert!(e.message(Locale::En).contains("orchestrator"));
        assert_ne!(e.message(Locale::Th), e.message(Locale::En));
    }
}

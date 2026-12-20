//! Everything the UI asks of the rest of fstack: one function per action, the Rust form of `client/src/lib/api.ts`.
//!
//! The views call nothing else, so where the data comes from can change without touching them.

use fstack_agents::protocol::{RESERVED_NAMES, valid_name};
use fstack_core::{
    AgentCatalog, AgentConfig, AgentKind, Catalog, FolderList, Locale, Param, Params, Provider, ProviderInput,
    SavedWorkspace, SessionRecord, SessionStatus, SharedContext, SkillInfo, Usage, Workspace, WorkspaceConfig,
    load_workspace, save_workspace, translate, workspace_file, workspaces_dir,
};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Where the app keeps what it reads and writes.
#[derive(Clone, Debug)]
pub struct Env {
    pub data: PathBuf,
    /// The user's home folder: the CLIs' model lists and skills are in it.
    pub home: PathBuf,
    /// Whether to run `agy models` for the model list (it asks the network).
    pub run_agy: bool,
}

impl Env {
    pub fn new(data: PathBuf) -> Self {
        Env {
            data,
            home: home(),
            run_agy: true,
        }
    }
}

/// A refusal: a message key and its values (what the page shows is the server's text in the page's language), or text
/// the system gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub key: String,
    pub params: Params,
    pub raw: Option<String>,
}

impl Failure {
    fn new(key: &str, params: &[(&str, &str)]) -> Self {
        Failure {
            key: key.to_owned(),
            params: params.iter().map(|(k, v)| ((*k).to_owned(), Param::from(*v))).collect(),
            raw: None,
        }
    }

    pub fn text(&self, locale: Locale) -> String {
        match &self.raw {
            Some(raw) => raw.clone(),
            None => translate(locale, &self.key, Some(&self.params)),
        }
    }

    fn io(err: std::io::Error) -> Self {
        Failure {
            key: String::new(),
            params: Params::new(),
            raw: Some(err.to_string()),
        }
    }
}

/// Every workspace in the data folder, newest first.
pub fn workspaces(data: &Path) -> Vec<Workspace> {
    let Ok(entries) = std::fs::read_dir(workspaces_dir(data)) else {
        return Vec::new();
    };
    let mut found: Vec<Workspace> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .filter_map(|path| load_workspace(&path).ok().map(|saved| saved.workspace))
        .collect();
    found.sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| a.id.cmp(&b.id)));
    found
}

fn text_field(value: &str, field: &str, max: usize) -> Result<(), Failure> {
    if value.encode_utf16().count() > max {
        Err(Failure::new("err.text", &[("field", field)]))
    } else {
        Ok(())
    }
}

fn agent_config(config: &AgentConfig, field: &str) -> Result<AgentConfig, Failure> {
    text_field(&config.model, &format!("{field}.model"), 200)?;
    text_field(&config.effort, &format!("{field}.effort"), 40)?;
    Ok(AgentConfig {
        agent: config.agent,
        model: config.model.trim().to_owned(),
        effort: config.effort.trim().to_owned(),
    })
}

/// `parseConfig` of server/validate.ts, for what the form can send.
// shortcut: until Phase 5's runtime API lands; the runtime owns this check then.
pub fn parse_config(config: &WorkspaceConfig) -> Result<WorkspaceConfig, Failure> {
    text_field(&config.name, "name", 120)?;
    let name = config.name.trim().to_owned();
    if name.is_empty() {
        return Err(Failure::new("err.name", &[]));
    }
    text_field(&config.cwd, "cwd", 1000)?;
    let cwd = config.cwd.trim().to_owned();
    if !Path::new(&cwd).is_dir() {
        return Err(Failure::new("err.folder", &[("path", &cwd)]));
    }
    let mut roster = Vec::new();
    for (i, member) in config.roster.iter().enumerate() {
        text_field(&member.name, &format!("roster[{i}].name"), 32)?;
        let nick = member.name.trim().to_lowercase();
        if !valid_name(&nick) || RESERVED_NAMES.contains(&nick.as_str()) {
            return Err(Failure::new("err.nick", &[("name", &nick)]));
        }
        let agent = agent_config(
            &AgentConfig {
                agent: member.agent,
                model: member.model.clone(),
                effort: member.effort.clone(),
            },
            &format!("roster[{i}]"),
        )?;
        roster.push(fstack_core::RosterEntry {
            name: nick,
            agent: agent.agent,
            model: agent.model,
            effort: agent.effort,
            shared: member.shared,
        });
    }
    if roster
        .iter()
        .enumerate()
        .any(|(i, r)| roster[..i].iter().any(|x| x.name == r.name))
    {
        return Err(Failure::new("err.dupNick", &[]));
    }
    let orchestrator = agent_config(&config.orchestrator, "orchestrator")?;
    let fallbacks = config
        .fallbacks
        .iter()
        .enumerate()
        .map(|(i, f)| agent_config(f, &format!("fallbacks[{i}]")))
        .collect::<Result<Vec<_>, _>>()?;
    let agents: Vec<AgentKind> = AgentKind::ALL
        .into_iter()
        .filter(|a| config.agents.contains(a))
        .collect();
    let used = std::iter::once(orchestrator.agent)
        .chain(fallbacks.iter().map(|f| f.agent))
        .chain(roster.iter().map(|r| r.agent));
    for agent in used {
        if !agents.contains(&agent) {
            return Err(Failure::new("err.agentOff", &[("agent", crate::ui::agent_name(agent))]));
        }
    }
    Ok(WorkspaceConfig {
        name,
        cwd,
        permission: config.permission,
        allow: allow_list(&config.allow)?,
        instructions: {
            text_field(&config.instructions, "instructions", 20_000)?;
            config.instructions.clone()
        },
        orchestrator,
        fallbacks,
        roster,
        agents,
        budget: if config.budget > 1_000_000_000_000 {
            return Err(Failure::new("err.budget", &[]));
        } else {
            config.budget
        },
        max_workers: if config.max_workers > 50 {
            return Err(Failure::new("err.maxWorkers", &[]));
        } else {
            config.max_workers
        },
        review: config.review,
    })
}

/// `allowList`: command prefixes, plain words only, since each goes inside a CLI's own rule syntax.
fn allow_list(list: &[String]) -> Result<Vec<String>, Failure> {
    if list.len() > 100 {
        return Err(Failure::new("err.list", &[("field", "allow")]));
    }
    let mut out: Vec<String> = Vec::new();
    for (i, item) in list.iter().enumerate() {
        text_field(item, &format!("allow[{i}]"), 200)?;
        let command = item.split_whitespace().collect::<Vec<_>>().join(" ");
        if command.is_empty() {
            continue;
        }
        if command.chars().any(|c| "()*;&|<>`$\"'\\".contains(c)) {
            return Err(Failure::new("err.allow", &[("command", &command)]));
        }
        if !out.contains(&command) {
            out.push(command);
        }
    }
    Ok(out)
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn orchestrator_session(config: &AgentConfig) -> SessionRecord {
    SessionRecord {
        name: "orchestrator".into(),
        role: fstack_core::Role::Orchestrator,
        agent: config.agent,
        model: config.model.clone(),
        effort: config.effort.clone(),
        cli_session_id: None,
        status: SessionStatus::Idle,
        inbox: Vec::new(),
        shared: true,
        fallback: 0,
        shared_rev: 0,
        protocol_strikes: 0,
        board_rev: 0,
        usage: Usage::default(),
        error: None,
        started_at: None,
        turn: None,
        briefed: None,
        team_seen: None,
        retry: None,
        rests: None,
        handoff: None,
        after: None,
    }
}

/// `createWorkspace` of the runtime: a workspace with an idle orchestrator and an empty history, saved at once.
// shortcut: until Phase 5's runtime API lands, this writes the file the runtime would.
pub fn create(data: &Path, config: &WorkspaceConfig) -> Result<Workspace, Failure> {
    let config = parse_config(config)?;
    let workspace = Workspace {
        id: uuid::Uuid::new_v4().to_string(),
        created_at: now(),
        config,
    };
    let saved = SavedWorkspace {
        sessions: vec![orchestrator_session(&workspace.config.orchestrator)],
        workspace: workspace.clone(),
        log: Vec::new(),
        paused: false,
        auto_turns: 0,
        shared: SharedContext::default(),
        board: Default::default(),
        turns: Vec::new(),
        review: None,
        baseline: None,
        owners: None,
        grace: 0,
        budget_warned: false,
        retired: Usage::default(),
    };
    save_workspace(data, &saved).map_err(Failure::io)?;
    Ok(workspace)
}

/// `updateWorkspace`: the settings change, the history stays.
// shortcut: until Phase 5's runtime API lands; the runtime also syncs the sessions to the new team.
pub fn update(data: &Path, id: &str, config: &WorkspaceConfig) -> Result<Workspace, Failure> {
    let config = parse_config(config)?;
    let mut saved = load_workspace(&workspace_file(data, id)).map_err(Failure::io)?;
    saved.workspace.config = config;
    if let Some(orchestrator) = saved.sessions.iter_mut().find(|s| s.name == "orchestrator") {
        let want = &saved.workspace.config.orchestrator;
        if (orchestrator.agent, &orchestrator.model, &orchestrator.effort) != (want.agent, &want.model, &want.effort) {
            *orchestrator = SessionRecord {
                usage: orchestrator.usage.clone(),
                ..orchestrator_session(want)
            };
        }
    }
    save_workspace(data, &saved).map_err(Failure::io)?;
    Ok(saved.workspace)
}

/// `deleteWorkspace`: the saved file goes.
// shortcut: until Phase 5's runtime API lands; the runtime also stops the workspace's sessions first.
pub fn delete(data: &Path, id: &str) -> Result<(), Failure> {
    std::fs::remove_file(workspace_file(data, id)).map_err(Failure::io)
}

/// The providers Settings lists.
pub fn providers(data: &Path) -> Result<Vec<Provider>, Failure> {
    fstack_api::list_providers(data).map_err(Failure::io)
}

fn provider_failure(err: fstack_api::InvalidProvider) -> Failure {
    Failure {
        key: err.key.to_owned(),
        params: err.params,
        raw: None,
    }
}

/// Adds the provider, or with `id` changes it. `body` is what the form sends, checked as the server checks it.
pub fn save_provider(data: &Path, id: Option<&str>, body: &Value) -> Result<Provider, Failure> {
    let input: ProviderInput = fstack_api::parse_provider(body).map_err(provider_failure)?;
    match id {
        None => fstack_api::add_provider(data, input).map_err(Failure::io),
        Some(id) => fstack_api::update_provider(data, id, input)
            .map_err(Failure::io)?
            .ok_or_else(|| Failure::new("err.noProvider", &[])),
    }
}

pub fn remove_provider(data: &Path, id: &str) -> Result<(), Failure> {
    fstack_api::delete_provider(data, id).map_err(Failure::io)?;
    Ok(())
}

/// Each CLI's models and efforts. `agy_list` is what `agy models` printed.
pub fn catalog(env: &Env, agy_list: &str) -> Catalog {
    let (data, home) = (&env.data, &env.home);
    let api: AgentCatalog = fstack_api::api_catalog(data).unwrap_or(AgentCatalog {
        models: Vec::new(),
        efforts: Vec::new(),
    });
    Catalog::from_iter([
        (AgentKind::Claude, fstack_agents::cli::claude_catalog()),
        (AgentKind::Codex, fstack_agents::cli::codex_catalog(home)),
        (AgentKind::Agy, fstack_agents::cli::agy_models(agy_list)),
        (AgentKind::Api, api),
    ])
}

/// `agy models`, which lists over the network: run it off the UI thread.
pub fn agy_models() -> String {
    let mut command = std::process::Command::new("agy");
    command
        .arg("models")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
    command
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// The user's home folder, where the CLIs keep what the catalog and the skills read.
pub fn home() -> PathBuf {
    dirs_home().unwrap_or_default()
}

fn dirs_home() -> Option<PathBuf> {
    // shortcut: the environment's variables, as the server's os.homedir reads them; use the platform call if a case shows up.
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

/// The bundled and learned skills, and where each is installed, for the workspace's folder.
pub fn skills(cwd: &Path, home: &Path) -> Vec<SkillInfo> {
    fstack_agents::skills::list_skills(cwd, home)
}

pub fn install_skill(cwd: &Path, home: &Path, name: &str, everywhere: bool) -> Result<(), Failure> {
    fstack_agents::skills::install_skill(cwd, home, name, everywhere)
        .map(|_| ())
        .map_err(Failure::io)
}

/// The subfolders of `dir`, or of the home folder when it is empty, for the folder picker.
pub fn folders(dir: &str) -> Result<FolderList, Failure> {
    fstack_folder::files::list_folders(dir).ok_or_else(|| Failure::new("err.folder", &[("path", dir)]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fstack_core::{Permission, SharedVisibility};

    fn config(cwd: &Path) -> WorkspaceConfig {
        WorkspaceConfig {
            name: "  Shop ".into(),
            cwd: cwd.to_string_lossy().into_owned(),
            permission: Permission::Edit,
            allow: vec!["npm   test".into(), "npm test".into(), " ".into()],
            instructions: String::new(),
            orchestrator: AgentConfig {
                agent: AgentKind::Claude,
                model: " sonnet ".into(),
                effort: String::new(),
            },
            fallbacks: Vec::new(),
            roster: Vec::new(),
            agents: vec![AgentKind::Claude],
            budget: 0,
            max_workers: 6,
            review: false,
        }
    }

    #[test]
    fn create_update_and_delete_round_trip_through_the_data_folder() {
        let data = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let made = create(data.path(), &config(folder.path())).unwrap();
        assert_eq!(
            (made.config.name.as_str(), made.config.orchestrator.model.as_str()),
            ("Shop", "sonnet")
        );
        assert_eq!(made.config.allow, ["npm test"]);
        assert_eq!(workspaces(data.path()), std::slice::from_ref(&made));

        let mut next = config(folder.path());
        next.name = "Store".into();
        let changed = update(data.path(), &made.id, &next).unwrap();
        assert_eq!(
            (changed.id.as_str(), changed.config.name.as_str()),
            (made.id.as_str(), "Store")
        );
        assert_eq!(changed.created_at, made.created_at);

        delete(data.path(), &made.id).unwrap();
        assert!(workspaces(data.path()).is_empty());
    }

    #[test]
    fn the_server_s_refusals_are_the_same_keys() {
        let folder = tempfile::tempdir().unwrap();
        let ok = config(folder.path());
        let key = |c: WorkspaceConfig| parse_config(&c).unwrap_err().key;

        assert_eq!(
            key(WorkspaceConfig {
                name: " ".into(),
                ..ok.clone()
            }),
            "err.name"
        );
        assert_eq!(
            key(WorkspaceConfig {
                cwd: "/nowhere/at/all".into(),
                ..ok.clone()
            }),
            "err.folder"
        );
        let member = |name: &str, agent| fstack_core::RosterEntry {
            name: name.into(),
            agent,
            model: String::new(),
            effort: String::new(),
            shared: SharedVisibility::Auto,
        };
        let roster = |names: &[&str]| WorkspaceConfig {
            roster: names.iter().map(|n| member(n, AgentKind::Claude)).collect(),
            ..ok.clone()
        };
        assert_eq!(key(roster(&["Bad Name"])), "err.nick");
        assert_eq!(key(roster(&["orchestrator"])), "err.nick");
        assert_eq!(key(roster(&["tester", "tester"])), "err.dupNick");
        let off = WorkspaceConfig {
            roster: vec![member("scribe", AgentKind::Codex)],
            ..ok.clone()
        };
        assert_eq!(key(off), "err.agentOff");
        assert_eq!(
            key(WorkspaceConfig {
                allow: vec!["rm -rf $(x)".into()],
                ..ok
            }),
            "err.allow"
        );
    }

    #[test]
    fn a_failure_reads_in_the_asked_language() {
        let failure = Failure::new("err.folder", &[("path", "Z:\\nope")]);
        assert!(failure.text(Locale::En).contains("Z:\\nope"));
        assert_ne!(failure.text(Locale::En), failure.text(Locale::Th));
    }
}

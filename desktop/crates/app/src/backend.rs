//! Everything the UI asks of the rest of fstack: one function per action, the Rust form of `client/src/lib/api.ts`.
//!
//! The views call nothing else, so where the data comes from can change without touching them. It is the runtime's:
//! every answer and every refusal is what the server of the page gives.

mod files;
pub use files::*;

use fstack_core::{
    AgentKind, BoardEdit, Catalog, CliCommand, FileDiff, FolderList, GitOp, GitOverview, Locale, Params, Provider,
    SkillInfo, StreamEvent, Workspace, WorkspaceChanges, WorkspaceConfig, translate,
};
use fstack_folder::{files::Listing, git::Shown};
use fstack_runtime::{ApiError, Options, Runtime};
use fstack_updater::{Applied, Info, Phase, UpdateError, Updater};
use serde_json::Value;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::mpsc::UnboundedReceiver;

/// Where an update check goes when it must find no release (the discard port, which nothing answers).
pub const NOWHERE: &str = "http://127.0.0.1:9/none";

/// What the app runs on: the runtime, and the user's home folder (the CLIs keep their skills in it).
#[derive(Clone)]
pub struct Env {
    pub runtime: Arc<Runtime>,
    pub home: PathBuf,
    /// The one updater of the app: its check is kept for an hour, and it says which step an update is on.
    pub updater: Arc<Updater>,
}

impl Env {
    /// Starts the runtime on the data folder. Hand it back to `shutdown` when the app closes.
    pub fn start(data: PathBuf) -> io::Result<Env> {
        Self::with(data, Options::default())
    }

    pub fn with(data: PathBuf, options: Options) -> io::Result<Env> {
        let home = options.home.clone().or_else(dirs::home_dir).unwrap_or_default();
        Ok(Env {
            runtime: Arc::new(Runtime::start(data, options)?),
            home,
            updater: Arc::new(Updater::new()),
        })
    }

    /// For a snapshot or a test: a stand-in `agy` that lists no models stands first on the path, so nothing asks the network
    /// and the model lists are the same every time. Only its folders are searched for a CLI, so a session never starts one
    /// that is installed. `home` is where the CLIs' own lists and skills are looked for.
    pub fn offline(data: PathBuf, home: PathBuf) -> io::Result<Env> {
        let bin = data.join("offline");
        std::fs::create_dir_all(&bin)?;
        #[cfg(windows)]
        std::fs::write(bin.join("agy.cmd"), "@echo off\r\n")?;
        #[cfg(not(windows))]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::write(bin.join("agy"), "#!/bin/sh\n")?;
            std::fs::set_permissions(bin.join("agy"), std::fs::Permissions::from_mode(0o755))?;
        }
        let mut env = Self::with(
            data,
            Options {
                path: vec![bin],
                home: Some(home),
                isolated: true,
            },
        )?;
        // The update check asks a port nothing listens on: a test or a snapshot never reaches GitHub.
        env.updater = Arc::new(Updater::with(NOWHERE, fstack_updater::VERSION));
        Ok(env)
    }

    pub fn data(&self) -> &Path {
        self.runtime.data_dir()
    }
}

/// Ends the runtime: saves every workspace and stops the CLIs it started. A call that has not answered yet still holds
/// the runtime, and is not waited for.
pub fn shutdown(runtime: Arc<Runtime>) {
    runtime.shutdown();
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
    pub fn text(&self, locale: Locale) -> String {
        match &self.raw {
            Some(raw) => raw.clone(),
            None => translate(locale, &self.key, Some(&self.params)),
        }
    }

    fn io(err: io::Error) -> Self {
        Failure {
            key: String::new(),
            params: Params::new(),
            raw: Some(err.to_string()),
        }
    }
}

impl From<ApiError> for Failure {
    fn from(err: ApiError) -> Self {
        Failure {
            key: err.key,
            params: err.params.unwrap_or_default(),
            raw: None,
        }
    }
}

/// Every workspace, newest first.
pub fn workspaces(env: &Env) -> Vec<Workspace> {
    env.runtime.workspaces()
}

/// What the page's form posts: the config as the saved file has it.
fn body(config: &WorkspaceConfig) -> Value {
    serde_json::to_value(config).expect("a workspace config is JSON")
}

pub fn create(env: &Env, config: &WorkspaceConfig) -> Result<Workspace, Failure> {
    Ok(env.runtime.create(&body(config))?)
}

pub fn update(env: &Env, id: &str, config: &WorkspaceConfig) -> Result<Workspace, Failure> {
    Ok(env.runtime.update(id, &body(config))?)
}

/// Stops the workspace's sessions and removes it.
pub fn delete(env: &Env, id: &str) -> Result<(), Failure> {
    Ok(env.runtime.delete(id)?)
}

/// The providers Settings lists.
pub fn providers(env: &Env) -> Result<Vec<Provider>, Failure> {
    Ok(env.runtime.providers()?)
}

/// Adds the provider, or with `id` changes it. `body` is what the form sends, checked as the server checks it.
pub fn save_provider(env: &Env, id: Option<&str>, body: &Value) -> Result<Provider, Failure> {
    Ok(match id {
        None => env.runtime.add_provider(body)?,
        Some(id) => env.runtime.update_provider(id, body)?,
    })
}

pub fn remove_provider(env: &Env, id: &str) -> Result<(), Failure> {
    Ok(env.runtime.remove_provider(id)?)
}

/// Each CLI's models and efforts. The first call lists `agy`'s over the network, so wait for it off the UI thread.
pub async fn catalog(env: &Env) -> Catalog {
    env.runtime.catalog().await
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
pub fn folders(env: &Env, dir: &str) -> Result<FolderList, Failure> {
    Ok(env.runtime.folders(dir)?)
}

/// Makes the folder `name` in `dir` and gives its path.
pub fn make_folder(env: &Env, dir: &str, name: &str) -> Result<String, Failure> {
    Ok(env.runtime.make_folder(dir, name)?)
}

/// The workspace's events, the snapshot first. The channel closes when the workspace is deleted.
pub fn subscribe(env: &Env, id: &str) -> Result<UnboundedReceiver<StreamEvent>, Failure> {
    Ok(env.runtime.subscribe(id)?)
}

/// A message from the user to session `to`. `agent` is the CLI the user saw it on, and `bound` says a skill or plugin of
/// that CLI is named in it.
pub fn send(env: &Env, id: &str, to: &str, text: &str, agent: Option<AgentKind>, bound: bool) -> Result<(), Failure> {
    Ok(env.runtime.send(id, to, text, agent, bound)?)
}

/// Stops one session, or every session (and pauses the workspace) when `name` is `None`.
pub fn stop(env: &Env, id: &str, name: Option<&str>) -> Result<(), Failure> {
    Ok(env.runtime.stop(id, name)?)
}

pub fn resume(env: &Env, id: &str) -> Result<(), Failure> {
    Ok(env.runtime.resume(id)?)
}

pub fn remove_worker(env: &Env, id: &str, name: &str) -> Result<(), Failure> {
    Ok(env.runtime.remove_worker(id, name)?)
}

/// Moves the orchestrator back to its primary CLI.
pub fn use_primary(env: &Env, id: &str) -> Result<(), Failure> {
    Ok(env.runtime.use_primary(id)?)
}

pub fn edit_board(env: &Env, id: &str, edit: &BoardEdit) -> Result<(), Failure> {
    let body = serde_json::to_value(edit).expect("a board edit is JSON");
    Ok(env.runtime.edit_board(id, &body)?)
}

/// The files `git status` lists, with who changed each.
pub async fn changes(env: &Env, id: &str) -> Result<WorkspaceChanges, Failure> {
    Ok(env.runtime.changes(id).await?)
}

pub async fn diff(env: &Env, id: &str, path: &str) -> Result<FileDiff, Failure> {
    Ok(env.runtime.diff(id, path).await?)
}

/// "Mark all as seen": the baseline moves to now.
pub async fn reset_baseline(env: &Env, id: &str) -> Result<(), Failure> {
    Ok(env.runtime.reset_baseline(id).await?)
}

/// One folder of the workspace, `dir` relative to its root ("" for the root).
pub async fn tree(env: &Env, id: &str, dir: &str) -> Result<Listing, Failure> {
    Ok(env.runtime.tree(id, dir).await?)
}

pub async fn git(env: &Env, id: &str) -> Result<GitOverview, Failure> {
    Ok(env.runtime.git(id).await?)
}

/// A commit's or a stash's patch.
pub async fn git_show(env: &Env, id: &str, rev: &str) -> Result<Shown, Failure> {
    Ok(env.runtime.git_show(id, rev).await?)
}

/// One change to the repository. Git's own error is the failure's text.
pub async fn git_op(env: &Env, id: &str, op: &GitOp) -> Result<(), Failure> {
    let body = serde_json::to_value(op).expect("a git op is JSON");
    Ok(env.runtime.git_op(id, &body).await?)
}

pub fn set_shared(env: &Env, id: &str, text: &str) -> Result<(), Failure> {
    Ok(env.runtime.set_shared(id, text)?)
}

/// The commands, skills and plugins of `agent` in the workspace's folder, for the composer's menus.
pub fn commands(env: &Env, id: &str, agent: AgentKind) -> Result<Vec<CliCommand>, Failure> {
    Ok(env.runtime.commands(id, agent)?)
}

/// Saves a file for a message under the folder's `.fstack/attachments` and returns its full path. `data` is base64.
pub fn attach(env: &Env, id: &str, name: &str, data: &str) -> Result<String, Failure> {
    Ok(env.runtime.attach(id, name, data)?)
}

/// `/learn-my-flow`: session `to` drafts skills from what the user typed to agents.
pub async fn learn(env: &Env, id: &str, to: &str, focus: &str) -> Result<(), Failure> {
    Ok(env.runtime.learn(id, to, focus).await?)
}

/// `/interrogate`: the orchestrator has workers on other CLIs try to break the change.
pub async fn interrogate(env: &Env, id: &str, focus: &str) -> Result<(), Failure> {
    Ok(env.runtime.interrogate(id, focus).await?)
}

/// Approves or rejects the held batch. `false`: it was already decided.
pub async fn review(env: &Env, id: &str, review_id: u64, approve: bool, note: &str) -> Result<bool, Failure> {
    Ok(env.runtime.review(id, review_id, approve, note).await?)
}

/// The newest release, and whether this copy can update now (`GET /api/update`). It asks GitHub.
pub fn update_info(env: &Env, locale: Locale) -> Answer<Info> {
    let (updater, busy) = (env.updater.clone(), env.runtime.busy());
    Answer::blocking(move || updater.info(locale, busy))
}

/// Downloads the newest release and swaps it in beside the program (`POST /api/update`), refused while a turn runs.
pub fn update_apply(env: &Env) -> Answer<Result<Applied, UpdateError>> {
    let (updater, runtime) = (env.updater.clone(), env.runtime.clone());
    Answer::blocking(move || updater.apply(|| runtime.busy()))
}

/// The step the running update is on.
pub fn update_phase(env: &Env) -> Option<Phase> {
    env.updater.phase()
}

/// What a runtime call that waits (or a slow one, such as reading a file) will answer. It runs on a thread of its own, so
/// the UI never blocks and none of GPUI's tasks is woken by the runtime's threads (its test scheduler refuses that).
pub struct Answer<T>(std::sync::mpsc::Receiver<T>);

/// Calls that have not answered yet, which the snapshot tool waits out before it photographs a screen that reads on its own.
static IN_FLIGHT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn in_flight() -> usize {
    IN_FLIGHT.load(std::sync::atomic::Ordering::SeqCst)
}

impl<T: Send + 'static> Answer<T> {
    pub fn run(call: impl std::future::Future<Output = T> + Send + 'static) -> Answer<T> {
        let (tx, rx) = std::sync::mpsc::channel();
        IN_FLIGHT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        std::thread::spawn(move || {
            let waited = tokio::runtime::Builder::new_current_thread()
                .build()
                .map(|rt| rt.block_on(call));
            if let Ok(answer) = waited {
                // The view may be gone by now; nobody is left to read it.
                let _ = tx.send(answer);
            }
            IN_FLIGHT.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        });
        Answer(rx)
    }

    /// A call that blocks (the updater's downloads), on a thread of its own.
    pub fn blocking(call: impl FnOnce() -> T + Send + 'static) -> Answer<T> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(call());
        });
        Answer(rx)
    }

    /// The answer once it is there; `Err(Empty)` while it is not, `Err(Disconnected)` if the call died without one.
    pub fn poll(&self) -> Result<T, std::sync::mpsc::TryRecvError> {
        self.0.try_recv()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::SERVERS;
    use fstack_core::{AgentConfig, AgentKind, Permission, SharedVisibility};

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

    fn env(data: &tempfile::TempDir) -> Env {
        Env::offline(data.path().to_path_buf(), data.path().join("home")).unwrap()
    }

    #[test]
    fn create_update_and_delete_round_trip_through_the_runtime() {
        let data = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let env = env(&data);
        let made = create(&env, &config(folder.path())).unwrap();
        assert_eq!(
            (made.config.name.as_str(), made.config.orchestrator.model.as_str()),
            ("Shop", "sonnet")
        );
        assert_eq!(made.config.allow, ["npm test"]);
        assert_eq!(workspaces(&env), std::slice::from_ref(&made));

        let mut next = config(folder.path());
        next.name = "Store".into();
        let changed = update(&env, &made.id, &next).unwrap();
        assert_eq!(
            (changed.id.as_str(), changed.config.name.as_str()),
            (made.id.as_str(), "Store")
        );
        assert_eq!(changed.created_at, made.created_at);

        delete(&env, &made.id).unwrap();
        assert!(workspaces(&env).is_empty());
        let _alone = SERVERS.blocking_write();
        shutdown(env.runtime);
    }

    /// A model list or a push can take minutes: quitting meanwhile saves the last changes all the same.
    #[test]
    fn quitting_while_a_call_still_waits_saves_and_stops_the_runtime() {
        let data = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let env = env(&data);
        let made = create(&env, &config(folder.path())).unwrap();
        let waiting = env.runtime.clone();
        set_shared(&env, &made.id, "written just before the end").unwrap();
        let _alone = SERVERS.blocking_write();
        shutdown(env.runtime);
        let saved = std::fs::read_to_string(fstack_core::workspace_file(data.path(), &made.id)).unwrap();
        assert!(saved.contains("written just before the end"));
        drop(waiting);
    }

    #[test]
    fn the_server_s_refusals_are_the_same_keys() {
        let data = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let env = env(&data);
        let ok = config(folder.path());
        let key = |c: WorkspaceConfig| create(&env, &c).unwrap_err().key;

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
        assert!(workspaces(&env).is_empty());
        let _alone = SERVERS.blocking_write();
        shutdown(env.runtime);
    }

    #[test]
    fn a_failure_reads_in_the_asked_language() {
        let failure = Failure {
            key: "err.folder".into(),
            params: [("path".to_owned(), fstack_core::Param::from("Z:\\nope"))]
                .into_iter()
                .collect(),
            raw: None,
        };
        assert!(failure.text(Locale::En).contains("Z:\\nope"));
        assert_ne!(failure.text(Locale::En), failure.text(Locale::Th));
    }

    #[test]
    fn an_api_error_keeps_its_key_and_values() {
        let data = tempfile::tempdir().unwrap();
        let env = env(&data);
        let failure = Failure::from(env.runtime.delete("nope").unwrap_err());
        assert_eq!(failure.key, "err.noWorkspace");
        let _alone = SERVERS.blocking_write();
        shutdown(env.runtime);
    }
}

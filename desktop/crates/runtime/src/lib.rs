//! Workspaces, sessions, routing, turns, the board, review and checks (server/runtime/ today), and the one small API
//! the app calls where the page called `client/src/lib/api.ts`. Nothing here knows the UI.
//!
//! # The API
//!
//! [`Runtime::start`] loads the workspaces saved in the data folder, writes the `fgraph` command the sessions run, and
//! starts the hang watch (every 15 s). The runtime owns a tokio runtime of its own: the async methods may be awaited from
//! any executor, the others take a brief lock and return at once. Every route of `server/main.ts` has a method; where
//! the route parsed a body, the method takes the same `serde_json::Value` and checks it as `server/validate.ts` did, and
//! refuses with an [`ApiError`] (the HTTP status, and the locale key and parameters of the message: `message(locale)`
//! translates it). The update routes are the updater crate's; it asks [`Runtime::busy`] whether a turn is running.
//!
//! | route                                   | method                                                           |
//! |-----------------------------------------|------------------------------------------------------------------|
//! | `GET /catalog`                          | [`Runtime::catalog`]                                             |
//! | `GET /folders`                          | [`Runtime::folders`]                                             |
//! | `/providers`                            | [`Runtime::providers`], `add_provider`, `update_provider`, `remove_provider` |
//! | `GET/POST /workspaces`                  | [`Runtime::workspaces`], `create`                                |
//! | `PUT/DELETE /workspaces/:id`            | `update`, `delete`                                               |
//! | `GET /workspaces/:id/stream`            | [`Runtime::subscribe`]: a channel of [`StreamEvent`]s, the snapshot first |
//! | `GET /commands`, `POST /files`          | `commands`, `attach`                                             |
//! | `GET /changes`, `/diff`, `POST /baseline` | `changes`, `diff`, `reset_baseline`                            |
//! | `GET /tree`, `/file`, `PUT /file`       | `tree`, `file`, `save_file`                                      |
//! | `POST /complete`, `GET /graph`, `/raw`  | `complete`, `graph`, `symbols`, `raw`                            |
//! | `/git`, `/git/show`                     | `git`, `git_show`, `git_op`                                      |
//! | `POST /review`                          | `review`                                                         |
//! | `/skills`                               | `skills`, `install_skill`                                        |
//! | `PUT /shared`                           | `set_shared`                                                     |
//! | `POST /messages`                        | `send`                                                           |
//! | `POST /stop`, `/remove`, `/resume`      | `stop`, `remove_worker`, `resume`                                |
//! | `POST /learn`, `/interrogate`           | `learn`, `interrogate`                                           |
//! | `POST /board`, `/primary`               | `edit_board`, `use_primary`                                      |
//!
//! Besides: [`Runtime::check_health`] (the hang watch, with the clock it measures against, for tests) and
//! [`Runtime::shutdown`] (saves, stops every CLI with its processes, ends the language servers).
//!
//! Sessions run `claude`, `codex` and `agy` as found in [`Options::path`], then the PATH; the api agent runs as the
//! current executable with `api-turn`. `fgraph` is a command in `<data>/bin`: it runs `fgraph.exe` beside the app when
//! there is one (a console program, so a shell waits for it and reads what it prints), or else the app's own `fgraph`
//! subcommand.

#[macro_use]
pub mod state;
pub mod attach;
pub mod board;
pub mod checks;
pub mod failures;
pub mod health;
pub mod retry;
pub mod review;
pub mod routing;
pub mod spawn;
pub mod team;
pub mod turn;
pub mod validate;
pub mod watch;
pub mod workspaces;

#[cfg(test)]
mod testing;

pub use state::Options;
pub use validate::ApiError;

use fstack_agents::cli::AGY_ARG_LIMIT;
use fstack_agents::commands::list_commands;
use fstack_agents::skills::{install_skill, list_skills};
use fstack_core::{
    AgentKind, Catalog, CliCommand, FileDiff, FileView, FolderList, GitOp, GitOverview, GraphNode, Provider, SkillInfo,
    StreamEvent, Suggestions, Workspace, WorkspaceChanges, load_workspace, workspace_file, workspaces_dir,
};
use fstack_folder::files::{Image, Listing, WriteError};
use fstack_folder::git::Shown;
use fstack_folder::symbols::CodeMap;
use routing::wake_retry;
use serde_json::Value;
use state::{Shared, Ws, blank, now_ms};
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;
use validate::{parse_board_edit, parse_config, str};

/// The runtime of the team: every workspace, its sessions and the CLIs they run.
pub struct Runtime {
    shared: Arc<Shared>,
    /// Why each workspace file that could not be read was left out: its path and the error.
    pub unread: Vec<String>,
    // Held so the threads the async methods run on live as long as the runtime does.
    tokio: std::sync::Mutex<Option<tokio::runtime::Runtime>>,
}

type Reply<T> = Result<T, ApiError>;

fn missing(key: &str, field: &str, value: &str) -> ApiError {
    let mut p = fstack_core::Params::new();
    p.insert(field.into(), fstack_core::Param::from(value));
    ApiError::with(404, key, p)
}

/// Refuses a string longer than `max` UTF-16 units, as `str` does for a body's field.
fn limited(text: &str, field: &str, max: usize) -> Reply<String> {
    str(&Value::String(text.into()), field, max)
}

impl Runtime {
    /// Loads the workspaces saved in `data`, and starts what runs beside them.
    pub fn start(data: impl Into<PathBuf>, options: Options) -> io::Result<Runtime> {
        let data = data.into();
        std::fs::create_dir_all(workspaces_dir(&data))?;
        let tokio = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("fstack-runtime")
            .enable_all()
            .build()?;
        let shared = Shared::new(data.clone(), options, tokio.handle().clone());
        let mut unread = vec![];
        for file in std::fs::read_dir(workspaces_dir(&data))?.flatten().map(|e| e.path()) {
            if file.extension().is_some_and(|e| e == "json") {
                match load_workspace(&file) {
                    Ok(saved) => {
                        load(&shared, saved);
                    }
                    Err(err) => unread.push(err.to_string()),
                }
            }
        }
        spawn::write_shims(&data, &std::env::current_exe()?)?;
        let watch = shared.clone();
        tokio.spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(15));
            tick.tick().await;
            loop {
                tick.tick().await;
                health::check_health(&watch, now_ms()).await;
            }
        });
        // The model lists take a moment: start them now, so the first workspace does not wait for them.
        let warm = shared.clone();
        tokio.spawn(async move {
            spawn::get_catalog(&warm).await;
        });
        Ok(Runtime {
            shared,
            unread,
            tokio: Some(tokio).into(),
        })
    }

    pub fn data_dir(&self) -> &Path {
        &self.shared.data
    }

    /// Runs `f` on the runtime's own threads, whatever executor awaits this.
    async fn on<T: Send + 'static>(&self, f: impl Future<Output = T> + Send + 'static) -> T {
        match self.shared.handle.spawn(f).await {
            Ok(v) => v,
            Err(e) => match e.try_into_panic() {
                Ok(panic) => std::panic::resume_unwind(panic),
                // Cancelled: the runtime is closing, and nobody is left to read an answer.
                Err(_) => std::future::pending().await,
            },
        }
    }

    fn ws(&self, id: &str) -> Reply<Arc<Ws>> {
        let found = self
            .shared
            .workspaces
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(id)
            .cloned();
        found.ok_or_else(|| ApiError::new(404, "err.noWorkspace"))
    }

    /// The folder of workspace `id`.
    fn cwd(&self, id: &str) -> Reply<(Arc<Ws>, PathBuf)> {
        let ws = self.ws(id)?;
        let cwd = PathBuf::from(ws.lock().cwd());
        Ok((ws, cwd))
    }

    pub async fn catalog(&self) -> Catalog {
        let shared = self.shared.clone();
        self.on(async move { spawn::get_catalog(&shared).await }).await
    }

    pub fn folders(&self, path: &str) -> Reply<FolderList> {
        fstack_folder::files::list_folders(path)
            .ok_or_else(|| ApiError::with(400, "err.folder", params!("path" => path)))
    }

    /// Makes a folder in `dir`, for a new project, and gives its path.
    pub fn make_folder(&self, dir: &str, name: &str) -> Reply<String> {
        use fstack_folder::files::MakeError;
        fstack_folder::files::make_folder(dir, name).map_err(|err| match err {
            MakeError::Name => ApiError::new(400, "err.folderName"),
            MakeError::Exists => ApiError::with(400, "err.folderExists", params!("name" => name.trim())),
            MakeError::Io(err) => ApiError::server(err),
        })
    }

    pub fn providers(&self) -> Reply<Vec<Provider>> {
        fstack_api::list_providers(&self.shared.data).map_err(ApiError::server)
    }

    pub fn add_provider(&self, body: &Value) -> Reply<Provider> {
        let input = fstack_api::parse_provider(body)?;
        fstack_api::add_provider(&self.shared.data, input).map_err(ApiError::server)
    }

    pub fn update_provider(&self, id: &str, body: &Value) -> Reply<Provider> {
        let input = fstack_api::parse_provider(body)?;
        let found = fstack_api::update_provider(&self.shared.data, id, input).map_err(ApiError::server)?;
        found.ok_or_else(|| ApiError::new(404, "err.notFound"))
    }

    pub fn remove_provider(&self, id: &str) -> Reply<()> {
        match fstack_api::delete_provider(&self.shared.data, id).map_err(ApiError::server)? {
            true => Ok(()),
            false => Err(ApiError::new(404, "err.notFound")),
        }
    }

    /// Newest first.
    pub fn workspaces(&self) -> Vec<Workspace> {
        let all: Vec<Arc<Ws>> = self
            .shared
            .workspaces
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .cloned()
            .collect();
        let mut list: Vec<Workspace> = all.iter().map(|ws| ws.lock().saved.workspace.clone()).collect();
        list.sort_by_key(|w| std::cmp::Reverse(w.created_at));
        list
    }

    pub fn create(&self, body: &Value) -> Reply<Workspace> {
        let saved = blank(parse_config(body)?);
        let workspace = saved.workspace.clone();
        let ws = load(&self.shared, saved);
        ws.lock().save();
        Ok(workspace)
    }

    pub fn update(&self, id: &str, body: &Value) -> Reply<Workspace> {
        let ws = self.ws(id)?;
        let cfg = parse_config(body)?;
        let updated = workspaces::update_workspace(&mut ws.lock(), cfg);
        Ok(updated)
    }

    /// Stops every session and removes the workspace and its file.
    pub fn delete(&self, id: &str) -> Reply<()> {
        let ws = self.ws(id)?;
        {
            let mut rt = ws.lock();
            workspaces::stop(&mut rt, None, false);
            rt.save.close();
            workspaces::close(&mut rt);
        }
        self.shared
            .workspaces
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .shift_remove(id);
        match std::fs::remove_file(workspace_file(&self.shared.data, id)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(ApiError::server(e)),
            _ => Ok(()),
        }
    }

    /// The workspace's events from now on, as the page's stream gets them: the snapshot first, nothing missed after it.
    pub fn subscribe(&self, id: &str) -> Reply<UnboundedReceiver<StreamEvent>> {
        let ws = self.ws(id)?;
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let mut rt = ws.lock();
        let state = Box::new(rt.snapshot());
        // Under the lock: an event cannot land between the snapshot and the listener.
        let _ = tx.send(StreamEvent::Snapshot { state });
        rt.listeners.push(tx);
        Ok(rx)
    }

    pub fn commands(&self, id: &str, agent: AgentKind) -> Reply<Vec<CliCommand>> {
        let (_, cwd) = self.cwd(id)?;
        let reported = self.shared.commands.lock().unwrap_or_else(|p| p.into_inner());
        Ok(list_commands(agent, &cwd, &self.shared.home(), &reported))
    }

    /// Writes an attached file (`data` is base64) into the folder and returns the path to name in the message.
    pub fn attach(&self, id: &str, name: &str, data: &str) -> Reply<String> {
        let (_, cwd) = self.cwd(id)?;
        let name = limited(name, "name", 500)?;
        attach::save_attachment(&cwd, &name, data)
    }

    pub async fn changes(&self, id: &str) -> Reply<WorkspaceChanges> {
        let ws = self.ws(id)?;
        self.on(async move { review::changes(&ws).await })
            .await
            .map_err(ApiError::server)
    }

    pub async fn diff(&self, id: &str, path: &str) -> Reply<FileDiff> {
        let ws = self.ws(id)?;
        let file = path.to_string();
        let diff = self
            .on(async move { review::diff_of(&ws, &file).await })
            .await
            .map_err(ApiError::server)?;
        diff.ok_or_else(|| missing("err.noFile", "path", path))
    }

    pub async fn reset_baseline(&self, id: &str) -> Reply<()> {
        let ws = self.ws(id)?;
        self.on(async move { review::reset_baseline(&ws).await })
            .await
            .map_err(ApiError::server)
    }

    pub async fn tree(&self, id: &str, dir: &str) -> Reply<Listing> {
        let (_, cwd) = self.cwd(id)?;
        let rel = dir.to_string();
        let list = self
            .on(async move { fstack_folder::files::list_dir(&cwd, &rel).await })
            .await;
        list.ok_or_else(|| missing("err.noFile", "path", dir))
    }

    pub fn file(&self, id: &str, path: &str) -> Reply<FileView> {
        let (_, cwd) = self.cwd(id)?;
        fstack_folder::files::read_view(&cwd, path).ok_or_else(|| missing("err.noFile", "path", path))
    }

    /// `mtime`: the file's time when the edits began; a file that changed or went since is not written (409).
    pub fn save_file(&self, id: &str, path: &str, text: &str, mtime: Option<f64>) -> Reply<FileView> {
        let (_, cwd) = self.cwd(id)?;
        let path = limited(path, "path", 4000)?;
        let text = limited(text, "text", 3_000_000)?;
        let view = match fstack_folder::files::write_text(&cwd, &path, &text, mtime) {
            Ok(view) => view,
            Err(WriteError::Changed) => return Err(missing("err.fileChanged", "path", &path).status(409)),
            Err(WriteError::Gone) => return Err(missing("err.fileGone", "path", &path).status(409)),
            Err(WriteError::Refused) => return Err(missing("err.noEdit", "path", &path)),
        };
        // The code graph follows lines the edit moved. One that cannot be written stays as it is; the file is saved.
        let _ = fstack_folder::graph::load_graph(&cwd, true);
        Ok(view)
    }

    pub async fn complete(
        &self,
        id: &str,
        path: &str,
        text: &str,
        line: usize,
        character: usize,
    ) -> Reply<Option<Suggestions>> {
        let (_, cwd) = self.cwd(id)?;
        let (file, text) = (limited(path, "path", 4000)?, limited(text, "text", 3_000_000)?);
        Ok(self
            .on(async move { fstack_folder::lsp::complete(&cwd, &file, &text, line, character).await })
            .await)
    }

    pub async fn graph(&self, id: &str) -> Reply<Vec<GraphNode>> {
        let (_, cwd) = self.cwd(id)?;
        let read = self
            .on(async move { tokio::task::spawn_blocking(move || fstack_folder::graph::load_graph(&cwd, false)).await })
            .await;
        read.map_err(ApiError::server)?.map_err(ApiError::server)
    }

    /// The symbols of the workspace's code, read from its files.
    pub async fn symbols(&self, id: &str) -> Reply<CodeMap> {
        let (_, cwd) = self.cwd(id)?;
        let read = self
            .on(async move { tokio::task::spawn_blocking(move || fstack_folder::symbols::read(&cwd)).await })
            .await;
        read.map_err(ApiError::server)
    }

    /// An image of the folder, for the preview.
    pub fn raw(&self, id: &str, path: &str) -> Reply<Image> {
        let (_, cwd) = self.cwd(id)?;
        fstack_folder::files::read_image(&cwd, path).ok_or_else(|| missing("err.noFile", "path", path))
    }

    pub async fn git(&self, id: &str) -> Reply<GitOverview> {
        let (_, cwd) = self.cwd(id)?;
        Ok(self.on(async move { fstack_folder::git::overview(&cwd).await }).await)
    }

    pub async fn git_show(&self, id: &str, r#ref: &str) -> Reply<Shown> {
        let (_, cwd) = self.cwd(id)?;
        let r#ref = r#ref.to_string();
        Ok(self
            .on(async move { fstack_folder::git::show(&cwd, &r#ref).await })
            .await?)
    }

    /// `body` is the op as the page sent it; an op that changes branches is refused while a session runs (409).
    pub async fn git_op(&self, id: &str, body: &Value) -> Reply<()> {
        let (ws, cwd) = self.cwd(id)?;
        let op: GitOp = fstack_folder::git::parse_op(body)?;
        let busy = ws
            .lock()
            .saved
            .sessions
            .iter()
            .any(|s| s.status == fstack_core::SessionStatus::Running);
        Ok(self
            .on(async move { fstack_folder::git::run_op(&cwd, &op, busy).await })
            .await?)
    }

    /// Approves or rejects the batch held for review. False: it was already decided, or the card was old.
    pub async fn review(&self, id: &str, review_id: u64, approve: bool, note: &str) -> Reply<bool> {
        let ws = self.ws(id)?;
        let note = limited(note, "note", 5000)?.trim().to_string();
        // Approval checks models and efforts against the catalog: wait for it after a restart instead of skipping them.
        if approve {
            self.catalog().await;
        }
        let done = review::decide_review(&mut ws.lock(), review_id, approve, &note);
        Ok(done)
    }

    pub fn skills(&self, id: &str) -> Reply<Vec<SkillInfo>> {
        let (_, cwd) = self.cwd(id)?;
        Ok(list_skills(&cwd, &self.shared.home()))
    }

    pub fn install_skill(&self, id: &str, name: &str, everywhere: bool) -> Reply<SkillInfo> {
        let (ws, cwd) = self.cwd(id)?;
        let name = limited(name, "name", 64)?;
        let done = install_skill(&cwd, &self.shared.home(), &name, everywhere).map_err(ApiError::server)?;
        let done = done.ok_or_else(|| missing("err.noSkill", "name", &name))?;
        ws.lock().note(
            "note.skillInstalled",
            Some(params!("skill" => name, "paths" => done.paths.join(", "))),
            None,
        );
        Ok(done.skill)
    }

    pub fn set_shared(&self, id: &str, text: &str) -> Reply<()> {
        let ws = self.ws(id)?;
        let text = limited(text, "text", 50_000)?;
        workspaces::set_shared(&mut ws.lock(), &text, "user");
        Ok(())
    }

    /// A message from the user to session `to`. `agent`: the CLI the user saw the session on; a slash command, or text
    /// `bound` to a skill or plugin of that CLI, is refused (409) when the session has moved to another one.
    pub fn send(&self, id: &str, to: &str, text: &str, agent: Option<AgentKind>, bound: bool) -> Reply<()> {
        use workspaces::Sent;
        let ws = self.ws(id)?;
        let text = limited(text, "text", 200_000)?.trim().to_string();
        if text.is_empty() {
            return Err(ApiError::new(400, "err.emptyMessage"));
        }
        let to = limited(to, "to", 32)?;
        let mut rt = ws.lock();
        match workspaces::send_user_message(&mut rt, &to, &text, agent, bound) {
            Sent::Ok => Ok(()),
            Sent::NoSession => Err(ApiError::with(400, "err.noSession", params!("name" => to))),
            Sent::AgentChanged => {
                let now = rt
                    .session(&to)
                    .map_or("", |s| fstack_agents::protocol::agent_name(s.agent));
                Err(ApiError::with(
                    409,
                    "err.agentChanged",
                    params!("name" => to.as_str(), "agent" => now),
                ))
            }
            Sent::SlashTooLong => Err(ApiError::with(
                400,
                "err.slashTooLong",
                params!("max" => AGY_ARG_LIMIT as u64),
            )),
        }
    }

    /// Stops one session, or all of them (and pauses the workspace) when `name` is left out.
    pub fn stop(&self, id: &str, name: Option<&str>) -> Reply<()> {
        let ws = self.ws(id)?;
        let name = name.map(|n| limited(n, "name", 32)).transpose()?;
        workspaces::stop(&mut ws.lock(), name.as_deref(), false);
        Ok(())
    }

    pub fn remove_worker(&self, id: &str, name: &str) -> Reply<()> {
        let ws = self.ws(id)?;
        let name = limited(name, "name", 32)?;
        match team::remove_worker(&mut ws.lock(), &name) {
            true => Ok(()),
            false => Err(ApiError::with(400, "err.noSession", params!("name" => name))),
        }
    }

    pub fn resume(&self, id: &str) -> Reply<()> {
        workspaces::resume(&mut self.ws(id)?.lock());
        Ok(())
    }

    /// /learn-my-flow: session `to` drafts skills from what the user typed to agents.
    pub async fn learn(&self, id: &str, to: &str, focus: &str) -> Reply<()> {
        use workspaces::Refused;
        let ws = self.ws(id)?;
        let to = limited(to, "to", 32)?;
        let focus = limited(focus, "focus", 2000)?.trim().to_string();
        let name = to.clone();
        match self
            .on(async move { workspaces::learn_my_flow(&ws, &name, &focus).await })
            .await
        {
            Ok(()) => Ok(()),
            Err(Refused::NoSession) => Err(ApiError::with(400, "err.noSession", params!("name" => to))),
            Err(Refused::ReadOnly) => Err(ApiError::new(409, "err.learnReadOnly")),
            Err(Refused::Outside) => Err(ApiError::new(400, "err.learnOutside")),
        }
    }

    /// /interrogate: the orchestrator has workers on other CLIs try to break the change.
    pub async fn interrogate(&self, id: &str, focus: &str) -> Reply<()> {
        use workspaces::Refused;
        let ws = self.ws(id)?;
        let focus = limited(focus, "focus", 2000)?.trim().to_string();
        match self.on(async move { review::interrogate(&ws, &focus).await }).await {
            Ok(()) => Ok(()),
            Err(Refused::NoSession) => Err(ApiError::with(400, "err.noSession", params!("name" => "orchestrator"))),
            Err(Refused::ReadOnly) => Err(ApiError::new(409, "err.interrogateReadOnly")),
            Err(Refused::Outside) => Err(ApiError::new(400, "err.interrogateOutside")),
        }
    }

    pub fn edit_board(&self, id: &str, body: &Value) -> Reply<()> {
        let ws = self.ws(id)?;
        let edit = parse_board_edit(body)?;
        match board::edit_board(&mut ws.lock(), &edit) {
            true => Ok(()),
            false => Err(ApiError::new(404, "err.noTask")),
        }
    }

    /// Moves the orchestrator back to its primary CLI and forgets every rest.
    pub fn use_primary(&self, id: &str) -> Reply<()> {
        workspaces::use_primary(&mut self.ws(id)?.lock());
        Ok(())
    }

    /// A session in some workspace is running a turn: what the updater refuses an update for.
    pub fn busy(&self) -> bool {
        let all: Vec<Arc<Ws>> = self
            .shared
            .workspaces
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .cloned()
            .collect();
        all.iter().any(|ws| {
            ws.lock()
                .saved
                .sessions
                .iter()
                .any(|s| s.status == fstack_core::SessionStatus::Running)
        })
    }

    /// The hang watch's pass, measured against `now` (milliseconds since the epoch). It runs by itself every 15 s.
    pub async fn check_health(&self, now: u64) {
        let shared = self.shared.clone();
        self.on(async move { health::check_health(&shared, now).await }).await;
    }

    /// Saves every workspace, stops every CLI with its processes, those it left running too, and ends the language servers. A session that was
    /// running starts again as idle, with a note, when the runtime next starts.
    /// A call another thread still waits on is cut off: a quitting app does not wait for it.
    pub fn shutdown(&self) {
        let Some(tokio) = self.tokio.lock().unwrap_or_else(|p| p.into_inner()).take() else {
            return;
        };
        let all: Vec<Arc<Ws>> = self
            .shared
            .workspaces
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .cloned()
            .collect();
        let mut pids = vec![];
        for ws in all {
            let mut rt = ws.lock();
            rt.save_now();
            // From here nothing is written: the CLIs killed below report their end, which is not the user's.
            rt.save.close();
            workspaces::close(&mut rt);
            pids.extend(rt.procs.values().map(|p| p.pid));
        }
        tokio.block_on(async {
            for pid in pids {
                fstack_folder::exec::kill(pid).await;
            }
            fstack_folder::lsp::stop_servers().await;
        });
        self.shared.job.kill_windowless();
        tokio.shutdown_timeout(Duration::from_secs(3));
    }
}

impl Drop for Runtime {
    // Dropped without `shutdown`: a tokio runtime waits for its tasks, and a CLI that runs never ends them.
    fn drop(&mut self) {
        if let Some(tokio) = self.tokio.get_mut().unwrap_or_else(|p| p.into_inner()).take() {
            tokio.shutdown_background();
        }
    }
}

impl ApiError {
    fn status(mut self, status: u16) -> Self {
        self.status = status;
        self
    }
}

/// Puts a saved workspace in memory, as the start of the app and a new workspace both do.
fn load(shared: &Arc<Shared>, saved: fstack_core::SavedWorkspace) -> Arc<Ws> {
    let id = saved.workspace.id.clone();
    let ws = Ws::new(shared, saved);
    shared
        .workspaces
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(id, ws.clone());
    let mut rt = ws.lock();
    // A retry that was waiting when the app stopped carries on. Its timer is set before the tidying below, which may clear
    // the retry (a reset, a session without a queue): the timer still pumps the workspace, as the page's server has it.
    for name in rt.names() {
        if rt.session(&name).is_some_and(|s| s.retry.is_some()) {
            wake_retry(&mut rt, &name);
        }
    }
    // What was running when the app stopped is not running now.
    for name in rt.names() {
        let Some(s) = rt.session_mut(&name) else { continue };
        if s.status == fstack_core::SessionStatus::Running {
            s.status = fstack_core::SessionStatus::Idle;
            s.started_at = None;
            rt.note("note.appStopped", Some(params!("name" => name.as_str())), None);
        }
        // A retry that was running when it stopped has nothing left to retry.
        if let Some(s) = rt.session_mut(&name).filter(|s| s.inbox.is_empty()) {
            s.retry = None;
        }
    }
    // Its turn ended with the app: what waited for that end happens now.
    for name in rt.names() {
        if let Some(after) = rt.session(&name).and_then(|s| s.after.clone()) {
            team::settle_member(&mut rt, &after);
        }
    }
    drop(rt);
    ws
}

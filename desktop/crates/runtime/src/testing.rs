//! A workspace in memory for the tests of the modules that work on `&mut Rt`.

use crate::state::{Options, Rt, Shared, blank};
use fstack_core::{AgentConfig, AgentKind, Permission, RosterEntry, SharedVisibility, WorkspaceConfig};
use std::sync::{LazyLock, Weak};

static RUNTIME: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("a runtime")
});

fn agent(agent: AgentKind) -> AgentConfig {
    AgentConfig {
        agent,
        model: String::new(),
        effort: String::new(),
    }
}

pub fn config(cwd: &str) -> WorkspaceConfig {
    let worker = |name: &str, kind| RosterEntry {
        name: name.into(),
        agent: kind,
        model: String::new(),
        effort: String::new(),
        shared: SharedVisibility::Auto,
    };
    WorkspaceConfig {
        name: "test".into(),
        cwd: cwd.into(),
        permission: Permission::Edit,
        allow: vec![],
        instructions: String::new(),
        orchestrator: agent(AgentKind::Claude),
        fallbacks: vec![],
        roster: vec![worker("api", AgentKind::Codex), worker("web", AgentKind::Agy)],
        agents: AgentKind::ALL.to_vec(),
        budget: 0,
        max_workers: 6,
        review: false,
    }
}

/// A workspace with an orchestrator, in a folder of its own that is never cleaned up (the temp dir is the OS's to empty).
pub fn rt() -> Rt {
    let dir = tempfile::tempdir().expect("a temp dir").keep();
    let shared = Shared::new(dir.clone(), Options::default(), RUNTIME.handle().clone());
    Rt::new(Weak::new(), shared, blank(config(&dir.to_string_lossy())))
}

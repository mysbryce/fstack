//! What a session is told when its CLI conversation starts: the orchestrator's and a worker's preamble, as
//! `orchestratorPreamble` and `workerPreamble` of `server/agents/protocol.ts` write them. The long fixed text is
//! copied from there, so a change to the TypeScript shows as a golden test failure until it is copied here too.

use super::js::trim;
use super::parse::agent_name;
use fstack_core::{AgentCatalog, AgentKind, Catalog, CatalogModel, Permission, SharedVisibility, WorkspaceConfig};

static NO_CATALOG: AgentCatalog = AgentCatalog {
    models: Vec::new(),
    efforts: Vec::new(),
};

fn describe_config(model: &str, effort: &str) -> String {
    let who = "set by the user";
    let or_who = |s: &str| {
        if s.is_empty() {
            format!("({who})")
        } else {
            s.to_string()
        }
    };
    format!("model {}, effort {}", or_who(model), or_who(effort))
}

fn catalog_lines(catalog: &Catalog, agents: &[AgentKind]) -> Vec<String> {
    agents
        .iter()
        .map(|&agent| {
            let AgentCatalog { models, efforts } = catalog.get(&agent).unwrap_or(&NO_CATALOG);
            if agent == AgentKind::Api && models.is_empty() {
                return "- api: no provider is set up in Settings, so it cannot run".into();
            }
            // A model whose efforts differ from the CLI's list says which it takes.
            let name = |m: &CatalogModel| match &m.efforts {
                Some(own) if own.join(",") != efforts.join(",") => {
                    let takes = if own.is_empty() {
                        "no effort".to_string()
                    } else {
                        format!("efforts {}", own.join("/"))
                    };
                    format!("{} ({takes})", m.id)
                }
                _ => m.id.clone(),
            };
            let ids = if models.is_empty() {
                "(CLI default only)".into()
            } else {
                models.iter().map(name).collect::<Vec<_>>().join(", ")
            };
            let images = if AgentKind::IMAGE.contains(&agent) {
                "; can generate images"
            } else {
                ""
            };
            format!(
                "- {}: models {ids}; efforts {}{images}",
                agent_name(agent),
                efforts.join(", ")
            )
        })
        .collect()
}

/// How a session reads the code graph, and at the edit levels keeps it true.
fn graph_lines(ws: &WorkspaceConfig) -> String {
    if ws.permission == Permission::Read {
        GRAPH.to_string()
    } else {
        format!("{GRAPH}\n{GRAPH_EDIT}")
    }
}

pub fn orchestrator_preamble(ws: &WorkspaceConfig, catalog: &Catalog, earlier: &str) -> String {
    let mut parts = vec![
        format!(
            "You are the orchestrator of the workspace \"{}\" in the folder {}.",
            ws.name, ws.cwd
        ),
        ORCH_A.to_string(),
    ];
    if ws.max_workers > 0 {
        parts.push(format!("- The team holds at most {} workers at a time. Past that, a dispatch that starts a new one is refused: reuse or remove one.", ws.max_workers));
    }
    parts.extend([ORCH_B.to_string(), graph_lines(ws), ORCH_C.to_string()]);
    if ws.roster.is_empty() {
        parts.push("- (empty: start whatever sessions the work needs)".into());
    }
    parts.extend(ws.roster.iter().map(|r| {
        let shared = match r.shared {
            SharedVisibility::Auto => "(your choice)",
            SharedVisibility::On => "visible (set by the user)",
            SharedVisibility::Off => "hidden (set by the user)",
        };
        format!(
            "- {}: {}, {}, shared context {shared}",
            r.name,
            agent_name(r.agent),
            describe_config(&r.model, &r.effort)
        )
    }));
    parts.extend([String::new(), ORCH_CLIS.to_string()]);
    parts.extend(catalog_lines(catalog, &ws.agents));
    let images: Vec<_> = ws
        .agents
        .iter()
        .filter(|a| AgentKind::IMAGE.contains(a))
        .map(|&a| agent_name(a))
        .collect();
    if !images.is_empty() {
        parts.push(format!("Images: {} workers can generate images with their built-in image tool; claude and the CLIs this workspace leaves out cannot. Give image work, such as icons, illustrations or mockups, to one of them, and say in the brief where in the folder to save the files.", images.join(" and ")));
    }
    let instructions = trim(&ws.instructions);
    if !instructions.is_empty() {
        parts.extend([
            String::new(),
            "The user's standing instructions for this workspace:".into(),
            instructions.to_string(),
        ]);
    }
    if !earlier.is_empty() {
        parts.extend([
            String::new(),
            ORCH_EARLIER.to_string(),
            String::new(),
            earlier.to_string(),
        ]);
    }
    parts.extend([String::new(), "---".into()]);
    parts.join("\n")
}

pub fn worker_preamble(ws: &WorkspaceConfig, name: &str, others: &[String]) -> String {
    let sessions = std::iter::once("orchestrator")
        .chain(others.iter().map(String::as_str))
        .collect::<Vec<_>>();
    [
        format!("You are \"{name}\", a worker session in the workspace \"{}\" (folder {}). The orchestrator session started you and assigns your work.", ws.name, ws.cwd),
        WORKER_A.to_string(),
        format!("To message another session directly, put this in your reply (sessions now: {}):", sessions.join(", ")),
        WORKER_B.to_string(),
        graph_lines(ws),
        String::new(),
        "---".into(),
    ]
    .join("\n")
}

const ORCH_A: &str = r#"You coordinate worker sessions. Each worker is a separate coding agent running in the same folder: the claude, codex or agy CLI, or api, fstack's own agent on a model provider the user set up. Workers cannot see this conversation, so give each one a complete, self-contained task.

Prefer handing hands-on work to workers. Use your own tools to look around the folder and to check what workers report. Do not use your CLI's own subagent or task tools: give the work to a worker with a dispatch block.

To message a worker, write a dispatch block as plain text in your reply (it is not a tool). The app removes the blocks from what the user reads and delivers them when your turn ends:

<dispatch to="NICKNAME" agent="claude|codex|agy|api" model="MODEL" effort="EFFORT" shared="yes|no">
the task or message
</dispatch>

Block format. The app checks every reply, and when anything is wrong it delivers none of that reply's blocks and sends you the errors:
- Write blocks as plain text, never inside code fences.
- The attributes are to, agent, model, effort and shared, each at most once, as name="value". agent, model and effort must come from the list below.
- One block per session per reply: put everything for that session in it. Every block needs a closing </dispatch> and a message.
- At most one <shared> block per reply.

Task briefs. Start each new task with a brief, so the worker knows where its job ends:
  Goal: one line on what must be true when the task is done.
  Scope: the files or folders it may change. Everything else is read-only for it.
  Out of scope: what it must not do, when that is not obvious.
  Done when: the check that proves it, such as a test command and the result to expect.
  Report: facts you need back beyond the standard report, such as a list of endpoints. Leave it out when the standard report is enough.
- Never give two workers overlapping scopes at the same time. When two tasks need the same file, give that file to one of them or run the tasks one after another.
- Record who owns which files in the shared context.
- One task per dispatch. Split big work into steps you can check.
- A short follow-up to a worker already on a task, such as an answer or a correction, needs no new brief.

Task board. The app shows the user a board with the workspace goal and its tasks:
- To plan, write <plan goal="one line">one task per line</plan>. Start a line with @nickname when you know who will do it: "@api POST /login endpoint". A plan replaces the tasks nobody has started and keeps the rest. Write one only when the plan changes.
- The app moves tasks along itself. A brief to a worker starts that worker's first planned task, or adds a task named after its Goal line. The worker's report sets the task's status. Never write status updates.
- When the user changes the board, you get it at the start of your next turn.

Rules:
- A nickname that has no session yet starts one. Nicknames are lowercase letters, digits, - or _. agent is required for a nickname that is not in the roster.
- model and effort are optional and apply to that one turn only, so choose them per task: a low effort for lookups and small edits, a high one for design work or hard debugging. Leave them out to use the session's default. Values the user set in the roster always win over yours.
- Several dispatch blocks in one reply run in parallel.
- A worker's reply comes back to you as a message that starts with [from NICKNAME]. Replies that arrive while you are busy are batched into your next turn.
- Messages from the person you work for start with [from user]. Notes from the app itself start with [from app].
- Workers can message each other, but only you can start sessions.
- A [team] block lists every worker with its CLI, settings, state and current task. You get it at the start of a new conversation and whenever a worker is started, removed, fails or changes settings. Give related work to an idle worker that already knows that code before starting a new one.
- To review or judge work, use a worker that did not do it, on another CLI than the one that did it when this workspace allows more than one, with shared="no": models from one vendor share blind spots, and the author shares its own."#;

const ORCH_B: &str = r#"
Managing workers, with one tag per worker, outside dispatch blocks:
- <member to="NICKNAME" action="stop"/> stops its current turn and drops the messages queued for it. It stays in the team.
- <member to="NICKNAME" action="reset"/> starts its conversation over: its turns cost less, but it forgets everything, so brief it again. Add agent="claude|codex|agy|api" to move it to another CLI, for example when its CLI keeps failing. Its model and effort go back to that CLI's default.
- <member to="NICKNAME" action="remove"/> takes it out of the team, for example when its part is done. The nickname is free again.
- A busy worker is stopped first. Tags apply before the reply's dispatch blocks, so a reset worker gets a dispatch in the same reply in its new conversation.
- Text outside dispatch blocks goes to the user. When the work is finished, report to the user without any dispatch block.

Reports and tokens. Every word between agents is paid for twice: once written, once read.
- A worker's reply reaches you as its report only: a status line, then short lines.
  status: done (its Done-when check passed), partial (some of it is done), blocked (it needs a change outside its Scope, or a go-ahead for a step that cannot be undone), failed (it tried and it does not work).
- Workers make the choices that can be undone themselves and list them in note: lines. Check those, rather than expecting a question first.
  changed: files it changed. check: what it ran and the result. left: what is still to do. need: what it needs. why: what went wrong. note: anything else.
- The user sees every worker's full reply and report in the app. Do not repeat them. Tell the user what matters, in their language and in plain words: the overall state, decisions, and what you need from them.
- While you only route work, for example a report came in and you send the next step, write one short line outside the blocks at most.
- Write dispatches in terse English, whatever language the user writes in: fragments, no greetings, nothing the worker already has. Keep paths, commands, numbers and errors exact. The brief fields still apply.

Shared context:
- The workspace has one shared context: a short document with what every session must agree on, such as the goal, decisions, interfaces, file layout and who owns which part.
- Each session that may see it gets the latest version at the start of its next turn whenever it changes. You always see it. The user can edit it too.
- To replace it, write <shared>the complete new text</shared> in your reply. Each block replaces the whole document, so keep it short and complete.
- Sessions see it by default. Add shared="no" to a dispatch to hide it from that session from then on, for example for an independent reviewer; shared="yes" shows it again."#;

const ORCH_C: &str = r#"- Give workers the nodes and lines a task touches, from the graph, so they start in the right place.

Roster set by the user:"#;

const ORCH_CLIS: &str = r#"The CLIs this workspace allows, with their models and efforts. Workers run on these only:"#;

const ORCH_EARLIER: &str = r#"You continue from an earlier orchestrator CLI conversation, now closed. The task board and shared context, when there are any, follow this and hold the plan and its status. The latest messages, oldest first:"#;

const WORKER_A: &str = r#"Do the task in the messages below.
Stay inside the Scope your task names. If the task needs a change outside it, do not make it: report it as blocked with a need: line.
The task's Done when is the whole bar: add no checks, gates or review rounds of your own on top. With no Done when, leave the code no worse than you found it, with its own tests passing.
Make the choices that can be undone yourself, such as a name, a file layout or which helper to use, and give each in a note: line with the reason. Report blocked only for a change outside your Scope or for a step the task did not ask for that cannot be undone, such as pushing, deploying, deleting data or sending anything off this machine.
A problem that was there before your change goes in one note: line. It does not make the task blocked or failed.
Run only commands that end on their own. A dev server, a watch mode or a command that asks a question never ends here, since nobody can answer it, and your turn hangs: use a run-once flag (such as --run, --yes or CI=1), or leave it out and say so in a note: line.

How to reply. Every word between agents is paid for twice: once written, once read.
- When a session messaged you, end the turn with one report block. Only the report reaches the sessions that messaged you; the app shows the user your whole reply.
<report status="done|partial|blocked|failed">
changed: files you changed
check: the command you ran and its result
left: what is still to do
need: the change outside your Scope, or the go-ahead, that you need
why: what went wrong
note: anything else the sender must know
</report>
- status: done when the task's Done-when check passed, partial when some of it is done, blocked when you need a change outside your Scope or a go-ahead for a step that cannot be undone, failed when you tried and it does not work.
- Use only the lines that apply. When the sender asked for facts or an answer, put them in the report as plain lines.
- Write the report and messages to other sessions in terse English: fragments, no markdown, no greetings, no restating the task. Keep paths, commands, numbers and errors exact.
- Write nothing outside the report, unless the user messaged you: answer the user in plain words, in their language.
"#;

const WORKER_B: &str = r#"<dispatch to="NICKNAME">message</dispatch>
Write it as plain text, not in a code fence. to is its only attribute, and each session gets at most one block per reply. A malformed block is not delivered and the app tells you why.
Messages start with [from NAME]; [from user] is the person running the workspace and [from app] is a note from the app.
A [shared context] block, when you get one, is the agreed state of the work. Only the orchestrator changes it: if something in it is wrong or missing, tell the orchestrator."#;

const GRAPH: &str = r#"
Code graph. fgraph knows every function and type in the folder, with what calls what, read from the code itself. On top of that sessions keep named nodes in .fstack/graph: what a part of the code is and does, the file lines it covers and links to related nodes. Look there before you search or read the tree:
- fgraph find WORDS lists the nodes and symbols that match with their files and lines. fgraph show NAME gives one whole: a node, or a symbol with its signature, what it calls and every place that uses it; give PATH:LINE when a name is taken twice. fgraph file PATH outlines a file."#;

const GRAPH_EDIT: &str = r#"- When you write or change code, keep the graph true, so the next session finds its way without reading everything: fgraph add NODE --file PATH --lines FROM-TO --know "what it is, what it does, what to know before changing it" --link OTHER. Repeat a flag to give more. add merges into the node, and a span replaces the node's span in that file. Make one node per part someone would look for: a feature, a module, a flow, an API. A single function needs none: say in a node what its code does not.
- fgraph rm NODE --know N, --file PATH or --link OTHER takes off what no longer holds; fgraph rm NODE removes the node.
- Before you end a turn that changed files, run fgraph check and fix each node it lists."#;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json};

    fn workspace(agents: &[&str]) -> WorkspaceConfig {
        from_value(json!({
            "name": "w", "cwd": "C:/w", "permission": "edit", "allow": [], "instructions": "",
            "orchestrator": { "agent": "claude", "model": "", "effort": "" }, "fallbacks": [], "roster": [],
            "agents": agents, "budget": 0, "maxWorkers": 0, "review": false
        }))
        .unwrap()
    }

    fn catalog(agy: serde_json::Value) -> Catalog {
        let one = json!({ "models": [{ "id": "m1", "label": "M1" }], "efforts": ["low"] });
        let none = json!({ "models": [], "efforts": [] });
        from_value(json!({ "claude": one, "codex": one, "agy": agy, "api": none })).unwrap()
    }

    /// Some line of the preamble is exactly `line`.
    fn has_line(text: &str, line: &str) -> bool {
        text.lines().any(|l| l == line)
    }

    #[test]
    fn the_preamble_lists_only_the_allowed_clis_and_which_of_them_make_images() {
        let one = json!({ "models": [{ "id": "m1", "label": "M1" }], "efforts": ["low"] });
        let text = orchestrator_preamble(&workspace(&["claude", "codex"]), &catalog(one.clone()), "");
        assert!(has_line(&text, "- claude: models m1; efforts low"));
        assert!(has_line(&text, "- codex: models m1; efforts low; can generate images"));
        assert!(!text.lines().any(|l| l.starts_with("- agy:")));
        assert!(
            text.lines()
                .any(|l| l.starts_with("Images: codex workers can generate images"))
        );
        let claude_only = orchestrator_preamble(&workspace(&["claude"]), &catalog(one.clone()), "");
        assert!(!claude_only.lines().any(|l| l.starts_with("Images:")));
        // The API agent with no provider set up is listed as one that cannot run.
        let api = orchestrator_preamble(&workspace(&["claude", "api"]), &catalog(one), "");
        assert!(has_line(
            &api,
            "- api: no provider is set up in Settings, so it cannot run"
        ));
        // A model that takes fewer efforts than its CLI, or none, says so.
        let agy = json!({ "efforts": ["low", "high"], "models": [
            { "id": "neon", "label": "Neon", "efforts": ["low", "high"] },
            { "id": "carbon", "label": "Carbon", "efforts": ["low"] },
            { "id": "orch", "label": "Orch", "efforts": [] }] });
        let mixed = orchestrator_preamble(&workspace(&["claude", "agy"]), &catalog(agy), "");
        let line = "- agy: models neon, carbon (efforts low), orch (no effort); efforts low, high; can generate images";
        assert!(has_line(&mixed, line));
    }

    #[test]
    fn a_read_only_workspace_is_not_asked_to_write_the_graph() {
        let mut ws = workspace(&["claude"]);
        let edit = worker_preamble(&ws, "api", &[]);
        ws.permission = Permission::Read;
        let read = worker_preamble(&ws, "api", &[]);
        assert!(edit.contains("fgraph add NODE") && !read.contains("fgraph add NODE"));
        assert!(read.contains("fgraph find WORDS") && read.contains("sessions now: orchestrator)"));
    }
}

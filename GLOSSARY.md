# fstack

fstack runs installed coding CLIs as one team on the user's machine. The user talks to one session, which starts and directs the others.

## Language

### Team

**Workspace**:
A folder together with the team that works in it, its settings and its history.
_Avoid_: project, room

**CLI**:
One of the installed coding tools fstack runs: claude, codex or agy. Where a workspace picks a CLI, the API agent can be picked too.
_Avoid_: tool

**API agent**:
fstack's own agent, named api, which runs a provider's model with its own tools instead of a CLI.
_Avoid_: custom model, direct mode

**Provider**:
A model service with an OpenAI-compatible API that the user adds in Settings, with its models and each model's efforts.
_Avoid_: endpoint, backend

**Session**:
One ongoing conversation with one CLI, known by its nickname. Each turn continues the CLI's own conversation.
_Avoid_: chat, thread

**Orchestrator**:
The session the user talks to, and the only one that can start, stop, reset or remove other sessions.
_Avoid_: main AI, lead, manager

**Worker**:
Any session other than the orchestrator.
_Avoid_: subagent, helper

**Team**:
The orchestrator and its workers in one workspace.

**Nickname**:
The name a session goes by in its workspace. Blocks address sessions by it.
_Avoid_: handle, id

**Roster**:
Workers the user defines in a workspace's settings, each with a CLI, model or effort the orchestrator cannot change.
_Avoid_: team list

**Fallback**:
An orchestrator configuration (CLI, model, effort) that takes over when the one in use keeps failing.

**Rest**:
The time a failing orchestrator configuration waits before fstack uses it again.
_Avoid_: cooldown

### Turns and blocks

**Turn**:
One run of a session's CLI, from the messages it is given to its reply.
_Avoid_: run, call

**Inbox**:
The messages waiting for a session's next turn.

**Block**:
A tagged part of a reply that fstack acts on: a dispatch, report, plan, shared-context change or member tag.

**Dispatch**:
A block that sends a message to a session, starting the session when the nickname is new.
_Avoid_: delegation

**Brief**:
The task description that opens a new task's dispatch: Goal, Scope, Out of scope, Done when and Report.
_Avoid_: spec

**Scope**:
The files a worker may change for its current task. Everything else is read-only to it.

**Report**:
The block that ends a worker's turn, and the only part of its reply that goes back to the sender. Its status is done, partial, blocked or failed.
_Avoid_: result, summary

**Plan**:
The orchestrator's block that sets the goal and the tasks on the task board.

**Member tag**:
The orchestrator's tag that stops, resets or removes one worker.

**Rotation**:
Starting a session's CLI conversation over once its turns grow too costly. The session first writes a **handoff note** that the new conversation receives.

### Shared state

**Shared context**:
One note every session works from: the goal, decisions and who owns what.
_Avoid_: memory, system prompt

**Task board**:
The workspace goal and its tasks, each with an owner and a status.
_Avoid_: todo list, backlog

**Task**:
One item on the task board, owned by at most one worker.

**Code graph**:
A map of the workspace's code: its symbols, read from the code itself, and the nodes sessions add as they work.
_Avoid_: knowledge base, index, memory

**Symbol**:
One definition in the code, such as a function, method or type, or a whole file, with what it calls and what uses it.

**Node**:
One named part of the code in the code graph, such as a feature, module, flow or API, that a session wrote.

**Group**:
Symbols and nodes that use each other more than they use the rest of the code.
_Avoid_: community, cluster

**Knowledge**:
One thing known about a node: what it does, why, or what to watch for when changing it.

**Span**:
The lines of one file that a node covers.

**Stale**:
A span whose first line or file is gone, so what its node says must be checked.

### Settings and limits

**Model**:
The model a CLI runs for a turn, by the name the CLI uses.

**Effort**:
How hard the model reasons in a turn, as one of the levels its CLI offers for that model. For the API agent, a level the user named for that model, which sets fields of each request.
_Avoid_: reasoning level, thinking budget

**Permission**:
What sessions may do in the workspace folder: read only, edit files, auto (the CLI's own reviewer decides on each step, and the orchestrator on what is refused), or full. The orchestrator can allow one turn full in a workspace at auto.
_Avoid_: sandbox, mode, turbo, bypass

**Allowed commands**:
Commands sessions may run without approval at the edit-files and auto permissions.

**Allowed CLIs**:
The CLIs a workspace's team may use. The orchestrator's CLI is always one of them.

**Budget**:
The most tokens a workspace may use, across all its sessions.
_Avoid_: quota

**Quota**:
A usage limit set by a CLI's vendor.

**Review**:
Holding the orchestrator's blocks for the user to approve before any of them goes out.
_Avoid_: approval queue

**Adversary**:
A worker that /interrogate starts to break a change it did not write. Only a failure it shows with a run counts as a finding.
_Avoid_: reviewer

**Release**:
A version of fstack published on GitHub, tagged vX.Y.Z. The update check looks for the newest one.
_Avoid_: build, version (for the published thing; `version` is the number in package.json)

**Update**:
Moving fstack to the newest release and starting it again, from the update notice.
_Avoid_: upgrade

**Hang watch**:
fstack's look at a CLI that has gone silent, which names it quiet, working in background, waiting for input or may be stuck.

**Skill**:
A packaged set of instructions a CLI loads on demand. fstack ships some and installs them into a workspace folder.

**Learned skill**:
A skill an agent drafts from the user's past chats with /learn-my-flow, describing how the user works so an agent can stand in for them.

**Composer**:
The message box, with menus for fstack's commands and the target CLI's commands and skills.

**Tab**:
A workspace or one of its files, open in the middle of the page. Tabs stay open across restarts.
_Avoid_: page, window (and keep apart from the right rail's Team, Tasks, Files and Git, which are its panels)

**Draft**:
Edits to a file in a tab that are not saved yet.
_Avoid_: buffer, unsaved file

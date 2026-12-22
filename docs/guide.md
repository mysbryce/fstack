# fstack guide

How fstack behaves, for people who use it and for anyone who changes it. The terms are defined in [GLOSSARY.md](../GLOSSARY.md).

## Creating a workspace

A new workspace is made in three steps: its name, the AI you talk to with its model and effort, and the project folder. Enter goes on from the first two. The folder step browses this computer, starting beside the newest workspace's folder: a click opens a folder and chooses it, the places on the left are your home, Desktop, Documents and the drives, the path box takes a typed path or one pasted from File Explorer's Copy as path, quotes included, and **New folder** makes one, named after the workspace unless you type another name. Folders that Windows hides are left out. **Advanced options**, beside **Create workspace**, opens every other setting in one form, the same as for an edit; a new workspace starts with what Settings says (see Settings), and its folder field opens the same browser with Browse. Model fields list the models each CLI reports, with a "type a model name" entry for one the list leaves out. agy lists a model once per effort (`gemini-4-neon-high`, `-low` ...); fstack shows it once and passes the effort apart (`--model gemini-4-neon --effort high`), and the effort field offers only the levels the chosen model takes. Everything else (the main AI's model and effort, fallbacks, team, instructions, budget, review, permissions, allowed commands) sits under Advanced options, which editing a workspace opens at once.

## How sessions talk

The orchestrator delegates by writing a block in its reply:

```
<dispatch to="api" agent="codex" model="gpt-6.3-astra" effort="high" shared="yes">
Build POST /login and run the tests.
</dispatch>
```

`model` and `effort` apply to that one turn: the orchestrator can pick a cheap setting for a small job and a strong one for a hard one. Values fixed in the roster always win.

- A new nickname starts a session. A nickname in the workspace roster uses the CLI, model and effort set there. Fields set to auto are left to the orchestrator.
- Blocks in one reply run in parallel. Each worker's reply goes back to whoever messaged it, prefixed `[from api]`. Replies that arrive while a session is busy are batched into its next turn.
- Workers can message existing sessions the same way. Only the orchestrator can start new ones.
- You can message any session directly from the composer.
- After 40 agent-to-agent turns without a message from you, the workspace pauses. Press Resume or send a message to continue.

Each session keeps its CLI conversation id and resumes it every turn (`--resume`, `exec resume`, `--conversation`).

### Task briefs

The orchestrator's instructions require a brief at the start of each new task: Goal, Scope (the files the worker may change; everything else is read-only to it), Out of scope, Done when (the check that proves it) and Report (extra facts to send back beyond the standard report). Two workers never get overlapping scopes at the same time, owners are recorded in the shared context, and each dispatch carries one task. Workers are told to stay inside their Scope and to report a change they need outside it instead of making it.

The Done when check is the whole bar: a worker adds no checks or review rounds of its own on top. Without one, it leaves the code no worse than it found it, with its own tests passing. A worker makes the choices that can be undone itself (a name, a file layout, which helper to use) and lists each in a `note` line, so the orchestrator checks choices instead of answering questions. A problem that was there before the change also goes in a `note` line and does not make the task blocked or failed. Workers run only commands that end on their own: a dev server, a watch mode or a command that asks a question would hang the turn, since nobody can answer it, so they use a run-once flag or leave it out and say so.

To review or judge work, the orchestrator uses a worker that did not do it, on another CLI where the workspace allows more than one, with the shared context hidden: models from one vendor share blind spots, and the author shares its own.

### Reports

Text between agents is paid for twice: the sender writes it and the receiver reads it. So a worker that was messaged by a session ends its turn with one report block, and only that block goes back:

```
<report status="done">
changed: server/auth.ts
check: npm test 24/24 pass
</report>
```

- `status` is one of `done` (its Done-when check passed), `partial`, `blocked` (it needs a change outside its Scope, or a go-ahead for a step that cannot be undone, such as pushing, deploying or deleting data) or `failed`.
- The body uses only the lines that apply: `changed`, `check`, `left`, `need`, `why`, `note`. Facts the sender asked for go in as plain lines.
- Reports and dispatches are terse English, even when the user writes Thai, which costs more tokens. Paths, commands, numbers and errors stay exact.
- The app shows each report to the user as a card with the status and line names in the UI language, so the orchestrator does not repeat reports. It tells the user the overall state, decisions and what it needs, in the user's language.
- A reply without a report, or with an unknown status, is forwarded whole, as before. Nothing is lost when a model forgets the format.
- A `blocked` report is the orchestrator's to settle in the turn it arrives: it widens the Scope, picks the option or gives the go-ahead, and dispatches the answer. It gives the go-ahead for a step that cannot be undone when your request covers it, and otherwise takes a way that can be undone or leaves the step out. It tells you what it decided once the work is reported, and asks you only for what it cannot supply, such as a password, a key or a sign-in.
- `agy` ends its turn at the first action the workspace's permission does not allow. When it says nothing itself, its reply is a line from the app that names what was refused.
- A worker turn that ends with neither a report nor any text tells the sessions that messaged it so, and so does a stop by you (its button, `/stop`, Stop all or Remove): the report they wait for is not coming, and nothing else would wake them. A stop by the orchestrator's own `<member>` tag tells nobody, since it asked for it.
- Only a worker reports. A reply the app refuses for its blocks (see Block format checks) settles nothing: its report sets no turn outcome, task status or alert. A report written by the orchestrator is refused too.

The status is a word, not a number. Words like `done` cost one token each, the same as a digit. Models do not confuse them the way they confuse a number table, and the log stays readable.

### Block format checks

The app checks every reply's blocks before acting on any of them:

- Blocks must be plain text. A block inside code is an error, and code is whatever the feed shows as code (the same Markdown parser reads both): fences, indented blocks and inline code, also in lists and quotes, and a fence left open runs to the end. Fences and inline code inside a block's message are fine.
- An empty `agent`, `model` or `effort` is an error: leave the attribute out to use the default. A model or effort must be one the CLI lists, even when the roster sets it.
- The only attributes are `to`, `agent`, `model`, `effort`, `shared` and `permission`. Each may appear once, written as `name="value"` or `name='value'`.
- Every block needs a closing tag and a message. Each session gets at most one block per reply, and a reply holds at most one `<shared>` block.
- `to` must be a valid nickname other than `user`, `app` or the sender itself. A worker can message only existing sessions, and only the orchestrator sets `agent`, `model`, `effort`, `shared` or `permission`.
- `permission` takes only `full`, and only in a workspace at Auto (see Permissions).
- `agent` must match an existing session's CLI. `model` and `effort` must come from that CLI's list.

When anything is wrong, none of that reply's blocks are delivered and the shared context is not changed: half a plan is harder to recover from than none. The text outside the blocks still reaches the user, and the agent gets the list of errors to fix and resend. Three malformed replies in a row from one session pause the workspace.

### Retries and fallback orchestrators

Failures are sorted by what retrying can fix:

| Kind      | Examples                                        | What happens                                                |
| --------- | ----------------------------------------------- | ----------------------------------------------------------- |
| transient | overloaded, 5xx, network reset                  | Retried on the same CLI after about 10 s, then 30 s         |
| unknown   | the CLI exited with no recognizable reason      | Retried once after about 10 s                               |
| quota     | usage limit, 429                                | Retried in place only when the limit lifts within 2 minutes |
| fatal     | unknown model, not logged in, CLI not installed | Never retried as is                                         |

Waits have ±20% jitter, so sessions that failed together do not retry together.

A workspace can list fallback orchestrators after the primary. When the orchestrator still fails, its config rests and the first config that is not resting takes over. The new one gets the same pending messages, the task board and shared context, plus a short transcript of the latest messages (about 6,000 characters, each message cut at 1,200): the plan and its status live on the board and in the shared context, so the transcript need not carry them. Rests:

- A quota failure rests until the reset time when the CLI states one. Otherwise it rests 30 minutes, doubling with each failure in a row, up to 4 hours.
- Other failures rest 5 minutes, doubling up to an hour.
- A fatal failure rests until you change the workspace settings.

The primary comes back as soon as its rest is over. When every config rests, messages wait and start on their own when the first rest ends. The team panel shows the retry time and a button to go back to the primary or try now.

A turn that fails after you moved its session to another CLI is the old CLI's failure: nothing rests, its messages run again at once on the new CLI, and a command for the old CLI is dropped.

A worker that still fails is reported to whoever messaged it, with the kind of failure, for example "usage limit, resets at 15:00, give it to a session on another CLI". The orchestrator can then route the task elsewhere.

### Hang watch

There is no timeout: tests and builds may run for a long time. Instead, when a running CLI has printed no text, reasoning or tool call for 45 seconds, the app checks it every 15 seconds. It reads the CLI's process tree, measures its CPU use and scans its latest plain output. Heartbeats such as claude's `tool_progress` do not count as output.

| State                 | Meaning                                                                                            |
| --------------------- | -------------------------------------------------------------------------------------------------- |
| Quiet                 | Silent; CPU not measured yet                                                                       |
| Working in background | Silent but its processes use CPU, such as a test run                                               |
| Waiting for input     | Its last output looks like a prompt (y/n, press Enter, sign in). Nobody can answer it in this mode |
| May be stuck          | Silent for 4 minutes with almost no CPU                                                            |

The state shows on the session's card, with the process list, CPU share and latest output. Waiting and may-be-stuck also add a note to the feed once per turn.

For a worker, the orchestrator is told too, once per turn, with the worker's last three processes and latest output: nothing else wakes it while it waits for that worker's report, so the team would sit silent until you asked. It stops or resets a worker that cannot finish on its own (a prompt, a dev server or a watch mode) and gives the work again, or lets a slow one run, and tells you in one line which. You can still stop any turn yourself. A stuck orchestrator has nobody above it: the note and the alert are for you.

A model that thinks for minutes without streaming can look stuck; only `codex` does that today.

What a CLI starts and leaves running, such as a dev server, goes on after its turn. Stopping the turn while it runs ends its whole process tree. When fstack closes, it also ends everything the CLIs left running that shows no window; a browser or an editor that an agent opened stays.

### Shared context

The shared context is one note every session works from: the goal, decisions, who owns what. The panel under the team list shows its first three lines, and the pencil there opens all of it to edit. The orchestrator replaces it by writing `<shared>...</shared>` in a reply.

The text goes into a session's next message only when it has changed since that session last saw it. None of the three CLIs has a common way to set a system prompt (`claude` has `--append-system-prompt`, `codex` only deprecated config keys, `agy` none), so it is sent as message text for all three.

A roster member can be set to always or never see it. Otherwise the orchestrator decides with `shared="yes"` or `shared="no"` on a dispatch.

### Streaming and usage

Replies stream into the feed as the CLI writes them. A CLI writes in bursts, so the card runs about half a second behind and gives the text out a word at a time (Thai too) at an even pace, faster the more there is to give. Bold text, inline code, a link and a table's row come whole, so their Markdown marks do not show, and a new line slides the feed up. When the turn ends, the last words come within a third of a second and then the reply takes the card's place. Text that was already there when you open a workspace, or look at another session, shows at once.

While a session works, its card shows the elapsed time, the latest tool call, and the model's reasoning when the CLI exposes it (`claude` thinking, `codex` reasoning summaries; `agy` does not stream its reasoning). The reasoning is open while the model thinks, keeps to its newest line unless you scroll up in it, and folds itself away when the answer starts to stream; the process details open themselves when the session is waiting for input or may be stuck. Open or shut either one yourself in between. Token counts from each CLI's own report appear per session and for the whole workspace.

The feed follows what arrives while you are within 80 px of its bottom; scrolling further up leaves it where you are, and scrolling back down to within 80 px follows again. While it follows, it stays at the bottom when the composer grows a line or the window gets shorter. Opening a fold, or the text you were typing in the composer, is not lost by scrolling away and back. Only the rows in view and a few beyond them are built, so a long history costs a frame about what a short one does. The words of replies, notices and your own messages, and code, can be selected with the mouse: drag to select, double-click for a word, triple-click for the whole paragraph or code block, Ctrl+C to copy (Cmd+C on macOS), and a click anywhere else in the feed to let go. A selection can run across paragraphs and rows that were drawn a moment ago; the numbers under a notice, tool lines and report values are not selectable there yet.

### Task board

The Tasks tab in the right panel holds the workspace goal and its tasks. You edit it directly: set the goal, add tasks (`@owner title` assigns one), change a status, remove one. The orchestrator gets the board in its next message whenever you changed it.

The orchestrator writes a plan as one block, one task per line:

```
<plan goal="Ship the login page">
@api build the /login endpoint
@ui build the form
review both
</plan>
```

A plan replaces the tasks nobody started; started ones stay. The app moves tasks itself: a dispatch with a `Goal:` line starts the worker's next task, and the worker's report sets the status of the task it is doing (`done`, `partial`, `blocked`, `failed`). Stopping a worker puts the task it was doing back as not started. The Team tab groups sessions by role and shows each worker's current task.

### Team status

The orchestrator gets a team block listing every worker: its CLI, model, effort, state (busy, idle, failed with the error, or waiting to retry), queued messages, whether the shared context is hidden from it, and its current task from the board:

```
[team, as of the start of this turn. It replaces any earlier version.]
- api: codex, model default, effort high; busy; 2 queued; task: POST /login
- ui: agy, model default, effort default; failed: usage limit; shared context hidden
[end of team]
```

It comes at the start of every new orchestrator conversation (first turn, fallback, rotation), so a new one knows the team that already exists, and again whenever a worker is started, fails, recovers, or gets other settings. Busy and idle alone do not resend it: they change every turn, and worker replies already say when a worker is done. A turn that fails or is stopped sends it again next time. The orchestrator is told to give related work to an idle worker that already knows the code before starting a new one.

### Managing workers

Besides starting workers, the orchestrator manages them with one tag per worker, outside its dispatch blocks:

- `<member to="api" action="stop"/>` stops the worker's current turn and drops the messages queued for it. It stays in the team.
- `<member to="api" action="reset"/>` starts the worker's conversation over, so its turns cost less; the orchestrator briefs it again. With `agent="codex"` (or claude, agy) the worker moves to that CLI, on its default model and effort, for example when its CLI keeps failing. A CLI the user fixed in the team list cannot be changed.
- `<member to="api" action="remove"/>` takes the worker out of the team. Its nickname is free again, a task it was doing goes back to the board as not started, and its tokens still count toward the budget and the totals.

A busy worker is stopped first and reset or removed once its turn has ended. The tags apply before the reply's dispatch blocks, so a reset worker gets a dispatch in the same reply in its new conversation. They are not held for review: they start no work. A reply with a broken tag delivers nothing, like any other format mistake. You can also remove an idle worker yourself with the button on its card in the team panel.

**Most workers at once** (Advanced options, 6 by default, empty for no limit) caps the team as a cost guard. A reply that would start workers past it is refused with a note to reuse or remove one; removing and starting in the same reply counts the removal first. Workspaces made before this setting have no limit until you set one.

### Allowed CLIs and images

**AI the team may use** on the create form lists the CLIs the workspace allows. The main AI's CLI is always allowed. The orchestrator's preamble lists only allowed CLIs, and a reply that starts or moves a worker onto another CLI is refused with a note naming the allowed ones; a worker already on a CLI that was unchecked later must be reset onto an allowed one or removed. Fallbacks and the team list must use allowed CLIs too. Workspaces made before this setting allow every CLI.

The api agent counts as a CLI here: it can be the main AI, a fallback or a worker, and checking it allows it like any other.

codex and agy can generate images, claude and api cannot. The preamble says so when one of them is allowed, so the orchestrator gives image work to them and names in the brief where to save the files.

### Review before dispatch

Turn on "Review before dispatch" in a workspace's settings to approve the orchestrator's work before it goes out. Each orchestrator reply that contains dispatches, a plan or a shared-context change is checked as a whole, then held: a card above the composer shows every dispatch with the agent, model and effort that would run (roster values applied; "default" where the CLI picks), whether that worker would see the shared context, the brief, and the plan and shared text. Nothing in it has happened yet, and the orchestrator takes no new turn while it waits.

Approve sends all of it, exactly as shown, and each approved message runs with the agent, model, effort and shared-context choice on the card even if settings change before its turn starts; if the worker's agent changes before then, that message is dropped and the orchestrator is told. If settings changed since the card appeared, the batch is checked again first: when it no longer fits (say the worker now runs on another CLI), nothing is sent and the orchestrator gets the reasons; when it still fits but something else would run, nothing is sent and the card comes back with the new values for another look. Messages approved with different settings run as separate turns. Reject changes nothing and tells the orchestrator, with your note if you wrote one. A held batch and each decision are written to disk at once, so a restart neither loses the batch nor lets it be approved twice.

### Token budget

A workspace can have a token budget (settings). Usage is input tokens, cached ones counted once as part of input, plus output tokens, across every session. `codex` and `agy` report what their whole conversation has used, so a turn counts what it added to that. At 80% the feed gets one note. At 100% no new turn starts, retries and fallbacks included: the workspace pauses and queued messages stay queued. A user message alone does not get past it, and the pause banner says so. Resume runs exactly one more turn; raise the budget for more. That extra turn lapses once usage is under the budget again or the budget changes. The 80% note is written once per budget, also across restarts. A turn already running when the budget runs out finishes, so usage can end up a little over. A turn that was still getting ready (reading git, loading the model list) when another one used up the budget goes back to the queue instead of starting.

The header shows a meter with usage against the budget; without a budget it shows the token totals.

### Session rotation

Each request of a turn sends the CLI's whole conversation again, and each tool call is one more request, so a long conversation makes every turn costly. When a turn ends with a conversation of 150,000 tokens or more (the input of its last request, cached tokens included; for `codex`, which reports only the turn's sum, that sum shared over its requests), the app asks the session for a handoff note before anything else queued for it: what it is working on, what is done and left, files changed, decisions and open questions. The note is plain text; blocks in it are not read. Then the session's CLI conversation is closed and the next turn starts a new one with the usual briefing, the board and shared context for the orchestrator, and the note. The feed shows the note and a line saying the session started over. The note is kept until a turn that carried it succeeds, so a failed first turn gets it again. A handoff request whose conversation is already gone, because you moved the session to another CLI, is dropped. Set `FSTACK_ROTATE_AT` to change the threshold for testing.

### Usage by turn

Every finished CLI turn is recorded with its own tokens, elapsed time (from the CLI's launch), the model and effort it started with (the model the CLI reports, when it reports one; "default model" and "default effort" when none was chosen), and its outcome (replied, error, stopped, retrying, or the report status; a process that fails after writing a report counts as an error). Each turn shows this once in the feed: on its reply, or on the notice that stands for it when there is no reply (stopped, failed, retrying, dispatches only). Click the token meter in the header for a table of the latest 500 turns, sortable by tokens, time or when.

### Changed files and Git

The Git tab lists what `git status` shows in the workspace folder: staged, unstaged and untracked changes, deletions and renames. Click a file for its diff; a file with both staged and unstaged changes shows the two separately, and a binary layer hides only itself. Symbolic links are compared by where they point and never followed, and a file reached through a link or junction that leads out of the folder is never read.

Before the team's first turn, fstack records how each already-changed file looked. After that it reads the folder whenever a turn starts or ends, and gives each file whose content or staged copy changed in between to the sessions that were running then, in this folder (the working copy and the staged copy each keep their own owner, and a side back to how it was before the team drops out): a CLI still running in a folder the workspace has left writes there, not here. The list waits for a turn that just ended to be attributed first. The list has three groups: changed while the team worked (with the session names), changed while no session ran (likely you or another program), and already changed before. Two sessions running at the same time share the files changed meanwhile, and an edit you make while a session runs counts as that session's. "Mark all as seen" moves the line to now; changing the workspace folder starts over.

Git runs without a shell, with external diff and textconv helpers off, and a diff is only served for a path `git status` lists. The tab reads again after every turn, and a read asked for while another runs waits for a fresh one; the refresh button reads on demand. Binary files show no diff, and diffs over 300 KB are cut on a character boundary and marked as cut. A folder that is not a repository, or a machine without git, gets a note instead.

The same tab manages the repository without a terminal:

- **Commit.** Stage, unstage or discard a file (buttons on its row or its right-click menu), stage or unstage everything, and commit with a message. With nothing staged the button commits every change; "amend" rewrites the last commit. Hooks run as in a terminal, for ten minutes at most. A folder that is not a repository gets a button that runs `git init`.
- **Branches.** The branch button opens a list of local and remote branches: switch (a remote branch gets a local branch that tracks it), merge into the current one, rename, delete (a branch with unmerged work asks a second time before it is forced), or create one and switch to it. During a merge a banner counts the conflicting files and can abort it.
- **Sync.** Fetch, pull and push. Push sets the upstream on a branch's first push. Each waits at most two minutes.
- **Stashes and history.** Stash work (untracked files included), then restore, apply or delete it. The last 50 commits are listed; click one for its patch, or right-click to put it in the message, copy its hash, start a branch there or revert it.

Ops that rewrite files (discard, switch, merge, pull, stash, revert) are refused while a session is running, so they cannot pull files out from under a CLI. Paths must be ones `git status` lists and are passed as literal pathspecs; branch names go through `git check-ref-format`. Git's own error is shown when an op fails.

### Interrogate

`/interrogate` has the team try to break the change and keeps only the failures a run proves. It reports them and fixes nothing. The idea comes from the interrogate skill in [pstack](https://github.com/cursor/plugins/tree/main/pstack).

1. The orchestrator gets the scope: what you type after the command (say, `/interrogate the login flow`), else the files `git status` lists (up to 40 paths, then how many more), else the branch's commits since its base branch. It writes the change's intent in two or three lines.
2. It starts two or three adversaries: new workers, each on a different allowed CLI (different models when the workspace allows one CLI), with the shared context hidden. Each one's Scope is `.fstack/interrogate/<nickname>/`, for its repro scripts and tests; the app makes that folder with a `.gitignore` of `*`, so nothing in it shows in Git.
3. Each adversary reports one line per finding: what breaks, the exact command, and the output line that shows it. A suspicion that no run shows is not a finding.
4. The orchestrator reruns each command itself, keeps a finding only when the output shows the failure and the failure breaks the intent, merges findings that share a root cause, and removes the adversaries.
5. It tells you the intent, each kept finding with its command, output, effect and who found it, and how many findings it dropped from each adversary and why. "No verified findings" is a normal result.

Findings are proved by running commands, so `/interrogate` is refused at Read only. At Edit files, list the test commands under allowed commands, or the adversaries cannot run them. Each adversary is a full worker turn or more, so a run costs about as much as two or three tasks.

### Explorer

The Files tab shows the workspace folder as a tree, read one folder at a time, each entry with an icon colored by its kind. `.git` is hidden, ignored entries are dimmed, and changed files carry their git letter in git's colors (an amber dot marks a folder that holds changes). Click a file to open it in a tab.

Right-click a file or folder (or press the menu key) to put its path in the message, in backticks and relative to the workspace folder, so you can point the team at it. The same menu copies the relative or the full path. Changed files in the Git tab have the same menu. Reads and saves stay inside the workspace folder: a path that leaves it, through `..` or a link, is refused, and `.git` is never written.

### Tabs and the editor

The bar at the top of the window is fstack's own: the logo, which goes to the home page, then the tabs, then the buttons that minimize, maximize and close the window. Drag its empty part to move the window, or double-click it to maximize. The window is never smaller than 800 by 560.

Tabs work as in a code editor: one for each workspace you open and one for each file you open from it. They stay open across restarts. The cross or a middle click closes a tab; a dot in place of the cross marks a file with unsaved edits, and closing it asks first, as does closing the window. A message typed and not sent waits in its workspace until fstack closes.

A file tab shows images as they are and binary files as a note. A text file opens in fstack's own editor: line numbers, highlighting by extension, Tab and Shift+Tab to indent or outdent the lines a selection touches (in the file's own indent), a new line keeping the indent of the one above, and completion (arrows to move, Enter or Tab to take one, Escape to close). Ctrl+S or Save writes the file. Lines keep the file's line endings; in a file that mixes them, each line keeps its own and a new one takes that of the line above. When the file changed on disk or was deleted since the edits began, Save says so and writes nothing: "Save over it" writes your text anyway (and makes a deleted file again), and "Discard my edits" takes what is on disk. Escape then Tab moves focus out of the editor.

Completion comes from the language server for the file's kind, the program a code editor asks for what is valid at the caret: the members of a value after `.`, `::` or `->`, the names in scope as you type a word, with an icon for each kind (function, variable, type, module, keyword). Ctrl+Space opens it anywhere. The server reads the editor's text, saved or not, and the rest of the folder from disk.

| Files                                       | Language server                                      |
| ------------------------------------------- | ---------------------------------------------------- |
| `.ts` `.tsx` `.js` `.jsx` `.mjs` `.cjs` ... | TypeScript 7's own (`npm install -g typescript`)     |
| `.py` `.pyi`                                | pyright (`npm install -g pyright`)                   |
| `.rs`                                       | rust-analyzer (`rustup component add rust-analyzer`) |
| `.go`                                       | gopls                                                |
| `.c` `.h` `.cpp` `.hpp` ...                 | clangd                                               |
| `.java`                                     | jdtls                                                |
| `.cs`                                       | csharp-ls                                            |
| `.kt`                                       | kotlin-language-server                               |
| `.swift`                                    | sourcekit-lsp                                        |
| `.dart`                                     | dart language-server                                 |
| `.lua`                                      | lua-language-server                                  |
| `.php`                                      | intelephense                                         |
| `.rb`                                       | solargraph                                           |

fstack ships none of these: it runs the ones it finds on your PATH, `tsc` for TypeScript, where a version before 7 has no server in it. It runs one server per workspace folder and kind of file, started when an editor first takes focus and stopped after 10 idle minutes, so later completions come from memory: TypeScript answers in a few milliseconds. While a word grows, its menu is filtered from the last answer without asking again. A kind of file with no server installed completes from the words already in the file. A server installed while fstack runs is used after fstack restarts.

A save goes through only if the file is as it was when the edits began. If an agent or another program changed it since, the tab says so and offers to save over it or to drop the edits. Files over 300 KB, or not UTF-8 text, open read only.

Right-click in the editor for the same menu as the file tree. With text selected it also puts just those lines in the message, as `path:10-20`, so an agent reads them without going through the whole file.

### Code graph

The code graph is a map of the workspace's code, so a session (or the same one after its context was compacted) finds where a feature lives, what it does and what a change to it touches without reading the whole folder. It has two layers:

- **Symbols** come from the code itself: every function, method, type and file, with its signature, the comment above it, what it calls, which types it uses and every place that uses it. fstack parses the files each time it is asked, on this machine, so there is nothing to build, nothing is saved and nothing goes stale. It reads Rust, TypeScript and JavaScript (with JSX), Python, Go, Java, C, C++, C#, PHP, Ruby, Lua and Luau, in the files git knows (or all of them outside git), and skips files over 1 MB and minified ones.
- **Nodes** are what sessions add: a named part of the code, such as a feature, module, flow or API, with what is known about it (one or more pieces of knowledge), the lines it covers (one span per file), and the nodes it links to. A node is a file in `.fstack/graph/<name>.json` in the workspace folder, so it goes into git with the code.

A call is matched with its definition by what the code says: the type before the name, the type a variable, field or return value is given, and the imports. When that leaves more than one candidate, fstack links none, and says how many calls to that name it could not place.

Sessions read and write the graph with the `fgraph` command, which fstack puts first on each session's PATH:

```
fgraph find cart discount          nodes and symbols that match the words, best first
fgraph show Cart.total             one symbol: signature, what it calls and uses, and what uses it, with lines
fgraph show src/cart.ts:12         the same for the symbol at that line
fgraph show cart-total             one node: where, what it is, its symbols, links to and from
fgraph file src/cart.ts            a file's nodes and symbols in order; with a line, those at that line
fgraph add cart-total --file src/cart.ts --lines 5-20 --know "Sums the cart" --link discount
fgraph rm cart-total --know 2      drop a piece of knowledge, a --file or a --link; no flags drops the node
fgraph check                       which nodes' lines are gone
```

The preambles tell every session to look in the graph before reading files, and, when its permission lets it edit, to add or update the nodes for code it writes and run `fgraph check` before it ends a turn that changed files. The orchestrator also gives workers the nodes and lines a task touches. `fgraph` works outside fstack too: it finds the graph from the folder it runs in.

Each span keeps the text of its first and last line. When lines move, after every turn and every save in the editor, fstack finds them again by that text and saves the new line numbers. A span whose first line or file is gone is stale: `fgraph` and the graph tab mark it in amber until a session points it at the right lines or removes it.

The network button in the Files tab opens the graph in a tab. Code that uses itself more than it uses the rest is a group, drawn as a circle with the name of the file or folder most of it is in; lines between circles say which groups use each other, and closer up each link is a line. A dot is a function, a type, a file (told apart by color) or a node, larger the more links it has. Tests are left out of the picture, and so are the symbols with the fewest links past 2,500; search finds both.

Drag to move, scroll to zoom, point at a dot for its name, and click it for its details: the signature, where it is (click to open the file at that line), what sessions know of it, what uses it, what it calls, and the tests that use it, each a click away. The search box lists the nodes and symbols that hold every word in their name, file, signature or knowledge. With nothing picked, the side lists the nodes and the groups: click a group to go to it.

### Alerts

When something needs you while the window is in the background (the team finished, a worker reported blocked or failed, a CLI may be waiting for input or went quiet, a session errored, the workspace paused, a batch waits for review), the window title counts it, like `(2) my workspace · fstack`, and so does the taskbar button, as a red badge over the app's icon (the number up to 9, then `9+`) that stays until you look at the window. Each failure alerts. "Finished" is left out while something raised during that busy stretch is still unseen, or a batch waits for review. Looking at the window clears the count and closes the notifications. The count is for the workspace that is open.

Desktop notifications are Windows toasts, off until you turn them on in General. There is one per workspace, replaced as more arrives, and a click on it brings the window forward. They carry only the workspace name and the reason, never message text.

## Composer

Type `/` at the start of a message for commands:

- fstack's own: `/stop` (this session), `/stop-all`, `/resume`, `/goal text`, `/task @owner title`, `/learn-my-flow [focus]` (see [Learned skills](#learned-skills)), `/interrogate [scope]` (see [Interrogate](#interrogate)). These run in the app and send nothing to a CLI as you typed it.
- The target session's CLI: for `claude`, its project, user and plugin commands and skills, plus the built-in commands it reported on its last turn in that folder; for `agy`, its skills. A message that starts with `/name` goes to `claude` or `agy` exactly as typed, so the CLI expands it, also as the first message of a session (the role instructions then go with the next message). `codex exec` does not run slash commands, so codex gets none here. agy takes a slash command only inline, so one over 24,000 characters is refused when you send it, and nothing runs.

A CLI command with the same name as one of fstack's (a project `/task`, say) is listed under the CLI too: picking it from the menu, or pressing Enter while it is highlighted, sends that message to the CLI. Typed by hand and sent without the menu, the name runs fstack's command. A slash command is for the CLI the menu showed: if the session switched CLI before you sent it, the send is refused, and if it switches before the turn starts (a fallback ending), the command is dropped with a note instead of reaching the other CLI as text.

Type `$` anywhere for the target CLI's skills and plugins. The menu inserts each CLI's own syntax: `$skill` for codex (plugins as `[@name](plugin://id)`), `/skill` for claude and agy. claude and agy expand a skill only at the start of a message, so one picked mid-text moves to the start; if the message already starts with a command, the skill goes in by name for the model to load. A codex skill picked from the menu, or typed in full and sent with Enter while the menu shows it, ties the message to codex like a slash command: if the session switches CLI first, the message is refused or dropped instead of reaching another CLI in syntax it does not read. A message with commands or skills for two CLIs is refused. Dropped messages, and messages still queued when you stop a session, stay out of the history a fresh orchestrator reads.

The paperclip attaches files; pasting or dropping files works too. Each file is saved to `.fstack/attachments/` in the workspace folder (`.fstack/` has a `.gitignore` that keeps them out of git), at most 20 MB, and the message lists their full paths, so a message still queued when the folder changes points at the right files. If `.fstack` or its `attachments` folder is a link that leads out of the workspace folder, nothing is written. All three CLIs read a file, images included, when a message names its path. An fstack command sends nothing, so attachments stay for the next message. Changing the workspace folder clears the ones not sent yet.

Limit: the codex plugin mention syntax comes from the codex binary and is untested.

## API agent

`api` is fstack's own small agent. It runs a model from a provider the user adds under Settings > Providers, so a workspace can use any service with an OpenAI-compatible `/chat/completions` endpoint (a local server or a hosted one) beside the three CLIs. It is the one place fstack calls a model API itself; the Claude API is never one of them.

- **A provider** has a name, a base URL (the part before `/chat/completions`, usually ending in `/v1`) and an optional API key, sent as `Authorization: Bearer`. The key is stored in `providers.json` in the data folder as plain text and never shown again; leaving the field blank when editing keeps it.
- **Models**: a provider lists its models by the ID the provider expects, each with an optional display name. Model fields show them as `Provider · Model` and store them as `<provider id>/<model id>`; an empty model means the first model of the first provider.
- **Efforts** are named per model, each with a JSON object merged into every request at that effort, such as `{"reasoning_effort":"high"}` or `{"temperature":0.2,"max_tokens":8000}`. A new effort starts as `{"reasoning_effort":"<name>"}`. A key set to `null` is left out of the request. A model with no efforts sends only what the provider defaults to.
- **A turn** runs as its own process (`fstack api-turn`), so stop, the hang watch, retries, fallbacks and usage work as they do for a CLI. It streams the reply, runs the tool calls the model asks for, and loops until the model answers without one. The system prompt is short: the tools, a few guidelines, the workspace's `AGENTS.md`, its skills in `.agents/skills/`, the date and the folder.
- **Tools** follow the permission: read only gets `read`, `grep`, `find` and `ls`; edit files adds `write` and `edit`, and `shell` when the workspace lists allowed commands, which it then runs only if a command starts with a listed one and has no `;`, `&`, `|`, `<`, `>`, backtick, `$`, parentheses or braces; full adds `shell` for any command and lets paths leave the workspace folder. Otherwise a path outside the folder, through a link or not, is refused, and so is a change to a file in `.git`. `shell` runs PowerShell on Windows and `sh` elsewhere, with a time limit.
- **History** for each conversation is kept in `api-sessions/<id>.json` in the data folder; the session's ID is that file's name, so later turns continue it and rotation starts a new one.

api has no slash commands, and images attached to a message do not reach it. Its `read` tool shows an image file (png, jpg, gif or webp, up to 5 MB) to the model as a message after the tool results. A model that refuses images, by answering a request that carries them with a client error other than 401, 403, 404, 408, 409 or 429, is asked once more with a note in place of each image, and gets notes instead of images for the rest of the turn. When no provider is set up, the orchestrator's preamble says api cannot run and a dispatch to it is refused.

## Skills

`skills/` holds skills that ship with fstack. Open a workspace's settings to install one: it is copied into the workspace folder where each CLI looks for project skills (`.claude/skills/` for claude, `.agents/skills/` for codex, agy and api).

- `cost-saver` cuts the tokens and tool calls a coding task needs without lowering the bar for done.
- `vidder` looks inside a video: its details, frames and contact sheets over the whole video or a window, and scene cuts, written to `.fstack/vidder/` in the workspace. A model that sees images opens the frames with its own image tool; one that does not runs `describe.py`, a small local vision model (Qwen3-VL-2B) that answers in text.
- `audier` turns speech in an audio or video file into a timestamped transcript, or subtitles, with Whisper models through faster-whisper, and maps where the sound is silent, quiet or loud. It runs `large-v3-turbo` on an NVIDIA GPU and `small` on a CPU.

vidder and audier are Python scripts run with `uv run`, which installs what each needs on first use; the models download once to the Hugging Face cache. Nothing leaves the machine. A session runs them at the Auto or Full permission, or with `uv run` in the workspace's allowed commands. The skills are embedded in the program. audier's faster-whisper is a git submodule in `skills/audier/vendor/`, so to build from source, clone fstack with `--recursive` or run `git submodule update --init`. An install copies a skill without git metadata or a bundled project's tests, benchmarks and docker files.

### Learned skills

`/learn-my-flow` turns your past chats into skills, so an agent can work the way you do and decide as you would where it can. Anything typed after it (say, `/learn-my-flow how I review`) goes along as a focus.

1. fstack gathers what you typed to coding agents on this machine, newest conversation first: every fstack workspace's messages, Claude Code's transcripts (`~/.claude/projects/`) and Codex's sessions (`~/.codex/sessions/`), from every project. Each message keeps the last 300 characters of the reply it answered, and your answers to an agent's multiple-choice questions count as messages. Conversations a program ran (`claude -p` and `codex exec`, which is how fstack runs both), Codex subagent threads, harness notes and compaction summaries are left out. agy keeps its history in a binary format and is left out. A message keeps its first 2,000 characters, a conversation its newest 12,000 and the whole history 150,000; API keys of common shapes (`sk-`, `ghp_`, `AKIA`, `xox`, `AIza`) are masked.
2. It writes that to `.fstack/learned/history.md` in the workspace folder, with a `.gitignore` of `*` there, and sends the session you typed to a message from the app asking it to draft skills from it in `.fstack/learned/<name>/SKILL.md`: `my-flow` for every task (how you scope, check, ship and want replies, and a "Deciding for them" section of the choices you make again and again), plus one skill per kind of work with habits of its own, each with a description of when it applies.
3. The drafts show up under Skills in the workspace's settings, marked Learned, beside fstack's own. Read them, edit them if you like, then install each into this workspace, or for every project: that copies it into `~/.claude/skills/`, `~/.agents/skills/` (codex) and `~/.gemini/config/skills/` (agy), which those CLIs read in any folder, inside fstack or not.

The command needs any permission but read only, since the session writes the skills. The history is read by that session's CLI, so it goes to the model provider behind it, like any file a session reads; nothing else leaves the machine. A learned skill with the same name as one of fstack's is hidden behind it. Limits: the api agent reads only the workspace's `.agents/skills/`, so a skill installed for every project does not reach it; and gathering reads the newest transcripts in full, which takes a few seconds.

## Settings and languages

The Settings button at the bottom of the sidebar opens a page of its own with four tabs:

- **General**: language, desktop alerts and the check for updates.
- **Appearance**: theme and text size.
- **Providers**: the model providers the api agent can use (see API agent).
- **New workspaces**: what a new workspace starts with: the main AI, the allowed CLIs, permission level, token budget, most workers and review. The create form starts from these and can still change them; existing workspaces stay as they are.

Providers are kept in `providers.json` and the other tabs' choices in `prefs.json`, both in the data folder (see Data).

Tab reaches the buttons, selects, pills, form cards and the sidebar and settings links, with a ring on the one that has focus; the arrow keys move within a group of pills and down a select's list, Enter takes the item the list is on, and Escape closes the list or a dialog. A small popover says what a control does when the pointer rests on it.

All UI text lives in `desktop/crates/core/locales.json`, with one block per language. To add a language, copy the `en` block and translate it, then add the language to `Locale` in `desktop/crates/core/src/locale.rs`. A test fails until every language has every key. System notices are stored as keys, so old history shows in whatever language is selected.

## Updates

fstack looks for a newer release on GitHub when its window opens and once a day while it stays open. It asks `api.github.com` (`GET /repos/mysbryce/fstack/releases/latest`, with `Accept: application/vnd.github+json` and `User-Agent: fstack`, nothing about you) and keeps the answer for an hour. A release that does not exist yet (404) or a check that fails gives no notice: a failure is one line in the log, and fstack does not ask again before the hour is up.

"Check for updates" in Settings, General turns the check off. It is on by default. With it off, fstack makes no network call of its own.

The release's tag, `v0.2.0` without its `v`, is compared as semver with the app's own version, the `version` in `desktop/Cargo.toml`. When it is newer, a slim bar above everything, Settings included, says "fstack 0.2.0 is out", with:

- **What's new**: the release notes, as Markdown, in a dialog, with a link to the release.
- **Update**: updates the app and restarts it (below). When it cannot, the bar shows the reason instead of the button.
- A close button. The bar stays away for that version and comes back for the next.

### Updating

fstack updates itself from the release's Windows build: `fstack-windows-x64.zip`, which holds `fstack.exe` and `fgraph.exe`, and `fstack-windows-x64.zip.sha256` beside it. It refuses, and shows the reason instead of the Update button, when:

- the release has no zip and checksum, or lists them anywhere but on the release's own GitHub address;
- any session in any workspace is running a turn. Stop them first. This is asked again once the download is done.

Otherwise it runs, in order:

1. Download the checksum and the zip into `fstack-update/` beside the program.
2. Compare the zip's SHA-256 with the checksum. A difference stops the update, and nothing is unpacked.
3. Unpack the two files and swap them in. Windows cannot overwrite a program that runs, but it can rename it: `fstack.exe` and `fgraph.exe` become `fstack.exe.old` and `fgraph.exe.old`, and the new files take their names.
4. Save every workspace, start the new `fstack.exe` hidden with the same arguments, and exit.

If step 1, 2 or 3 fails, the files are as they were (a failed swap puts back the ones it had moved) and the error names the step. If the new program cannot start in step 4, the files are put back too, and a window opens that says why, since the one that ran the update has closed; closing it ends the program. If going back fails, the error names the `.old` files to rename by hand. At every start the program deletes the `.old` files and `fstack-update/` beside it, waiting up to 5 seconds for the old program to exit. A release that breaks on start cannot be rolled back by the updater, which has already gone: unpack the old release's zip over the folder.

An installed fstack updates the same way, in the folder it was installed to. The release's installer, `fstack-setup-x64.exe`, plays no part in it. Run over an installed fstack, the installer replaces the program too. Like the uninstaller, it asks you to close fstack first, so that fstack can ask about unsaved edits. Windows' list of apps shows fstack without a version, since an update does not change that list.

Update opens a dialog that ticks the four steps above (download, check, replace, restart) and cannot be closed while it runs. When it succeeds the window closes by itself and the new program opens in its place. When it fails the dialog says why and the check is asked again when it closes.

`fstack update --check` prints what the update notice shows as one line of JSON, and `fstack update --apply` updates and restarts, with no window. They are for the checks of an update (below), and do not see turns that another fstack runs.

### Cutting a release

The version users run is the `version` in `desktop/Cargo.toml` at the tag, so it must equal the tag.

1. Set `version` in `desktop/Cargo.toml` to the new number, run `cargo check` in `desktop/` so that `Cargo.lock` follows, commit both, and push.
2. Build it with `powershell -File desktop/tools/release.ps1`. It builds `fstack.exe` and `fgraph.exe` in release mode, zips them as `fstack-windows-x64.zip` with its `.sha256`, and packs them into the installer, `fstack-setup-x64.exe`, all in `desktop/target/dist` (`-Out <folder>` puts them elsewhere). The installer is `desktop/tools/setup.iss`, compiled with Inno Setup: the script fetches its NuGet package once, checks its hash and keeps it in `desktop/target`.
3. Try it. Build a second copy with the version one higher (do not commit that) and another `-Out`, then run `node desktop/tools/update-e2e.ts <old folder> <new folder> <new version>` (Node 24 or newer). It updates the old program to the new one against a stand-in releases server on 127.0.0.1, and also tries a bad checksum, a swap that fails, and the clean-up at the next start. No window opens. `node desktop/tools/update-gui-e2e.ts <old folder> <new folder> <new version>` runs the same two builds through the real window, on a hidden desktop that nothing shows on: the notice appears, `desktop/tools/update-gui.ps1` presses Update, the old window closes and the new program opens its window without the notice. `powershell -File desktop/tools/setup-e2e.ps1 <folder>` installs the installer of that folder, installs it again, uninstalls it and checks that nothing is left, with no window; it stops when fstack is installed for your user already.
4. Tag the commit `vX.Y.Z` (semver, with the `v`) and push the tag: `git tag vX.Y.Z && git push origin vX.Y.Z`.
5. Make the release as a draft, with notes written as Markdown: `gh release create vX.Y.Z --draft --title "fstack X.Y.Z" --notes-file notes.md`. A draft or a pre-release is not the "latest release" GitHub reports, so it reaches no one yet.
6. Add the build from step 2 with `powershell -File desktop/tools/release.ps1 -Tag vX.Y.Z -Publish`, which builds again and uploads the installer, the zip and its checksum. It refuses when the tag is not `v` and the version. `-DryRun` prints the `gh` commands instead of running them.
7. Publish it: `gh release edit vX.Y.Z --draft=false`. From then on, every fstack that checks is offered it.

## Permissions

| Level      | claude                           | codex                                        | agy                              | api                                              |
| ---------- | -------------------------------- | -------------------------------------------- | -------------------------------- | ------------------------------------------------ |
| Read only  | default mode                     | `sandbox_mode=read-only`                     | `--mode plan`                    | read, grep, find, ls                             |
| Edit files | `--permission-mode acceptEdits`  | `sandbox_mode=workspace-write`               | `--mode accept-edits`            | adds write, edit, and shell for allowed commands |
| Auto       | `--permission-mode auto`         | `approvals_reviewer=auto_review`, below      | as Edit files                    | as Edit files                                    |
| Full       | `--dangerously-skip-permissions` | `--dangerously-bypass-approvals-and-sandbox` | `--dangerously-skip-permissions` | adds shell; paths may leave the folder           |

The CLIs have names of their own for the last two: Auto is claude's auto mode and codex's "approve for me", and Full is claude's bypass permissions, codex's full access and agy's turbo.

The level is the workspace's, for every session in it. Set it with the pill beside the send button, or in the workspace's settings. A turn already running keeps the level it started with. Full access is drawn in red, and picking it, for a workspace or for what new ones start with, first asks you to accept the risk.

Codex runs with `approval_policy=never` at every level but Auto, because nobody is there to approve a prompt. In Edit files mode, nobody can approve anything: `agy` refuses every shell command, and `claude` refuses whatever needs approval, such as running tests, a web search or an MCP tool.

At Auto, the CLI's own reviewer answers those prompts. claude decides on each tool call itself. codex gets `approval_policy=on-request`, `approvals_reviewer=auto_review` and `sandbox_mode=workspace-write`, which is what its `--approve-for-me` sets, and `codex exec resume` does not take that flag. agy has an auto mode only on Windows 11 24H2 and api has none, so both work as at Edit files.

What no reviewer allows, the orchestrator decides for you. `permission="full"` on a dispatch runs that one turn at Full:

```
<dispatch to="db" permission="full">
Run the migration with `npx prisma migrate dev` and report the new tables.
</dispatch>
```

It uses this when a worker reports a refusal of something its task needs, and from the start for an agy or api worker that has to run commands. The feed notes each such turn, and in Review the dispatch has a "Full access" chip. Only a workspace at Auto takes it: at Read only and Edit files the app refuses the reply, since only you can allow more than you set. Lowering the level holds for turns that are still queued.

The orchestrator is told the level at the start of a conversation and again when you change it. At Read only and Edit files it is also told where you can raise it, so when a refusal stops the work it asks for that and not for a change to a CLI's own settings files.

At Edit files and Auto, a workspace can list commands agents may run without approval, one per line, such as `npm test` or `git status`. A command that starts with a listed one runs:

- claude gets `--allowedTools` with `Bash(npm test:*)` and `PowerShell(npm test:*)` for each line, since it runs commands with PowerShell on Windows.
- agy gets `--settings` with `{"permissions":{"allow":["command(npm test)"]}}`, for that run only; its settings files are not changed.
- codex already runs any command inside its workspace-write sandbox, without network, so the list changes nothing for it.

Every level allows `fgraph` without approval: Read only gets `fgraph find`, `fgraph show` and `fgraph file`, and Edit files and Auto get all of `fgraph`, so sessions keep the code graph even when they may run nothing else. The api agent at Read only gets its shell for those three alone.

Each line is a plain command and its arguments: parentheses, `*`, `;`, `&`, `|`, `<`, `>`, a backtick, `$`, quotes and `\` are refused, so a line cannot widen its own rule. Both CLIs refuse a compound command such as `npm test && rm x` even when its first part is listed. Use Auto or Full when a session must run anything else.

## Data

Everything fstack keeps is in its data folder: `%APPDATA%\fstack` on Windows, or the folder that `FSTACK_DATA` names.

- `workspaces/*.json`: workspaces and their history. Deleting a workspace removes only that file, never anything in its folder. A file that cannot be read is named in the sidebar and left as it is.
- `providers.json`: the providers with their API keys. `api-sessions/`: the api agent's conversations.
- `prefs.json`: the choices made in Settings. `tabs.json`: the open tabs.
- `cli-commands.json`: the command names claude last reported in each folder, for the composer menu.
- `bin/`: the `fgraph` command that sessions run.

Attached files stay in each workspace folder under `.fstack/attachments/`, which `.fstack/.gitignore` keeps out of git; the code graph in `.fstack/graph/` goes in.

fstack was a web app before its first release. Its `data/` folder holds the same files, so naming that folder in `FSTACK_DATA`, or copying what is in it to `%APPDATA%\fstack`, carries its workspaces over. One copy of fstack uses a data folder at a time: a second one says that fstack is already open, and closes.

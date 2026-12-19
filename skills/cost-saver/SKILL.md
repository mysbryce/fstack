---
name: cost-saver
description: Work on this project with fewer tokens and tool calls while still hitting the target. Use at the start of every coding task here (bug fix, feature, refactor, tests, review, or a question about the code), even small ones. Covers finding code without reading everything, batching tool calls, small diffs, cheap but complete verification, a short project notes file, and short reports.
---

# Cost saver

Read this file once, whole. It is short on purpose.

Every tool call starts a new turn that re-sends the whole conversation (often 10-30k tokens), while a 100-line file costs about 1k. So the biggest saving is fewer turns, then less noise per turn. Never buy savings with correctness: a wrong result costs a full redo.

## Gather in few turns

- First command: read `.agents/notes.md` if it exists, list the files, and grep for the symbols, errors or test names in the task. The notes hold what earlier sessions learned; check a claim against the code before you edit based on it.
- Then read everything the search points to in one go: several files in one shell command (`cat a b c`, `Get-Content a,b,c`) or parallel tool calls if your harness allows them. A read tool that takes one file per call costs one turn per file. Read small files whole. Use line ranges only for big files: several slices of a small file over several turns cost more than one full read.
- Skip bulky files the task is not about: data and fixture files, lockfiles, build output, vendored code, logs, changelogs.
- Don't re-read what is already in context unless it changed. Keep command output short: quiet flags, `head`/`tail`, filter for failures.

## Change the minimum

- Know your target in one line: what must be true when you are done. Stop when it is true.
- Make the smallest diff that fully solves the task. Fix the root cause once, in shared code, and grep its callers. Follow existing patterns.
- No unrelated refactors, renames, reformatting, extra options or unrequested docs.
- When the change is clear, make all edits before testing, in one multi-file patch if your edit tool supports it. Don't narrate between steps.

## Verify, always

- Add or update a test for each new behavior and for the bug you fixed.
- Run the focused tests and, if they pass, the full suite, in one command (for example `node --test test/x.test.ts && npm test`, `pytest tests/test_x.py && pytest -q`). Skip the full suite only if it is slow and the user did not ask for it, and say so.
- On failure, read the failing assertion and its stack frame, not the whole log.

## Finish

- Create or update `.agents/notes.md` with only what a future session would otherwise rediscover: how to run tests, where the main pieces live, non-obvious gotchas. Under 20 lines, no log of this task.
- Report in a few lines from what you already know: files changed, how you verified (command and result), anything left open. Don't run listing or diff commands just to write the report.

Never trade away correctness, verification, security, error handling, or anything the user asked for. If you are unsure whether a read matters for correctness, read it.

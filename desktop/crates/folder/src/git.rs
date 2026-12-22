//! The Git tab: the repository's overview, one commit or stash as a patch, and every change the tab can ask for.

use crate::changes::current;
use crate::exec::{GROUP, Run, chunks, git, git_with, with};
use fstack_core::{GitBranch, GitCommit, GitOp, GitOverview, Param, Params, RepoState, Stash};
use serde_json::Value;
use std::path::Path;
use std::time::Duration;
use std::{error::Error, fmt};

const MAX_SHOW: usize = 300_000;
const NET: Duration = Duration::from_secs(120);
// Long, since a commit hook may run the whole test suite.
const LOCAL: Duration = Duration::from_secs(600);

/// A refused or failed git action, as a message key the page translates (`fstack_core::translate`).
#[derive(Debug, Clone, PartialEq)]
pub struct GitError {
    pub key: &'static str,
    pub params: Params,
}

impl GitError {
    fn new(key: &'static str) -> Self {
        GitError {
            key,
            params: Params::new(),
        }
    }

    fn with(mut self, name: &str, value: impl Into<Param>) -> Self {
        self.params.insert(name.to_owned(), value.into());
        self
    }
}

impl fmt::Display for GitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.key)
    }
}

impl Error for GitError {}

fn empty(state: RepoState) -> GitOverview {
    GitOverview {
        state,
        branch: None,
        head: String::new(),
        upstream: None,
        ahead: 0,
        behind: 0,
        merging: false,
        branches: vec![],
        remotes: vec![],
        stashes: vec![],
        log: vec![],
    }
}

/// The number after `key` in "ahead 2, behind 1".
fn count_after(s: &str, key: &str) -> Option<u32> {
    let rest = &s[s.find(key)? + key.len()..];
    let digits = &rest[..rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len())];
    digits.parse().ok()
}

/// One line of `for-each-ref` in the format `overview` asks for.
fn parse_branch(line: &str) -> Option<GitBranch> {
    let mut f = line.split('\0');
    let (r#ref, name, sha, upstream, track, at, mark, subject) = (
        f.next()?,
        f.next()?,
        f.next(),
        f.next(),
        f.next(),
        f.next(),
        f.next(),
        f.next(),
    );
    // origin/HEAD only points at another remote branch.
    if name.is_empty() || r#ref.ends_with("/HEAD") {
        return None;
    }
    let track = track.unwrap_or("");
    Some(GitBranch {
        name: name.to_owned(),
        remote: r#ref.starts_with("refs/remotes/"),
        current: mark == Some("*"),
        sha: sha.unwrap_or("").to_owned(),
        subject: subject.unwrap_or("").to_owned(),
        at: at.and_then(|a| a.parse::<u64>().ok()).unwrap_or(0) * 1000,
        upstream: upstream.filter(|u| !u.is_empty()).map(str::to_owned),
        ahead: count_after(track, "ahead "),
        behind: count_after(track, "behind "),
        gone: (track == "gone").then_some(true),
    })
}

/// The records of a `--format` that ends each with \x1e, or none when the command failed (no history yet).
fn records(r: &Run) -> Vec<&str> {
    if r.code != 0 {
        return vec![];
    }
    r.out
        .split('\x1e')
        .map(|x| x.strip_prefix('\n').unwrap_or(x))
        .filter(|x| !x.is_empty())
        .collect()
}

pub async fn overview(cwd: &Path) -> GitOverview {
    let top = git(cwd, &["rev-parse", "--show-toplevel"]).await;
    if top.missing {
        return empty(RepoState::Nogit);
    }
    if top.code != 0 {
        return empty(RepoState::Norepo);
    }
    let fmt = "--format=%(refname)%00%(refname:short)%00%(objectname:short)%00%(upstream:short)%00%(upstream:track,nobracket)%00%(committerdate:unix)%00%(HEAD)%00%(subject)";
    let refs_args = ["for-each-ref", fmt, "refs/heads", "refs/remotes"];
    let (sym, head, refs, log, stash, merge, remotes) = tokio::join!(
        git(cwd, &["symbolic-ref", "--short", "-q", "HEAD"]),
        git(cwd, &["rev-parse", "--short", "-q", "--verify", "HEAD"]),
        git(cwd, &refs_args),
        // Fails before the first commit: no history yet.
        git(
            cwd,
            &["log", "-n", "50", "--format=%H%x00%h%x00%an%x00%at%x00%D%x00%s%x1e"]
        ),
        git(cwd, &["stash", "list", "--format=%gd%x00%s%x1e"]),
        git(cwd, &["rev-parse", "-q", "--verify", "MERGE_HEAD"]),
        git(cwd, &["remote"]),
    );
    let branches: Vec<GitBranch> = refs.out.split('\n').filter_map(parse_branch).collect();
    let branch = (sym.code == 0).then(|| sym.out.trim().to_owned());
    let mine = branches.iter().find(|b| !b.remote && Some(&b.name) == branch.as_ref());
    GitOverview {
        state: RepoState::Ok,
        head: if head.code == 0 {
            head.out.trim().to_owned()
        } else {
            String::new()
        },
        upstream: mine.and_then(|b| b.upstream.clone()),
        ahead: mine.and_then(|b| b.ahead).unwrap_or(0),
        behind: mine.and_then(|b| b.behind).unwrap_or(0),
        merging: merge.code == 0,
        remotes: remotes
            .out
            .split('\n')
            .map(|x| x.trim().to_owned())
            .filter(|x| !x.is_empty())
            .collect(),
        stashes: records(&stash)
            .into_iter()
            .map(|x| {
                let mut f = x.split('\0');
                Stash {
                    r#ref: f.next().unwrap_or("").to_owned(),
                    subject: f.next().unwrap_or("").to_owned(),
                }
            })
            .collect(),
        log: records(&log)
            .into_iter()
            .map(|x| {
                let mut f = x.split('\0').map(str::to_owned);
                let mut next = || f.next().unwrap_or_default();
                let (sha, short, author, at, refs, subject) = (next(), next(), next(), next(), next(), next());
                GitCommit {
                    sha,
                    short,
                    author,
                    at: at.parse::<u64>().unwrap_or(0) * 1000,
                    refs,
                    subject,
                }
            })
            .collect(),
        branch,
        branches,
    }
}

/// `^[0-9a-f]{7,40}$`.
fn is_sha(s: &str) -> bool {
    (7..=40).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// `^stash@\{\d+\}$`.
fn is_stash(s: &str) -> bool {
    s.strip_prefix("stash@{")
        .and_then(|r| r.strip_suffix('}'))
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

#[derive(Debug, PartialEq)]
pub struct Shown {
    pub text: String,
    pub truncated: bool,
}

/// One commit, or one stash, as a patch with its file list on top.
pub async fn show(cwd: &Path, r#ref: &str) -> Result<Shown, GitError> {
    let flags = ["--no-ext-diff", "--no-textconv", "--no-color", "-M"];
    let run = if is_stash(r#ref) {
        let args =
            ["stash", "show"]
                .into_iter()
                .chain(flags)
                .chain(["--include-untracked", "--stat", "--patch", r#ref]);
        git_with(cwd, &args.collect::<Vec<_>>(), MAX_SHOW, None).await
    } else if is_sha(r#ref) {
        let tail = [
            "--stat",
            "--patch",
            "--format=%H%nAuthor: %an <%ae>%nDate: %aD%n%n%B",
            r#ref,
            "--",
        ];
        let args = ["show"].into_iter().chain(flags).chain(tail);
        git_with(cwd, &args.collect::<Vec<_>>(), MAX_SHOW, None).await
    } else {
        return Err(GitError::new("err.gitRef").with("ref", r#ref));
    };
    if run.code != 0 {
        return Err(failed(&run));
    }
    Ok(Shown {
        text: run.out,
        truncated: run.cut,
    })
}

fn failed(r: &Run) -> GitError {
    // The end says why; long output (a hook's log) keeps only its last part.
    let said = [r.err.trim(), r.out.trim()]
        .into_iter()
        .find(|s| !s.is_empty())
        .map_or_else(|| format!("git exited with {}", r.code), str::to_owned);
    let skip = said.chars().count().saturating_sub(2000);
    GitError::new("err.gitFailed").with("message", said.chars().skip(skip).collect::<String>())
}

async fn run(cwd: &Path, args: &[&str], timeout: Duration) -> Result<Run, GitError> {
    let r = git_with(cwd, args, 8_000_000, Some(timeout)).await;
    if r.missing {
        return Err(GitError::new("err.gitMissing"));
    }
    if r.code != 0 {
        return Err(failed(&r));
    }
    Ok(r)
}

/// Changes that rewrite files on disk: refused while a CLI may be writing the same files.
fn touches_files(op: &GitOp) -> bool {
    use GitOp::*;
    matches!(
        op,
        Discard { .. }
            | Switch { .. }
            | Merge { .. }
            | AbortMerge
            | Pull
            | Stash { .. }
            | StashApply { .. }
            | StashPop { .. }
            | Revert { .. }
    )
}

/// A new branch name: git's own rule, and never one that reads as an option.
async fn new_name(cwd: &Path, name: &str) -> Result<String, GitError> {
    let n = crate::js::trim(name);
    if n.is_empty()
        || n.starts_with('-')
        || n.chars().count() > 200
        || git(cwd, &["check-ref-format", "--branch", n]).await.code != 0
    {
        return Err(GitError::new("err.gitName").with("name", n));
    }
    Ok(n.to_owned())
}

/// A string field of a request body, cut to `max` characters; anything else is empty.
fn text(v: Option<&Value>, max: usize) -> String {
    v.and_then(Value::as_str)
        .map_or_else(String::new, |s| s.chars().take(max).collect())
}

/// Reads an action from the request body: anything it does not know is refused.
pub fn parse_op(b: &Value) -> Result<GitOp, GitError> {
    let paths = || -> Vec<String> {
        b.get("paths")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|p| p.as_str().map(str::to_owned))
            .collect()
    };
    let flag = |k: &str| Some(b.get(k) == Some(&Value::Bool(true)));
    let op = b.get("op").and_then(Value::as_str).unwrap_or("");
    let t = |k: &str, max: usize| text(b.get(k), max);
    Ok(match op {
        "init" => GitOp::Init,
        "stageAll" => GitOp::StageAll,
        "unstageAll" => GitOp::UnstageAll,
        "abortMerge" => GitOp::AbortMerge,
        "fetch" => GitOp::Fetch,
        "pull" => GitOp::Pull,
        "push" => GitOp::Push,
        "stage" | "unstage" | "discard" => {
            let paths = paths();
            if paths.is_empty() {
                return Err(GitError::new("err.gitPath").with("path", ""));
            }
            match op {
                "stage" => GitOp::Stage { paths },
                "unstage" => GitOp::Unstage { paths },
                _ => GitOp::Discard { paths },
            }
        }
        "commit" => GitOp::Commit {
            message: t("message", 20_000),
            amend: flag("amend"),
            all: flag("all"),
        },
        "switch" => GitOp::Switch {
            branch: t("branch", 300),
        },
        "merge" => GitOp::Merge {
            branch: t("branch", 300),
        },
        "branch" => GitOp::Branch {
            name: t("name", 300),
            from: b.get("from").map(|f| text(Some(f), 300)),
            switch: flag("switch"),
        },
        "deleteBranch" => GitOp::DeleteBranch {
            branch: t("branch", 300),
            force: flag("force"),
        },
        "renameBranch" => GitOp::RenameBranch {
            branch: t("branch", 300),
            name: t("name", 300),
        },
        "stash" => GitOp::Stash {
            message: Some(t("message", 500)),
        },
        "stashApply" => GitOp::StashApply { r#ref: t("ref", 50) },
        "stashPop" => GitOp::StashPop { r#ref: t("ref", 50) },
        "stashDrop" => GitOp::StashDrop { r#ref: t("ref", 50) },
        "revert" => GitOp::Revert { sha: t("sha", 50) },
        // What the page would print for the value, as `String(op)` does.
        _ => {
            let said = match b.get("op") {
                None => "undefined".to_owned(),
                Some(Value::String(s)) => s.clone(),
                Some(v) => v.to_string(),
            };
            return Err(GitError::new("err.gitOp").with("op", said));
        }
    })
}

/// Pathspec magic such as ":(top)" off: a path is only ever that path.
const LIT: &str = "--literal-pathspecs";

fn read_failed(e: std::io::Error) -> GitError {
    GitError::new("err.gitFailed").with("message", e.to_string())
}

/// Whether the last commit has this file, so that discarding its change brings it back. In a conflict the status does
/// not say: both sides may have added it.
async fn in_head(cwd: &Path, f: &fstack_core::FileChange) -> bool {
    match f.conflict {
        Some(true) => git(cwd, &["cat-file", "-e", &format!("HEAD:./{}", f.path)]).await.code == 0,
        _ => f.kind != fstack_core::ChangeKind::Added,
    }
}

/// Runs one action in the workspace folder. Names, refs and paths must be ones the repository has now (a path: one
/// `git status` lists), so nothing a request makes up reaches git as an option or a pathspec. `busy`: a CLI is running.
pub async fn run_op(cwd: &Path, op: &GitOp, busy: bool) -> Result<(), GitError> {
    if busy && touches_files(op) {
        return Err(GitError::new("err.gitBusy"));
    }
    if matches!(op, GitOp::Init) {
        run(cwd, &["init", "-q"], LOCAL).await?;
        return Ok(());
    }
    let o = overview(cwd).await;
    match o.state {
        RepoState::Nogit => return Err(GitError::new("err.gitMissing")),
        RepoState::Norepo => return Err(GitError::new("err.gitNoRepo")),
        RepoState::Ok => {}
    }
    let local = |name: &str| o.branches.iter().find(|b| !b.remote && b.name == name);
    let any_branch = |name: &str| {
        o.branches
            .iter()
            .find(|b| b.name == name)
            .ok_or_else(|| GitError::new("err.gitBranch").with("name", name))
    };
    // One run of git with the pathspec rule on and `rest` after it.
    let lit = |rest: &[&'static str]| -> Vec<&'static str> { [LIT].into_iter().chain(rest.iter().copied()).collect() };

    match op {
        GitOp::Stage { paths } | GitOp::Unstage { paths } | GitOp::Discard { paths } => {
            let files = current(cwd).await.map_err(read_failed)?.files;
            let mut picked = Vec::new();
            for p in paths {
                let f: Vec<_> = files.iter().filter(|x| &x.path == p).collect();
                if f.is_empty() {
                    return Err(GitError::new("err.gitPath").with("path", p.as_str()));
                }
                picked.extend(f);
            }
            match op {
                GitOp::Stage { .. } => {
                    for part in chunks(paths, GROUP) {
                        run(cwd, &with(&lit(&["add", "-A", "--"]), part), LOCAL).await?;
                    }
                }
                GitOp::Unstage { .. } => {
                    // A rename is undone by naming both of its paths.
                    let mut all: Vec<&String> = Vec::new();
                    for p in picked.iter().flat_map(|f| f.from.iter().chain([&f.path])) {
                        if !all.contains(&p) {
                            all.push(p);
                        }
                    }
                    for part in chunks(&all, GROUP) {
                        // Before the first commit there is no HEAD to restore from: take the files out of the index instead.
                        let head: &[&'static str] = if o.head.is_empty() {
                            &["rm", "--cached", "-r", "-q", "--"]
                        } else {
                            &["restore", "--staged", "--"]
                        };
                        run(cwd, &with(&lit(head), part), LOCAL).await?;
                    }
                }
                _ => {
                    for f in picked {
                        let p = f.path.as_str();
                        if f.kind == fstack_core::ChangeKind::Untracked {
                            run(cwd, &[LIT, "clean", "-f", "-q", "--", p], LOCAL).await?;
                        } else if o.head.is_empty() || !in_head(cwd, f).await {
                            run(cwd, &[LIT, "rm", "-f", "-q", "--", p], LOCAL).await?;
                        } else if let Some(from) = &f.from {
                            run(
                                cwd,
                                &[LIT, "restore", "--source=HEAD", "--staged", "--worktree", "--", from],
                                LOCAL,
                            )
                            .await?;
                            run(cwd, &[LIT, "rm", "-f", "-q", "--ignore-unmatch", "--", p], LOCAL).await?;
                        } else {
                            run(
                                cwd,
                                &[LIT, "restore", "--source=HEAD", "--staged", "--worktree", "--", p],
                                LOCAL,
                            )
                            .await?;
                        }
                    }
                }
            }
        }
        GitOp::StageAll => {
            run(cwd, &[LIT, "add", "-A", "--", "."], LOCAL).await?;
        }
        GitOp::UnstageAll => {
            run(cwd, &[LIT, "reset", "-q", "--", "."], LOCAL).await?;
        }
        GitOp::Commit { message, amend, all } => {
            let message = crate::js::trim(message);
            let amend = *amend == Some(true);
            if message.is_empty() && !amend {
                return Err(GitError::new("err.gitMessage"));
            }
            if *all == Some(true) {
                run(cwd, &[LIT, "add", "-A", "--", "."], LOCAL).await?;
            }
            let mut args = vec!["commit", "-q"];
            if amend {
                args.push("--amend");
            }
            args.extend(if message.is_empty() {
                vec!["--no-edit"]
            } else {
                vec!["-m", message]
            });
            run(cwd, &args, LOCAL).await?;
        }
        GitOp::Switch { branch } => {
            let b = any_branch(branch)?;
            if b.current {
                return Ok(());
            }
            if !b.remote {
                run(cwd, &["switch", "-q", &b.name], LOCAL).await?;
                return Ok(());
            }
            // A remote branch: its local copy, made to follow it the first time.
            let name = o
                .remotes
                .iter()
                .find_map(|r| b.name.strip_prefix(&format!("{r}/")))
                .unwrap_or(&b.name);
            if local(name).is_some() {
                run(cwd, &["switch", "-q", name], LOCAL).await?;
            } else {
                let name = new_name(cwd, name).await?;
                run(cwd, &["switch", "-q", "-c", &name, "--track", &b.name], LOCAL).await?;
            }
        }
        GitOp::Branch { name, from, switch } => {
            let name = new_name(cwd, name).await?;
            if local(&name).is_some() {
                return Err(GitError::new("err.gitExists").with("name", name));
            }
            let from = match from.as_deref().filter(|f| !f.is_empty()) {
                Some(f) if is_sha(f) => Some(f),
                Some(f) => Some(any_branch(f)?.name.as_str()),
                None => None,
            };
            let head: &[&str] = if *switch == Some(true) {
                &["switch", "-q", "-c"]
            } else {
                &["branch"]
            };
            let args: Vec<&str> = head.iter().copied().chain([name.as_str()]).chain(from).collect();
            run(cwd, &args, LOCAL).await?;
        }
        GitOp::DeleteBranch { branch, force } => {
            let b = local(branch).ok_or_else(|| GitError::new("err.gitBranch").with("name", branch.as_str()))?;
            if b.current {
                return Err(GitError::new("err.gitCurrent"));
            }
            run(
                cwd,
                &["branch", if *force == Some(true) { "-D" } else { "-d" }, &b.name],
                LOCAL,
            )
            .await?;
        }
        GitOp::RenameBranch { branch, name } => {
            let b = local(branch).ok_or_else(|| GitError::new("err.gitBranch").with("name", branch.as_str()))?;
            let name = new_name(cwd, name).await?;
            if local(&name).is_some() {
                return Err(GitError::new("err.gitExists").with("name", name));
            }
            run(cwd, &["branch", "-m", &b.name, &name], LOCAL).await?;
        }
        GitOp::Merge { branch } => {
            let b = any_branch(branch)?;
            if b.current {
                return Err(GitError::new("err.gitCurrent"));
            }
            run(cwd, &["merge", "--no-edit", &b.name], LOCAL).await?;
        }
        GitOp::AbortMerge => {
            run(cwd, &["merge", "--abort"], LOCAL).await?;
        }
        GitOp::Fetch => {
            if o.remotes.is_empty() {
                return Err(GitError::new("err.gitNoRemote"));
            }
            run(cwd, &["fetch", "--all", "--prune"], NET).await?;
        }
        GitOp::Pull => {
            if o.upstream.is_none() {
                return Err(GitError::new("err.gitNoUpstream"));
            }
            run(cwd, &["pull", "--no-edit"], NET).await?;
        }
        GitOp::Push => {
            let Some(branch) = &o.branch else {
                return Err(GitError::new("err.gitDetached"));
            };
            if o.upstream.is_some() {
                run(cwd, &["push"], NET).await?;
                return Ok(());
            }
            // First push of this branch: to origin (or the only remote), and follow it from now on.
            let remote = o.remotes.iter().find(|r| *r == "origin").or(o.remotes.first());
            let Some(remote) = remote else {
                return Err(GitError::new("err.gitNoRemote"));
            };
            run(cwd, &["push", "-u", remote, branch], NET).await?;
        }
        GitOp::Stash { message } => {
            let message = message.as_deref().map(crate::js::trim).filter(|m| !m.is_empty());
            let mut args = vec!["stash", "push", "--include-untracked"];
            args.extend(message.into_iter().flat_map(|m| ["-m", m]));
            run(cwd, &args, LOCAL).await?;
        }
        GitOp::StashApply { r#ref } | GitOp::StashPop { r#ref } | GitOp::StashDrop { r#ref } => {
            if !o.stashes.iter().any(|s| &s.r#ref == r#ref) {
                return Err(GitError::new("err.gitRef").with("ref", r#ref.as_str()));
            }
            let verb = match op {
                GitOp::StashApply { .. } => "apply",
                GitOp::StashPop { .. } => "pop",
                _ => "drop",
            };
            run(cwd, &["stash", verb, "-q", r#ref], LOCAL).await?;
        }
        GitOp::Revert { sha } => {
            if !is_sha(sha) {
                return Err(GitError::new("err.gitRef").with("ref", sha.as_str()));
            }
            run(cwd, &["revert", "--no-edit", sha], LOCAL).await?;
        }
        GitOp::Init => unreachable!("handled before the repository is read"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{git as g, write};
    use serde_json::json;
    use std::fs;

    async fn op(dir: &Path, body: Value, busy: bool) -> Result<(), GitError> {
        run_op(dir, &parse_op(&body)?, busy).await
    }

    async fn refused(dir: &Path, body: Value) -> &'static str {
        op(dir, body, false).await.unwrap_err().key
    }

    fn lines(s: &str) -> Vec<&str> {
        s.lines().collect()
    }

    #[tokio::test]
    async fn stage_commit_branches_merge_stash_revert_and_what_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        assert_eq!(overview(dir).await.state, RepoState::Norepo);
        op(dir, json!({ "op": "init" }), false).await.unwrap();
        g(dir, &["config", "user.email", "t@t"]);
        g(dir, &["config", "user.name", "t"]);
        write(dir, "a.txt", "one\n");
        write(dir, "[ab].txt", "glob name\n");
        let o = overview(dir).await;
        assert_eq!((o.state, o.head.as_str(), o.log.len()), (RepoState::Ok, "", 0));

        op(dir, json!({ "op": "stage", "paths": ["a.txt"] }), false)
            .await
            .unwrap();
        // Before the first commit, unstaging takes the file out of the index.
        op(dir, json!({ "op": "unstage", "paths": ["a.txt"] }), false)
            .await
            .unwrap();
        assert!(lines(&g(dir, &["status", "--porcelain"])).contains(&"?? a.txt"));
        assert_eq!(
            refused(dir, json!({ "op": "commit", "message": "  " })).await,
            "err.gitMessage"
        );
        op(dir, json!({ "op": "commit", "message": "first", "all": true }), false)
            .await
            .unwrap();
        let o = overview(dir).await;
        assert_eq!(o.log[0].subject, "first");
        let main = o.branch.clone().unwrap();
        // A path git status does not list is refused; a pathspec-looking name is only that file.
        assert_eq!(
            refused(dir, json!({ "op": "stage", "paths": ["nope.txt"] })).await,
            "err.gitPath"
        );
        write(dir, "[ab].txt", "changed\n");
        write(dir, "a.txt", "two\n");
        // As a glob, "[ab].txt" would stage a.txt too.
        op(dir, json!({ "op": "stage", "paths": ["[ab].txt"] }), false)
            .await
            .unwrap();
        let status = g(dir, &["status", "--porcelain"]);
        assert!(lines(&status).contains(&"M  [ab].txt") && lines(&status).contains(&" M a.txt"));

        // Busy: anything that rewrites files waits; staging does not.
        assert_eq!(
            op(dir, json!({ "op": "discard", "paths": ["a.txt"] }), true)
                .await
                .unwrap_err()
                .key,
            "err.gitBusy"
        );
        op(dir, json!({ "op": "discard", "paths": ["a.txt", "[ab].txt"] }), false)
            .await
            .unwrap();
        assert_eq!(
            fs::read_to_string(dir.join("a.txt")).unwrap().replace('\r', ""),
            "one\n"
        );
        assert_eq!(g(dir, &["status", "--porcelain"]), "");

        // Branch names: git's rule, never an option, never one that exists.
        assert_eq!(
            refused(dir, json!({ "op": "branch", "name": "-D" })).await,
            "err.gitName"
        );
        assert_eq!(
            refused(dir, json!({ "op": "branch", "name": "a..b" })).await,
            "err.gitName"
        );
        assert_eq!(
            refused(dir, json!({ "op": "branch", "name": main })).await,
            "err.gitExists"
        );
        op(dir, json!({ "op": "branch", "name": "feature", "switch": true }), false)
            .await
            .unwrap();
        write(dir, "f.txt", "feature\n");
        op(
            dir,
            json!({ "op": "commit", "message": "feature work", "all": true }),
            false,
        )
        .await
        .unwrap();
        op(dir, json!({ "op": "switch", "branch": main }), false).await.unwrap();
        assert_eq!(
            refused(dir, json!({ "op": "switch", "branch": "--orphan" })).await,
            "err.gitBranch"
        );
        op(dir, json!({ "op": "merge", "branch": "feature" }), false)
            .await
            .unwrap();
        assert!(dir.join("f.txt").exists());
        op(
            dir,
            json!({ "op": "renameBranch", "branch": "feature", "name": "done" }),
            false,
        )
        .await
        .unwrap();
        assert_eq!(
            refused(dir, json!({ "op": "deleteBranch", "branch": main })).await,
            "err.gitCurrent"
        );
        op(dir, json!({ "op": "deleteBranch", "branch": "done" }), false)
            .await
            .unwrap();
        let o = overview(dir).await;
        assert_eq!(
            o.branches.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(),
            [main.as_str()]
        );

        // Stash keeps untracked files too, and comes back.
        write(dir, "wip.txt", "wip\n");
        op(dir, json!({ "op": "stash", "message": "half done" }), false)
            .await
            .unwrap();
        assert!(!dir.join("wip.txt").exists());
        let o = overview(dir).await;
        assert_eq!(o.stashes.len(), 1);
        assert!(o.stashes[0].subject.contains("half done"));
        assert!(show(dir, &o.stashes[0].r#ref).await.unwrap().text.contains("wip.txt"));
        op(dir, json!({ "op": "stashPop", "ref": o.stashes[0].r#ref }), false)
            .await
            .unwrap();
        assert!(dir.join("wip.txt").exists());
        assert_eq!(
            refused(dir, json!({ "op": "stashDrop", "ref": "stash@{5}" })).await,
            "err.gitRef"
        );
        fs::remove_file(dir.join("wip.txt")).unwrap();

        // Revert and show take a hash, nothing else.
        let last = overview(dir).await.log[0].clone();
        assert!(show(dir, &last.sha).await.unwrap().text.contains("f.txt"));
        assert_eq!(show(dir, "--output=x").await.unwrap_err().key, "err.gitRef");
        op(dir, json!({ "op": "revert", "sha": last.sha }), false)
            .await
            .unwrap();
        assert!(!dir.join("f.txt").exists());
        // No remote: fetch and push say so instead of failing inside git.
        assert_eq!(refused(dir, json!({ "op": "push" })).await, "err.gitNoRemote");
        assert_eq!(refused(dir, json!({ "op": "pull" })).await, "err.gitNoUpstream");
        assert_eq!(parse_op(&json!({ "op": "gc" })).unwrap_err().key, "err.gitOp");
    }

    #[test]
    fn a_request_body_is_read_strictly_and_cut_to_size() {
        assert_eq!(
            parse_op(&json!({ "op": "stage", "paths": ["a", 3, "b"] })),
            Ok(GitOp::Stage {
                paths: vec!["a".into(), "b".into()]
            })
        );
        assert_eq!(
            parse_op(&json!({ "op": "stage", "paths": [] })).unwrap_err().key,
            "err.gitPath"
        );
        assert_eq!(
            parse_op(&json!({ "op": "commit", "message": "x".repeat(25_000), "amend": "yes" })),
            Ok(GitOp::Commit {
                message: "x".repeat(20_000),
                amend: Some(false),
                all: Some(false)
            })
        );
        assert_eq!(
            parse_op(&json!({ "op": "branch", "name": "n" })),
            Ok(GitOp::Branch {
                name: "n".into(),
                from: None,
                switch: Some(false)
            })
        );
        let bad = parse_op(&json!({ "op": 7 })).unwrap_err();
        assert_eq!((bad.key, bad.params["op"].to_string()), ("err.gitOp", "7".to_owned()));
        assert_eq!(parse_op(&json!({})).unwrap_err().params["op"].to_string(), "undefined");
    }

    #[test]
    fn refs_and_hashes_are_matched_exactly() {
        assert!(
            is_sha("abcdef0")
                && is_sha(&"a".repeat(40))
                && !is_sha("abcdef")
                && !is_sha(&"a".repeat(41))
                && !is_sha("ABCDEF0")
        );
        assert!(
            is_stash("stash@{0}")
                && is_stash("stash@{12}")
                && !is_stash("stash@{}")
                && !is_stash("stash@{a}")
                && !is_stash("x stash@{0}")
        );
        let line = "refs/heads/main\0main\0abc1234\0origin/main\0ahead 2, behind 1\x00100\0*\0the subject";
        let b = parse_branch(line).unwrap();
        assert_eq!(
            (b.ahead, b.behind, b.at, b.current, b.upstream.as_deref()),
            (Some(2), Some(1), 100_000, true, Some("origin/main"))
        );
        assert_eq!(
            parse_branch("refs/remotes/origin/main\0origin/main\0abc\0\0gone\0\0 \0s")
                .unwrap()
                .gone,
            Some(true)
        );
        assert!(
            parse_branch("refs/remotes/origin/HEAD\0origin\0abc\0\0\0\0 \0s").is_none() && parse_branch("").is_none()
        );
    }

    #[tokio::test]
    async fn discarding_a_conflict_brings_back_the_branch_s_own_file() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        g(dir, &["init", "-q", "-b", "main"]);
        write(dir, "base.txt", "base\n");
        write(dir, "ours-gone.txt", "base\n");
        g(dir, &["add", "."]);
        g(dir, &["commit", "-qm", "base"]);
        g(dir, &["checkout", "-qb", "theirs"]);
        write(dir, "both.txt", "theirs\n");
        write(dir, "ours-gone.txt", "theirs\n");
        g(dir, &["add", "."]);
        g(dir, &["commit", "-qm", "theirs"]);
        g(dir, &["checkout", "-q", "main"]);
        write(dir, "both.txt", "ours\n");
        fs::remove_file(dir.join("ours-gone.txt")).unwrap();
        g(dir, &["add", "-A"]);
        g(dir, &["commit", "-qm", "ours"]);
        let merge = ["-c", "user.email=t@t", "-c", "user.name=t", "merge", "-q", "theirs"];
        assert_eq!(git(dir, &merge).await.code, 1, "a conflict");
        for path in ["both.txt", "ours-gone.txt"] {
            op(dir, json!({ "op": "discard", "paths": [path] }), false)
                .await
                .unwrap();
        }
        let both = fs::read_to_string(dir.join("both.txt")).unwrap();
        assert_eq!(both.replace('\r', ""), "ours\n");
        assert!(!dir.join("ours-gone.txt").exists());
    }
}

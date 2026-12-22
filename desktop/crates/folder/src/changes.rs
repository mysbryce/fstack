//! What changed in the folder: `git status`, the baseline taken before the team's first turn, and who changed each
//! file since. Everything that reads a path first asks whether a link or junction on the way leads out of the folder.

use crate::exec::{GROUP, chunks, git, with};
use crate::files::real;
use crate::js::relative;
use fstack_core::WorkspaceChanges;
use fstack_core::{Baseline, ChangeKind, DiffLayer, DiffPart, FileChange, FileDiff, Owner, Owners, RepoState};
use std::collections::{HashMap, HashSet};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::{fs, time::SystemTime};

const MAX_DIFF: usize = 300_000;

/// `git status` for the workspace folder only. Paths are relative to the repo root here.
enum Raw {
    Nogit,
    Norepo,
    Status { root: PathBuf, entries: Vec<Entry> },
}

struct Entry {
    path: String,
    orig: Option<String>,
    x: char,
    y: char,
}

async fn raw_status(cwd: &Path) -> io::Result<Raw> {
    let top = git(cwd, &["rev-parse", "--show-toplevel"]).await;
    if top.missing {
        return Ok(Raw::Nogit);
    }
    if top.code != 0 {
        return Ok(Raw::Norepo);
    }
    let st = git(
        cwd,
        &["status", "--porcelain=v1", "-z", "--untracked-files=all", "--", "."],
    )
    .await;
    // A failed read is not a clean folder.
    if st.code != 0 {
        return Err(io::Error::other(format!("git status failed ({})", st.code)));
    }
    let mut parts = st.out.split('\0');
    let mut entries = Vec::new();
    while let Some(p) = parts.next() {
        let mut chars = p.chars();
        let (Some(x), Some(y), Some(path)) = (chars.next(), chars.next(), p.get(3..).filter(|_| p.len() >= 4)) else {
            continue;
        };
        // A rename or copy names the old path in the next field.
        let orig = if matches!(x, 'R' | 'C') || matches!(y, 'R' | 'C') {
            parts.next()
        } else {
            None
        };
        entries.push(Entry {
            path: path.to_owned(),
            orig: orig.map(str::to_owned),
            x,
            y,
        });
    }
    Ok(Raw::Status {
        root: PathBuf::from(top.out.trim()),
        entries,
    })
}

fn kind_of(x: char, y: char) -> ChangeKind {
    match (x, y) {
        ('?', _) => ChangeKind::Untracked,
        ('R', _) | (_, 'R') => ChangeKind::Renamed,
        ('D', _) | (_, 'D') => ChangeKind::Deleted,
        ('A', _) => ChangeKind::Added,
        _ => ChangeKind::Modified,
    }
}

/// Whether the folder holding `rel` (relative to `cwd`) really is inside `cwd`: a symbolic link or junction on the way
/// could lead anywhere. The last part is not followed, so a link itself counts as inside.
pub fn inside(cwd: &Path, rel: &str) -> bool {
    let Ok(root) = real(cwd) else { return false };
    let target = crate::js::resolve(cwd, rel);
    let Ok(dir) = real(target.parent().unwrap_or(&target)) else {
        return false;
    };
    // "..notes" is a folder inside; only ".." itself or "../" leads out.
    dir.starts_with(&root)
}

/// Makes `dir` (under .fstack, relative to `cwd`) with a .gitignore of *, then writes `files` into it. False when it
/// leads outside.
pub fn write_ignored(cwd: &Path, dir: &str, files: &[(&str, &str)]) -> io::Result<bool> {
    for d in [".fstack", dir] {
        if !inside(cwd, d) {
            return Ok(false);
        }
        fs::create_dir_all(cwd.join(d))?;
    }
    for (name, text) in [(".gitignore", "*\n")].iter().chain(files) {
        let rel = format!("{dir}/{name}");
        if !inside(cwd, &rel) {
            return Ok(false);
        }
        let path = cwd.join(&rel);
        // A link left in its place is removed, not followed: only a new file is written.
        match fs::remove_file(&path).or_else(|_| fs::remove_dir(&path)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?
            .write_all(text.as_bytes())?;
    }
    Ok(true)
}

/// Where a symbolic link points, as Node reports it (without the `\\?\` prefix).
fn link_target(p: &Path) -> String {
    fs::read_link(p)
        .map(|t| dunce::simplified(&t).to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(unix)]
fn is_executable(st: &fs::Metadata) -> bool {
    std::os::unix::fs::MetadataExt::mode(st) & 0o100 != 0
}

/// Windows has no executable bit to read.
#[cfg(not(unix))]
fn is_executable(_: &fs::Metadata) -> bool {
    false
}

/// What each changed path looks like now: `<working tree>:<staged copy>`, each side a content hash.
async fn hashes(cwd: &Path, files: &[FileChange]) -> io::Result<Baseline> {
    let mut seen = HashSet::new();
    let paths: Vec<String> = files
        .iter()
        .filter(|f| seen.insert(&f.path))
        .map(|f| f.path.clone())
        .collect();
    let mut work: HashMap<&str, String> = HashMap::new();
    let mut exec: HashSet<&str> = HashSet::new();
    // Only regular files are hashed: a missing path is a deletion, and a folder (a submodule) would fail the whole call.
    // A symbolic link is recorded by where it points and never followed, so nothing outside the workspace is read.
    let mut on_disk = Vec::new();
    for p in &paths {
        let full = cwd.join(p);
        let Ok(st) = fs::symlink_metadata(&full) else { continue };
        if !inside(cwd, p) {
            work.insert(p, "outside".into());
            continue;
        }
        if st.is_symlink() {
            work.insert(p, format!("link:{}", link_target(&full)));
        }
        // Where git tracks it, the executable bit is part of the change.
        if st.is_file() && is_executable(&st) {
            exec.insert(p.as_str());
        }
        if st.is_file() {
            on_disk.push(p.clone());
        }
    }
    for mut part in chunks(&on_disk, GROUP) {
        while !part.is_empty() {
            let out = git(cwd, &with(&["hash-object", "--no-filters", "--"], part)).await.out;
            let hashes: Vec<&str> = crate::js::trim(&out).lines().collect();
            // Git stops at a file it cannot read (one a program keeps locked): that one has no hash, the rest are asked again.
            let done = part.len().min(hashes.len() + 1);
            for (i, p) in part[..done].iter().enumerate() {
                let hash = hashes.get(i).unwrap_or(&"");
                work.insert(
                    p,
                    format!("{hash}{}", if exec.contains(p.as_str()) { "@x" } else { "" }),
                );
            }
            part = &part[done..];
        }
    }
    let mut staged: HashMap<String, String> = HashMap::new();
    for part in chunks(&paths, GROUP) {
        // "<mode> <hash> <stage>\t<path>", paths relative to cwd like the pathspecs.
        for rec in git(cwd, &with(&["ls-files", "-s", "-z", "--"], part))
            .await
            .out
            .split('\0')
        {
            let Some((meta, path)) = rec.split_once('\t').filter(|(m, _)| !m.is_empty()) else {
                continue;
            };
            let mut fields = meta.split(' ');
            let (mode, hash) = (fields.next().unwrap_or(""), fields.next().unwrap_or(""));
            // The mode too, so a staged executable bit counts as a change; a regular file keeps the bare hash.
            staged.insert(
                path.to_owned(),
                if mode == "100644" {
                    hash.to_owned()
                } else {
                    format!("{hash}@{mode}")
                },
            );
        }
    }
    Ok(paths
        .iter()
        .map(|p| {
            let (w, s) = (
                work.get(p.as_str()).map_or("deleted", String::as_str),
                staged.get(p).map_or("-", String::as_str),
            );
            (p.clone(), format!("{w}:{s}"))
        })
        .collect())
}

#[derive(Debug)]
pub struct Current {
    pub state: RepoState,
    pub files: Vec<FileChange>,
}

pub async fn current(cwd: &Path) -> io::Result<Current> {
    let (root, entries) = match raw_status(cwd).await? {
        Raw::Nogit => {
            return Ok(Current {
                state: RepoState::Nogit,
                files: vec![],
            });
        }
        Raw::Norepo => {
            return Ok(Current {
                state: RepoState::Norepo,
                files: vec![],
            });
        }
        Raw::Status { root, entries } => (root, entries),
    };
    // Git names the real folder, which differs when `cwd` goes through a junction or another drive letter.
    let (here, root) = (real(cwd).unwrap_or(cwd.to_owned()), real(&root).unwrap_or(root));
    let rel = |p: &str| relative(&here, &root.join(p));
    let files = entries
        .iter()
        .map(|e| FileChange {
            path: rel(&e.path),
            from: e.orig.as_deref().filter(|o| !o.is_empty()).map(rel),
            kind: kind_of(e.x, e.y),
            staged: e.x != ' ' && e.x != '?',
            unstaged: e.y != ' ',
            // Both sides changed it in a merge, or one deleted what the other changed: the user must pick.
            conflict: matches!(
                [e.x, e.y],
                ['D', 'D'] | ['A', 'U'] | ['U', 'D'] | ['U', 'A'] | ['D', 'U'] | ['A', 'A'] | ['U', 'U']
            )
            .then_some(true),
            by: None,
        })
        .collect();
    Ok(Current {
        state: RepoState::Ok,
        files,
    })
}

pub async fn take_baseline(cwd: &Path) -> io::Result<Baseline> {
    hashes(cwd, &current(cwd).await?.files).await
}

/// What one status entry is about: a path can have two (a staged deletion and an untracked file of the same name), and
/// each is judged by its own side of the fingerprint, `<working tree>:<staged copy>`.
#[derive(Clone, Copy, PartialEq)]
enum Side {
    Index,
    Work,
}

impl Side {
    fn name(self) -> &'static str {
        if self == Side::Index { "index" } else { "work" }
    }
}

/// Each side of a path keeps its own owner, whichever entries git lists it in over time.
fn sides_of(f: &FileChange) -> impl Iterator<Item = Side> {
    [f.staged.then_some(Side::Index), f.unstaged.then_some(Side::Work)]
        .into_iter()
        .flatten()
}

fn part(h: &str, side: Side) -> &str {
    let cut = h.rfind(':');
    match side {
        Side::Index => &h[cut.map_or(0, |c| c + 1)..],
        Side::Work => &h[..cut.unwrap_or(h.len())],
    }
}

/// Saved hashes from before the staged copy was part of them hold the working-tree hash alone: compare that part.
fn same(saved: Option<&str>, now: &str, side: Side) -> bool {
    match saved {
        None => false,
        Some(s) if !s.contains(':') => part(now, Side::Work) == s,
        Some(s) => part(s, side) == part(now, side),
    }
}

/// Called whenever a turn starts or ends. Every file whose content moved since the last call goes to `active`, the
/// sessions that ran in between: they are the only ones that could have changed it, unless someone else did at the
/// same time. Files back to how they were before the team started, or no longer changed, drop out. `active` is read
/// once the folder has been read: who ran by then.
pub async fn track(
    cwd: &Path,
    baseline: &Baseline,
    owners: &Owners,
    active: impl FnOnce() -> Vec<String>,
) -> io::Result<Owners> {
    let Current { state, files } = current(cwd).await?;
    if state != RepoState::Ok {
        return Ok(owners.clone());
    }
    let now = hashes(cwd, &files).await?;
    let active = active();
    let mut next = Owners::new();
    for f in &files {
        let hash = now.get(&f.path).map_or("", String::as_str);
        for side in sides_of(f) {
            // Back to how it was before the team started (on this side): nobody's change.
            if same(baseline.get(&f.path).map(String::as_str), hash, side) {
                continue;
            }
            let key = format!("{}\0{}", f.path, side.name());
            // Records saved before entries had sides are keyed by path alone.
            let prev = owners.get(&key).or_else(|| owners.get(&f.path));
            let owner = match prev {
                Some(p) if same(Some(&p.hash), hash, side) => p.clone(),
                _ => Owner {
                    hash: hash.to_owned(),
                    by: active.clone(),
                },
            };
            next.insert(key, owner);
        }
    }
    Ok(next)
}

pub struct Attribution {
    pub baseline: Option<Baseline>,
    pub owners: Owners,
    /// Sessions running now: a change newer than the last turn boundary is theirs so far.
    pub running: Vec<String>,
}

type Read = Option<(u64, Result<WorkspaceChanges, String>)>;

static CLOCK: AtomicU64 = AtomicU64::new(0);
// shortcut: a workspace folder's gate is never dropped, one small entry per folder, when folders come and go by the thousand.
static GATES: LazyLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<Read>>>>> = LazyLock::new(Mutex::default);

/// Coalesced per workspace (`id`), since attribution is a workspace's own: callers asking while a read runs share the
/// next one, which starts when it ends, so nobody gets a status taken before they asked. `who` is read when a read
/// starts.
pub async fn list_changes(id: &str, cwd: &Path, who: impl FnOnce() -> Attribution) -> io::Result<WorkspaceChanges> {
    let asked = CLOCK.fetch_add(1, Ordering::SeqCst);
    // Per folder too: a request made after the folder changed never shares a read of the old one.
    let gate = GATES
        .lock()
        .unwrap()
        .entry(format!("{id}\0{}", cwd.display()))
        .or_default()
        .clone();
    // The gate lets one read at a time through, in the order callers came; one that began after a caller asked is
    // that caller's answer too.
    let mut last = gate.lock().await;
    if let Some((started, r)) = &*last
        && *started > asked
    {
        return r.clone().map_err(io::Error::other);
    }
    let started = CLOCK.fetch_add(1, Ordering::SeqCst);
    let r = read_changes(cwd, who()).await.map_err(|e| e.to_string());
    *last = Some((started, r.clone()));
    r.map_err(io::Error::other)
}

async fn read_changes(cwd: &Path, who: Attribution) -> io::Result<WorkspaceChanges> {
    let Attribution {
        baseline,
        owners,
        running,
    } = who;
    let Current { state, mut files } = current(cwd).await?;
    if state == RepoState::Ok
        && let Some(baseline) = &baseline
    {
        let hash = hashes(cwd, &files).await?;
        for f in &mut files {
            let h = hash.get(&f.path).map_or("", String::as_str);
            for side in sides_of(f).collect::<Vec<_>>() {
                if same(baseline.get(&f.path).map(String::as_str), h, side) {
                    continue;
                }
                let own = owners
                    .get(&format!("{}\0{}", f.path, side.name()))
                    .or_else(|| owners.get(&f.path));
                // Changed since the last turn boundary: whoever runs now, or nobody.
                let by = own.filter(|o| same(Some(&o.hash), h, side)).map_or(&running, |o| &o.by);
                // An entry showing both sides names everyone behind either one.
                let named = f.by.get_or_insert_with(Vec::new);
                for b in by {
                    if !named.contains(b) {
                        named.push(b.clone());
                    }
                }
            }
        }
    }
    let at = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    Ok(WorkspaceChanges {
        state,
        files,
        baselined: baseline.is_some(),
        at,
    })
}

/// The git output is a binary diff: its own note, with no text.
fn is_binary(diff: &str) -> bool {
    diff.lines()
        .any(|l| (l.len() >= 20 && l.starts_with("Binary files ") && l.ends_with(" differ")) || l == "GIT binary patch")
}

/// The diff of one file that `git status` lists right now: any other path is refused, so nothing outside the workspace
/// is read.
pub async fn file_diff(cwd: &Path, file: &str) -> io::Result<Option<FileDiff>> {
    let Current { state, files } = current(cwd).await?;
    // One path can be listed twice: a staged deletion and an untracked file of the same name. Both show.
    let found: Vec<_> = files
        .iter()
        .filter(|x| state == RepoState::Ok && x.path == file)
        .collect();
    if found.is_empty() {
        return Ok(None);
    }
    // On disk behind a link that leads out of the folder: not read. A deleted file is read from git, not the disk.
    if fs::symlink_metadata(cwd.join(file)).is_ok() && !inside(cwd, file) {
        return Ok(None);
    }
    let mut layers: Vec<(DiffLayer, Vec<&str>)> = Vec::new();
    // Each layer on its own, so a staged change undone in the working tree (or the reverse) still shows.
    for f in found {
        let paths: Vec<&str> = f.from.iter().chain([&f.path]).map(String::as_str).collect();
        if f.kind == ChangeKind::Untracked {
            layers.push((DiffLayer::New, ["--no-index", "--", "/dev/null", &f.path].into()));
            continue;
        }
        if f.staged {
            layers.push((
                DiffLayer::Staged,
                ["--cached", "--"].into_iter().chain(paths.iter().copied()).collect(),
            ));
        }
        if f.unstaged {
            layers.push((
                DiffLayer::Unstaged,
                ["--"].into_iter().chain(paths.iter().copied()).collect(),
            ));
        }
    }
    let flags = ["--no-ext-diff", "--no-textconv", "--no-color", "-M"];
    let (mut parts, mut left, mut truncated) = (Vec::new(), MAX_DIFF, false);
    for (layer, args) in layers {
        if left == 0 {
            truncated = true;
            break;
        }
        let args: Vec<&str> = ["diff"].into_iter().chain(flags).chain(args).collect();
        let r = crate::exec::git_with(cwd, &args, left, None).await;
        let binary = is_binary(&r.out);
        parts.push(if binary {
            DiffPart {
                layer,
                text: String::new(),
                binary: Some(true),
            }
        } else {
            DiffPart {
                layer,
                text: r.out.clone(),
                binary: None,
            }
        });
        left = left.saturating_sub(r.out.len());
        truncated |= r.cut;
    }
    Ok(Some(FileDiff {
        path: file.to_owned(),
        parts,
        truncated,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{git as g, link_dir, link_file, write};

    fn owners_of(by: &[&str]) -> impl FnOnce() -> Vec<String> {
        let by: Vec<String> = by.iter().map(|s| (*s).to_owned()).collect();
        move || by
    }

    fn who(baseline: &Baseline, owners: &Owners, running: &[&str]) -> impl FnOnce() -> Attribution {
        let (baseline, owners) = (baseline.clone(), owners.clone());
        let running = running.iter().map(|s| (*s).to_owned()).collect();
        move || Attribution {
            baseline: Some(baseline),
            owners,
            running,
        }
    }

    async fn files_of(id: &str, dir: &Path, baseline: &Baseline, owners: &Owners) -> Vec<FileChange> {
        list_changes(id, dir, who(baseline, owners, &[])).await.unwrap().files
    }

    fn by<'a>(files: &'a [FileChange], path: &str) -> Option<&'a [String]> {
        files.iter().find(|f| f.path == path).and_then(|f| f.by.as_deref())
    }

    #[tokio::test]
    async fn kinds_baseline_diffs_and_refused_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        g(dir, &["init", "-q"]);
        for f in ["keep.txt", "edit.txt", "gone.txt", "old.txt"] {
            write(dir, f, &format!("{f}\n").repeat(20));
        }
        g(dir, &["add", "."]);
        g(dir, &["commit", "-qm", "init"]);
        write(dir, "keep.txt", "changed before the team\n");
        let baseline = take_baseline(dir).await.unwrap();

        // api's turn: these changes happen while it runs.
        let mut owners = track(dir, &baseline, &Owners::new(), owners_of(&[])).await.unwrap();
        write(dir, "edit.txt", "team edit\n");
        fs::remove_file(dir.join("gone.txt")).unwrap();
        g(dir, &["mv", "old.txt", "new.txt"]);
        fs::write(dir.join("fresh.bin"), [0, 1, 2, 0, 255]).unwrap();
        owners = track(dir, &baseline, &owners, owners_of(&["api"])).await.unwrap();
        // Nobody runs: the user edits.
        write(dir, "mine.txt", "by hand\n");
        owners = track(dir, &baseline, &owners, owners_of(&[])).await.unwrap();
        // ui runs now and has touched a file since the last boundary.
        write(dir, "ui.txt", "ui\n");
        // Two callers while a read runs: the second gets a read that started after it asked.
        let (c, again) = tokio::join!(
            list_changes("ws", dir, who(&baseline, &owners, &["ui"])),
            list_changes("ws", dir, who(&baseline, &owners, &["ui"]))
        );
        let (c, again) = (c.unwrap(), again.unwrap());
        assert!(again.at >= c.at);
        assert_eq!(c.state, RepoState::Ok);
        let kind = |p: &str| c.files.iter().find(|f| f.path == p).map(|f| f.kind);
        assert_eq!(by(&c.files, "keep.txt"), None);
        assert_eq!(kind("edit.txt"), Some(ChangeKind::Modified));
        assert_eq!(by(&c.files, "edit.txt"), Some(&["api".to_owned()][..]));
        assert_eq!(by(&c.files, "mine.txt"), Some(&[][..]));
        assert_eq!(by(&c.files, "ui.txt"), Some(&["ui".to_owned()][..]));
        assert_eq!(kind("gone.txt"), Some(ChangeKind::Deleted));
        assert_eq!(kind("new.txt"), Some(ChangeKind::Renamed));
        assert_eq!(
            c.files.iter().find(|f| f.path == "new.txt").unwrap().from.as_deref(),
            Some("old.txt")
        );
        assert_eq!(kind("fresh.bin"), Some(ChangeKind::Untracked));

        assert!(
            file_diff(dir, "edit.txt").await.unwrap().unwrap().parts[0]
                .text
                .contains("+team edit")
        );
        // Staged, then undone in the working tree: both layers show, though HEAD and the file match.
        g(dir, &["add", "edit.txt"]);
        write(dir, "edit.txt", &"edit.txt\n".repeat(20));
        let layered = file_diff(dir, "edit.txt").await.unwrap().unwrap();
        assert_eq!(
            layered.parts.iter().map(|p| p.layer).collect::<Vec<_>>(),
            [DiffLayer::Staged, DiffLayer::Unstaged]
        );
        assert!(layered.parts[0].text.contains("+team edit") && layered.parts[1].text.contains("-team edit"));
        // A big Thai diff: cut at the byte limit, and marked as cut.
        write(dir, "big.txt", &"ภาษาไทยยาวมาก\n".repeat(20_000));
        let big = file_diff(dir, "big.txt").await.unwrap().unwrap();
        assert!(big.truncated && big.parts[0].text.len() <= 300_000);
        assert_eq!(
            file_diff(dir, "fresh.bin").await.unwrap().unwrap().parts[0].binary,
            Some(true)
        );
        assert_eq!(file_diff(dir, "../outside.txt").await.unwrap(), None);
        assert_eq!(file_diff(dir, "keep2.txt").await.unwrap(), None);

        // A change only to the staged copy is still a change, and it is the running session's.
        let before = track(dir, &baseline, &owners, owners_of(&[])).await.unwrap();
        write(dir, "keep.txt", "staged by a worker\n");
        g(dir, &["add", "keep.txt"]);
        write(dir, "keep.txt", "changed before the team\n");
        let after = track(dir, &baseline, &before, owners_of(&["w"])).await.unwrap();
        assert_eq!(
            after.get("keep.txt\0index").map(|o| o.by.clone()),
            Some(vec!["w".to_owned()])
        );
        // The working tree is as it was before the team: that side has no owner.
        assert!(!after.contains_key("keep.txt\0work"));
        // A staged deletion and a new untracked file under the same name: both show.
        g(dir, &["rm", "-q", "-f", "--cached", "edit.txt"]);
        let twice = file_diff(dir, "edit.txt").await.unwrap().unwrap();
        assert_eq!(
            twice.parts.iter().map(|p| p.layer).collect::<Vec<_>>(),
            [DiffLayer::Staged, DiffLayer::New]
        );

        // A symbolic link is recorded by its target and never followed (skipped where links need extra rights).
        if link_file(&dir.join("out.lnk"), &dir.join("..").join("outside.txt")) {
            let t2 = track(dir, &baseline, &Owners::new(), owners_of(&["w"])).await.unwrap();
            assert_eq!(
                t2.get("out.lnk\0work").map(|o| o.by.clone()),
                Some(vec!["w".to_owned()])
            );
            fs::remove_file(dir.join("out.lnk")).unwrap();
        }

        fs::rename(dir.join(".git"), dir.join("not-git")).unwrap();
        assert_eq!(
            list_changes("ws", dir, who(&baseline, &owners, &["ui"]))
                .await
                .unwrap()
                .state,
            RepoState::Norepo
        );
    }

    #[tokio::test]
    async fn a_rename_only_in_the_working_tree_keeps_both_names() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        g(dir, &["init", "-q"]);
        write(dir, "old.txt", "hello world\nline2\nline3\n");
        g(dir, &["add", "."]);
        g(dir, &["commit", "-qm", "init"]);
        fs::rename(dir.join("old.txt"), dir.join("new.txt")).unwrap();
        g(dir, &["add", "-N", "new.txt"]);
        let c = list_changes("rename", dir, || Attribution {
            baseline: None,
            owners: Owners::new(),
            running: vec![],
        })
        .await
        .unwrap();
        let shape: Vec<_> = c
            .files
            .iter()
            .map(|f| (f.kind, f.path.as_str(), f.from.as_deref()))
            .collect();
        assert_eq!(shape, [(ChangeKind::Renamed, "new.txt", Some("old.txt"))]);
    }

    #[test]
    fn a_link_or_junction_on_the_way_out_of_the_folder_is_outside() {
        let top = tempfile::tempdir().unwrap();
        let (dir, out) = (top.path().join("ws"), top.path().join("out"));
        fs::create_dir(&dir).unwrap();
        fs::create_dir(&out).unwrap();
        fs::write(out.join("x.txt"), "secret").unwrap();
        link_dir(&dir.join("sub"), &out);
        assert!(inside(&dir, "a.txt"));
        // A folder that does not exist yet cannot be checked: refused.
        assert!(!inside(&dir, "deep/new/a.txt"));
        assert!(!inside(&dir, "sub/x.txt"));
        assert!(!inside(&dir, "../out/x.txt"));
        // The link itself is inside: its last part is not followed.
        assert!(inside(&dir, "sub"));
        // A folder whose name starts with two dots is inside.
        fs::create_dir(dir.join("..notes")).unwrap();
        assert!(inside(&dir, "..notes/todo.txt"));
    }

    #[tokio::test]
    async fn many_paths_stay_under_the_command_line_limit() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        g(dir, &["init", "-q"]);
        for i in 0..1000 {
            write(
                dir,
                &format!("{:x<36}{i}.txt", "untracked-file-name-padding-"),
                &format!("{i}\n"),
            );
        }
        let baseline = take_baseline(dir).await.unwrap();
        assert_eq!(baseline.len(), 1000);
        assert!(
            baseline
                .values()
                .all(|h| h.len() == 42 && h.ends_with(":-") && h[..40].bytes().all(|b| b.is_ascii_hexdigit()))
        );
    }

    #[tokio::test]
    async fn each_status_entry_of_a_path_is_judged_on_its_own_side_staged_mode_included() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        g(dir, &["init", "-q"]);
        for f in ["a.txt", "b.txt"] {
            write(dir, f, &format!("{f}\n"));
        }
        g(dir, &["add", "."]);
        g(dir, &["commit", "-qm", "init"]);
        // Before the team: a's deletion is staged, b is edited.
        g(dir, &["rm", "-q", "a.txt"]);
        write(dir, "b.txt", "edited before\n");
        let baseline = take_baseline(dir).await.unwrap();
        let mut owners = track(dir, &baseline, &Owners::new(), owners_of(&[])).await.unwrap();
        // w's turn: a comes back untracked, and only b's staged mode changes.
        write(dir, "a.txt", "back\n");
        g(dir, &["update-index", "--chmod=+x", "b.txt"]);
        owners = track(dir, &baseline, &owners, owners_of(&["w"])).await.unwrap();
        let files = files_of("sides", dir, &baseline, &owners).await;
        let by_kind = |p: &str, untracked: bool| {
            files
                .iter()
                .find(|f| f.path == p && (f.kind == ChangeKind::Untracked) == untracked)
                .and_then(|f| f.by.clone())
        };
        assert_eq!(by_kind("a.txt", false), None);
        assert_eq!(by_kind("a.txt", true), Some(vec!["w".to_owned()]));
        assert_eq!(by_kind("b.txt", false), Some(vec!["w".to_owned()]));
    }

    #[tokio::test]
    async fn a_staged_change_from_before_stays_before_after_a_team_edit_is_undone() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        g(dir, &["init", "-q"]);
        write(dir, "s.txt", "one\n");
        g(dir, &["add", "."]);
        g(dir, &["commit", "-qm", "init"]);
        write(dir, "s.txt", "staged before\n");
        g(dir, &["add", "s.txt"]);
        let baseline = take_baseline(dir).await.unwrap();
        let mut owners = track(dir, &baseline, &Owners::new(), owners_of(&[])).await.unwrap();
        write(dir, "s.txt", "api edit\n");
        owners = track(dir, &baseline, &owners, owners_of(&["api"])).await.unwrap();
        g(dir, &["checkout", "--", "s.txt"]);
        owners = track(dir, &baseline, &owners, owners_of(&[])).await.unwrap();
        assert_eq!(by(&files_of("undo", dir, &baseline, &owners).await, "s.txt"), None);
    }

    #[tokio::test]
    async fn each_side_keeps_its_owner_as_entries_come_and_go_and_odd_file_names_are_plain_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        g(dir, &["init", "-q"]);
        write(dir, "s.txt", "one\n");
        g(dir, &["add", "."]);
        g(dir, &["commit", "-qm", "init"]);
        let baseline = take_baseline(dir).await.unwrap();
        // The user stages a change while nobody runs, api edits the working copy, the user undoes that edit.
        write(dir, "s.txt", "user staged\n");
        g(dir, &["add", "s.txt"]);
        let mut owners = track(dir, &baseline, &Owners::new(), owners_of(&[])).await.unwrap();
        write(dir, "s.txt", "api edit\n");
        owners = track(dir, &baseline, &owners, owners_of(&["api"])).await.unwrap();
        let files = files_of("sides", dir, &baseline, &owners).await;
        assert_eq!(by(&files, "s.txt"), Some(&["api".to_owned()][..]));
        g(dir, &["checkout", "--", "s.txt"]);
        owners = track(dir, &baseline, &owners, owners_of(&[])).await.unwrap();
        let files = files_of("sides", dir, &baseline, &owners).await;
        assert_eq!(by(&files, "s.txt"), Some(&[][..]));
        // A file named after an Object member is a file like any other.
        write(dir, "constructor", "x\n");
        owners = track(dir, &baseline, &owners, owners_of(&["web"])).await.unwrap();
        let files = files_of("sides", dir, &baseline, &owners).await;
        assert_eq!(by(&files, "constructor"), Some(&["web".to_owned()][..]));
    }

    #[test]
    fn ignored_files_are_written_only_inside_the_folder() {
        let top = tempfile::tempdir().unwrap();
        let (dir, out) = (top.path().join("ws"), top.path().join("out"));
        fs::create_dir(&dir).unwrap();
        fs::create_dir(&out).unwrap();
        assert!(write_ignored(&dir, ".fstack/interrogate", &[("repro.sh", "echo\n")]).unwrap());
        let made = dir.join(".fstack/interrogate");
        assert_eq!(fs::read_to_string(made.join(".gitignore")).unwrap(), "*\n");
        assert_eq!(fs::read_to_string(made.join("repro.sh")).unwrap(), "echo\n");
        // A second run replaces what is there.
        assert!(write_ignored(&dir, ".fstack/interrogate", &[("repro.sh", "again\n")]).unwrap());
        assert_eq!(fs::read_to_string(made.join("repro.sh")).unwrap(), "again\n");
        // A link in the way leads outside: nothing is made there.
        link_dir(&dir.join("link"), &out);
        assert!(!write_ignored(&dir, "link", &[("a", "b")]).unwrap());
        assert!(fs::read_dir(&out).unwrap().next().is_none());
    }

    /// Git stops at the first file it cannot read, such as one another program keeps open.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_locked_file_does_not_make_the_ones_after_it_look_changed() {
        use std::os::windows::fs::OpenOptionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        g(dir, &["init", "-q"]);
        for f in ["a.txt", "b.db", "c.txt"] {
            write(dir, f, f);
        }
        let baseline = take_baseline(dir).await.unwrap();
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(dir.join("b.db"))
            .unwrap();
        let owners = track(dir, &baseline, &Owners::new(), owners_of(&["api"]))
            .await
            .unwrap();
        let files = files_of("locked", dir, &baseline, &owners).await;
        drop(held);
        assert_eq!((by(&files, "a.txt"), by(&files, "c.txt")), (None, None), "{files:?}");
    }

    #[tokio::test]
    async fn a_folder_reached_through_a_link_lists_its_files_as_its_own() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("repo");
        fs::create_dir_all(dir.join("src")).unwrap();
        g(&dir, &["init", "-q"]);
        write(&dir, "src/a.txt", "a\n");
        let link = tmp.path().join("link");
        link_dir(&link, &dir);
        let paths = |c: Current| c.files.into_iter().map(|f| f.path).collect::<Vec<_>>();
        assert_eq!(paths(current(&link).await.unwrap()), ["src/a.txt"]);
        assert_eq!(paths(current(&link.join("src")).await.unwrap()), ["a.txt"]);
    }
}

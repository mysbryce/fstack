//! Listing and reading the workspace folder, and the one check every read and write goes through: `within`.

use crate::collate::{compare_base_numeric, compare_numeric};
use crate::exec::{GROUP, chunks, git, with};
use crate::js::resolve;
use fstack_core::{FileEntry, FileView, FolderList};
use serde::Serialize;
use std::collections::HashSet;
use std::fs;
use std::io::{ErrorKind, Read, Write as _};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const MAX_ENTRIES: usize = 5000;
const MAX_TEXT: u64 = 300_000;
const MAX_IMAGE: u64 = 20_000_000;

fn is_dir(p: &Path) -> bool {
    // A drive with no disc in it, or a folder this user cannot read, is not one.
    fs::metadata(p).is_ok_and(|m| m.is_dir())
}

/// Marked hidden in File Explorer, such as AppData and the old names that lead to it.
fn hidden(entry: &fs::DirEntry) -> bool {
    #[cfg(windows)]
    return entry
        .metadata()
        .is_ok_and(|m| std::os::windows::fs::MetadataExt::file_attributes(&m) & 2 != 0);
    #[cfg(not(windows))]
    {
        let _ = entry;
        false
    }
}

/// The folders inside `dir` (the home folder when empty), for picking a workspace folder. Hidden and system folders
/// ($Recycle.Bin and the like) are left out. None when `dir` is not a folder that can be read.
pub fn list_folders(dir: &str) -> Option<FolderList> {
    let home = dirs::home_dir().unwrap_or_default();
    let full = resolve(
        &std::env::current_dir().ok()?,
        if dir.is_empty() { &home } else { Path::new(dir) },
    );
    let mut names: Vec<String> = fs::read_dir(&full)
        .ok()?
        .filter_map(|e| {
            let e = e.ok()?;
            let name = e.file_name().into_string().ok()?;
            // A link counts when it leads to a folder.
            let folder = e.file_type().ok()?.is_dir() || (e.file_type().ok()?.is_symlink() && is_dir(&e.path()));
            (folder && !name.starts_with(['.', '$']) && !hidden(&e)).then_some(name)
        })
        .collect();
    names.sort_by(|a, b| compare_base_numeric(a, b));
    let parent = full.parent().map(|p| p.to_string_lossy().into_owned());
    let roots = if cfg!(windows) {
        ('A'..='Z')
            .map(|d| format!("{d}:\\"))
            .filter(|d| is_dir(Path::new(d)))
            .collect()
    } else {
        vec!["/".to_owned()]
    };
    let truncated = names.len() > MAX_ENTRIES;
    names.truncate(MAX_ENTRIES);
    Some(FolderList {
        path: full.to_string_lossy().into_owned(),
        parent,
        home: home.to_string_lossy().into_owned(),
        roots,
        dirs: names,
        truncated,
    })
}

/// Why `make_folder` made none.
#[derive(Debug)]
pub enum MakeError {
    /// Not one plain folder name, which could also lead out of the folder it is for.
    Name,
    Exists,
    Io(std::io::Error),
}

/// Makes the folder `name` in `dir` and gives its path.
pub fn make_folder(dir: &str, name: &str) -> Result<String, MakeError> {
    let name = name.trim();
    let odd = |c: char| c.is_control() || r#"<>:"/\|?*"#.contains(c);
    // Windows drops a dot at the end, which would make a folder of another name.
    if name.is_empty() || name.ends_with('.') || name.contains(odd) {
        return Err(MakeError::Name);
    }
    let path = Path::new(dir).join(name);
    fs::create_dir(&path).map_err(|e| match e.kind() {
        ErrorKind::AlreadyExists => MakeError::Exists,
        _ => MakeError::Io(e),
    })?;
    Ok(path.to_string_lossy().into_owned())
}

/// Files under `dir`, relative to it: git's list where there is one, so ignored files stay out.
pub fn list_files(dir: &Path) -> Vec<String> {
    let mut git = std::process::Command::new("git");
    git.args(["ls-files", "-co", "--exclude-standard", "-z"])
        .current_dir(dir)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut git, 0x0800_0000); // CREATE_NO_WINDOW
    if let Ok(out) = git
        .output()
        .map_err(drop)
        .and_then(|o| o.status.success().then_some(o).ok_or(()))
    {
        return String::from_utf8_lossy(&out.stdout)
            .split('\0')
            .filter(|f| !f.is_empty())
            .map(str::to_owned)
            .collect();
    }
    // No git here, or no repository: walk the folder instead.
    fn walk(dir: &Path, rel: &str, files: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir.join(rel)) else {
            return;
        };
        for entry in entries.flatten() {
            if files.len() >= 100_000 {
                return;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == ".git" || name == "node_modules" {
                continue;
            }
            let r = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            match entry.file_type() {
                Ok(t) if t.is_dir() => walk(dir, &r, files),
                Ok(t) if t.is_file() => files.push(r),
                _ => {}
            }
        }
    }
    let mut files = Vec::new();
    walk(dir, "", &mut files);
    files
}

/// The type an image file is served as; only these, so the page never loads a script from the folder.
fn image_type(file: &Path) -> Option<&'static str> {
    let ext = file.extension()?.to_str()?.to_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "svg" => "image/svg+xml",
        _ => return None,
    })
}

/// A path as the OS names it, with links and junctions followed and without the `\\?\` prefix Windows adds.
pub fn real(p: &Path) -> std::io::Result<PathBuf> {
    dunce::canonicalize(p)
}

fn is_git(name: &str) -> bool {
    name.eq_ignore_ascii_case(".git")
}

/// The real path of `rel` (relative to `cwd`) when it, followed through every link and junction, stays inside the
/// folder, and is not in .git. Anything else, or a path that does not exist, is None.
pub fn within(cwd: &Path, rel: &str) -> Option<PathBuf> {
    if rel.split(['\\', '/']).any(is_git) {
        return None;
    }
    let root = real(cwd).ok()?;
    let full = real(&resolve(&root, rel)).ok()?;
    let back = full.strip_prefix(&root).ok()?;
    // A link inside the folder may lead into .git too.
    back.components()
        .all(|c| !is_git(&c.as_os_str().to_string_lossy()))
        .then_some(full)
}

/// Where `rel` would be made when nothing is there: under the real path of the nearest folder above it that there is,
/// held to what `within` allows. None when there is something at `rel`, readable or not.
fn vacant(cwd: &Path, rel: &str) -> Option<PathBuf> {
    // On Windows a colon in a name writes to a stream of another file.
    if rel.split(['\\', '/']).any(|name| is_git(name) || name.contains(':')) {
        return None;
    }
    let full = resolve(&real(cwd).ok()?, rel);
    let there = |p: &Path| !fs::symlink_metadata(p).is_err_and(|e| e.kind() == ErrorKind::NotFound);
    let above = full.ancestors().skip(1).find(|p| there(p))?;
    if there(&full) {
        return None;
    }
    let base = within(cwd, above.to_str()?)?;
    base.is_dir()
        .then(|| base.join(full.strip_prefix(above).expect("above it")))
}

/// `path.posix.join(rel, name)`: the way git is given a path, whatever separators `rel` came with.
fn posix_join(rel: &str, name: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for p in rel
        .split(['\\', '/'])
        .chain([name])
        .filter(|p| !p.is_empty() && *p != ".")
    {
        if p == ".." && parts.last().is_some_and(|l| *l != "..") {
            parts.pop();
        } else {
            parts.push(p);
        }
    }
    parts.join("/")
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Listing {
    pub entries: Vec<FileEntry>,
    pub truncated: bool,
}

/// One folder's entries, folders first. Links are listed but only opened through `within`.
pub async fn list_dir(cwd: &Path, rel: &str) -> Option<Listing> {
    let dir = within(cwd, if rel.is_empty() { "." } else { rel })?;
    if !fs::symlink_metadata(&dir).ok()?.is_dir() {
        return None;
    }
    let all: Vec<_> = fs::read_dir(&dir)
        .ok()?
        .filter_map(Result::ok)
        .filter(|d| !is_git(&d.file_name().to_string_lossy()))
        .collect();
    let mut entries: Vec<FileEntry> = all
        .iter()
        .take(MAX_ENTRIES)
        .map(|d| {
            let name = d.file_name().to_string_lossy().into_owned();
            let kind = d.file_type().ok();
            let link = kind.is_some_and(|k| k.is_symlink());
            let mut dir_entry = kind.is_some_and(|k| k.is_dir());
            // A link counts as a folder when it leads to one inside the workspace.
            let target = if link {
                within(
                    cwd,
                    &if rel.is_empty() {
                        name.clone()
                    } else {
                        format!("{rel}/{name}")
                    },
                )
            } else {
                Some(dir.join(&name))
            };
            // Gone or unreadable since the listing: shown without a size.
            let meta = target.and_then(|t| fs::symlink_metadata(t).ok());
            if link {
                dir_entry = meta.as_ref().is_some_and(|m| m.is_dir());
            }
            let size = meta.filter(|m| m.is_file()).map(|m| m.len());
            FileEntry {
                name,
                dir: dir_entry,
                link: link.then_some(true),
                size,
                ignored: None,
            }
        })
        .collect();
    // Dimmed in the tree, so build output and dependencies stand apart. Outside a repository nothing is ignored.
    let names: Vec<String> = entries.iter().map(|e| posix_join(rel, &e.name)).collect();
    let mut ignored = HashSet::new();
    for part in chunks(&names, GROUP) {
        // One path per line, as given (-z needs --stdin). A name git has to quote just stays undimmed.
        let r = git(cwd, &with(&["check-ignore", "--"], part)).await;
        if r.code == 0 {
            ignored.extend(r.out.lines().filter(|p| !p.is_empty()).map(str::to_owned));
        }
    }
    for (e, name) in entries.iter_mut().zip(&names) {
        e.ignored = ignored.contains(name).then_some(true);
    }
    entries.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| compare_numeric(&a.name, &b.name)));
    Some(Listing {
        entries,
        truncated: all.len() > MAX_ENTRIES,
    })
}

/// When the file last changed, in ms with the fraction, as `mtimeMs` of Node is.
fn mtime_ms(m: &fs::Metadata) -> f64 {
    let d = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .unwrap_or_default();
    d.as_secs() as f64 * 1000.0 + f64::from(d.subsec_nanos()) / 1e6
}

/// A file to look at: text up to 300 KB, or a note that it is an image or binary.
pub fn read_view(cwd: &Path, rel: &str) -> Option<FileView> {
    let full = within(cwd, rel)?;
    let meta = fs::symlink_metadata(&full).ok().filter(fs::Metadata::is_file)?;
    let view = FileView {
        path: rel.to_owned(),
        size: meta.len(),
        mtime: mtime_ms(&meta),
        text: None,
        truncated: None,
        binary: None,
        image: None,
    };
    if image_type(&full).is_some() {
        return Some(FileView {
            image: Some(true),
            ..view
        });
    }
    let mut buf = Vec::new();
    fs::File::open(&full).ok()?.take(MAX_TEXT).read_to_end(&mut buf).ok()?;
    // A NUL byte early on: not text.
    if buf.iter().take(8000).any(|b| *b == 0) {
        return Some(FileView {
            binary: Some(true),
            ..view
        });
    }
    let truncated = meta.len() > MAX_TEXT;
    let mut text = String::from_utf8_lossy(&buf).into_owned();
    if truncated && text.ends_with('\u{fffd}') {
        text.pop();
    }
    Some(FileView {
        text: Some(text),
        truncated: Some(truncated),
        ..view
    })
}

#[derive(Debug, PartialEq, Eq)]
pub enum WriteError {
    /// The file is not as it was when the edits began.
    Changed,
    /// There is no file any more.
    Gone,
    /// Not a whole text file inside the folder.
    Refused,
}

/// Saves text edited on the page. Only a whole text file is written, and only as it was opened (`mtime`): one an agent
/// changed since stays as it is, unless the user chose to save over it (no `mtime`), which also makes one that was
/// deleted again.
pub fn write_text(cwd: &Path, rel: &str, text: &str, mtime: Option<f64>) -> Result<FileView, WriteError> {
    if let Some(full) = vacant(cwd, rel) {
        if mtime.is_some() {
            return Err(WriteError::Gone);
        }
        let made = full.parent().map_or(Ok(()), fs::create_dir_all);
        // Not over a file that came there meanwhile.
        made.and_then(|()| fs::File::create_new(full)?.write_all(text.as_bytes()))
            .map_err(|_| WriteError::Refused)?;
        return read_view(cwd, rel).ok_or(WriteError::Refused);
    }
    let view = read_view(cwd, rel).filter(|v| v.text.is_some() && v.truncated != Some(true));
    let (Some(view), Some(full)) = (view, within(cwd, rel)) else {
        return Err(WriteError::Refused);
    };
    if mtime.is_some_and(|m| m != view.mtime) {
        return Err(WriteError::Changed);
    }
    fs::write(full, text).map_err(|_| WriteError::Refused)?;
    read_view(cwd, rel).ok_or(WriteError::Refused)
}

pub struct Image {
    pub content_type: &'static str,
    pub data: Vec<u8>,
}

/// An image's bytes, for the preview. Only image types, so the page never loads a script from the folder.
pub fn read_image(cwd: &Path, rel: &str) -> Option<Image> {
    let full = within(cwd, rel)?;
    let content_type = image_type(&full)?;
    let meta = fs::symlink_metadata(&full).ok()?;
    if !meta.is_file() || meta.len() > MAX_IMAGE {
        return None;
    }
    Some(Image {
        content_type,
        data: fs::read(full).ok()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{git as g, link_dir, write};

    #[test]
    fn a_new_folder_is_made_only_under_a_name_that_stays_in_its_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_string_lossy().into_owned();
        let made = make_folder(&dir, " ร้านค้า 1 ").unwrap();
        assert!(Path::new(&made).is_dir() && made.ends_with("ร้านค้า 1"));
        assert_eq!(list_folders(&dir).unwrap().dirs, ["ร้านค้า 1"]);
        assert!(matches!(make_folder(&dir, "ร้านค้า 1"), Err(MakeError::Exists)));
        for name in ["", " ", ".", "..", "a/b", "..\\a", "C:", "a.", "a?"] {
            assert!(matches!(make_folder(&dir, name), Err(MakeError::Name)), "{name:?}");
        }
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
        assert!(matches!(make_folder("Z:/no/such", "a"), Err(MakeError::Io(_))));
    }

    #[tokio::test]
    async fn listing_ignored_entries_reading_and_paths_that_lead_out() {
        let tmp = tempfile::tempdir().unwrap();
        let root = real(tmp.path()).unwrap();
        let dir = root.join("ws");
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::create_dir(dir.join("dist")).unwrap();
        write(&dir, "src/app.ts", "export {};\n");
        write(&dir, "b.txt", "hello\n");
        fs::write(dir.join("blob.bin"), [1, 0, 2]).unwrap();
        write(&dir, "pic.svg", "<svg/>");
        write(&dir, ".gitignore", "dist/\n");
        write(&root, "secret.txt", "no\n");
        g(&dir, &["init", "-q"]);

        let top = list_dir(&dir, "").await.unwrap();
        let names = |l: &Listing| l.entries.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
        assert_eq!(
            names(&top),
            ["dist", "src", ".gitignore", "b.txt", "blob.bin", "pic.svg"]
        );
        assert_eq!(
            top.entries.iter().find(|e| e.name == "dist").unwrap().ignored,
            Some(true)
        );
        assert_eq!(top.entries.iter().find(|e| e.name == "src").unwrap().ignored, None);
        assert_eq!(names(&list_dir(&dir, "src").await.unwrap()), ["app.ts"]);

        assert_eq!(
            read_view(&dir, "b.txt").unwrap().text.unwrap().replace('\r', ""),
            "hello\n"
        );
        assert_eq!(read_view(&dir, "blob.bin").unwrap().binary, Some(true));
        assert_eq!(read_view(&dir, "pic.svg").unwrap().image, Some(true));
        assert_eq!(read_image(&dir, "pic.svg").unwrap().content_type, "image/svg+xml");
        assert!(read_image(&dir, "b.txt").is_none());

        // Saving: only as the file was opened, and only whole text files inside the folder.
        let opened = read_view(&dir, "b.txt").unwrap();
        assert!(write_text(&dir, "b.txt", "edited\n", Some(opened.mtime)).is_ok());
        assert_eq!(fs::read_to_string(dir.join("b.txt")).unwrap(), "edited\n");
        assert_eq!(
            write_text(&dir, "b.txt", "stale\n", Some(opened.mtime - 1000.0)),
            Err(WriteError::Changed)
        );
        assert!(write_text(&dir, "b.txt", "over\n", None).is_ok());
        assert_eq!(fs::read_to_string(dir.join("b.txt")).unwrap(), "over\n");
        for bad in [
            "blob.bin",
            "pic.svg",
            "../secret.txt",
            "../new.txt",
            "src/../../new.txt",
            ".git/new.txt",
            "b.txt/new.txt",
            "b.txt:stream",
            "src",
            "",
        ] {
            assert_eq!(write_text(&dir, bad, "x", None), Err(WriteError::Refused), "{bad}");
        }
        assert!(!root.join("new.txt").exists());
        // Deleted since it was opened, with its folder: only saving over it makes it again.
        assert_eq!(
            write_text(&dir, "src/gone/a/n.txt", "x", Some(1.0)),
            Err(WriteError::Gone)
        );
        assert!(!dir.join("src/gone").exists());
        let made = write_text(&dir, "src/gone/a/n.txt", "again\n", None).unwrap();
        assert_eq!(made.text.as_deref(), Some("again\n"));
        assert!(write_text(&dir, "src/gone/a/n.txt", "more\n", Some(made.mtime)).is_ok());
        write(&dir, "big.txt", &"x".repeat(300_001));
        assert_eq!(write_text(&dir, "big.txt", "x", None), Err(WriteError::Refused));

        for bad in [
            "../secret.txt",
            root.join("secret.txt").to_str().unwrap(),
            ".git/config",
            "nope.txt",
        ] {
            assert_eq!(within(&dir, bad), None, "{bad}");
            assert!(read_view(&dir, bad).is_none(), "{bad}");
        }
        assert!(list_dir(&dir, "..").await.is_none() && list_dir(&dir, ".git").await.is_none());

        // The folder picker: subfolders only, hidden ones left out, and a way up.
        let folders = list_folders(dir.to_str().unwrap()).unwrap();
        assert_eq!(folders.dirs, ["dist", "src"]);
        assert_eq!(folders.parent.as_deref(), root.to_str());
        assert!(!folders.roots.is_empty());
        assert!(list_folders(dir.join("b.txt").to_str().unwrap()).is_none());
        assert!(list_folders(dir.join("missing").to_str().unwrap()).is_none());
        assert_eq!(
            list_folders("").unwrap().path,
            dirs::home_dir().unwrap().to_string_lossy()
        );
    }

    #[tokio::test]
    async fn a_link_or_junction_is_followed_only_while_it_stays_inside_and_never_into_git() {
        let tmp = tempfile::tempdir().unwrap();
        let root = real(tmp.path()).unwrap();
        let dir = root.join("ws");
        fs::create_dir_all(dir.join("real")).unwrap();
        fs::create_dir(root.join("out")).unwrap();
        write(&dir, "real/in.txt", "in\n");
        write(&root, "out/x.txt", "secret\n");
        g(&dir, &["init", "-q"]);
        link_dir(&dir.join("good"), &dir.join("real"));
        link_dir(&dir.join("bad"), &root.join("out"));
        link_dir(&dir.join("hub"), &dir.join(".git"));

        assert_eq!(within(&dir, "good/in.txt"), Some(dir.join("real").join("in.txt")));
        assert_eq!(
            read_view(&dir, "good/in.txt").unwrap().text.as_deref().map(str::trim),
            Some("in")
        );
        for bad in [
            "bad/x.txt",
            "bad",
            "hub/config",
            "hub",
            ".GIT/config",
            "real/../../out/x.txt",
            "good/../../out/x.txt",
        ] {
            assert_eq!(within(&dir, bad), None, "{bad}");
        }
        for bad in ["bad/new.txt", "hub/new.txt", "bad/a/new.txt"] {
            assert_eq!(write_text(&dir, bad, "x", None), Err(WriteError::Refused), "{bad}");
        }
        assert!(!root.join("out/new.txt").exists() && !dir.join(".git/new.txt").exists());
        assert!(write_text(&dir, "good/new.txt", "x", None).is_ok() && dir.join("real/new.txt").exists());
        let top = list_dir(&dir, "").await.unwrap();
        let entry = |n: &str| top.entries.iter().find(|e| e.name == n).unwrap().clone();
        // A link that leads to a folder inside shows as one; one that leads out shows as nothing, and has no size.
        assert_eq!((entry("good").dir, entry("good").link), (true, Some(true)));
        assert_eq!(
            (entry("bad").dir, entry("bad").link, entry("bad").size),
            (false, Some(true), None)
        );
        assert!(list_dir(&dir, "bad").await.is_none());
        assert!(write_text(&dir, "bad/x.txt", "x", None).is_err());
    }

    #[test]
    fn dir_entry_paths_are_joined_the_way_git_is_given_them() {
        assert_eq!(posix_join("", "a"), "a");
        assert_eq!(posix_join(".", "a"), "a");
        assert_eq!(posix_join("src\\lib/", "a"), "src/lib/a");
        assert_eq!(posix_join("a/../b", "c"), "b/c");
    }

    /// The editor opens text with U+FFFD read only, because saving it would write that over the bytes it stands for.
    #[test]
    fn a_last_byte_that_is_not_utf8_still_shows() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("old.txt"), b"caf\xe9").unwrap();
        let view = read_view(tmp.path(), "old.txt").unwrap();
        assert_eq!(view.text.as_deref(), Some("caf\u{fffd}"));
        // A letter the size limit cut in two is not the file's fault.
        write(
            tmp.path(),
            "long.txt",
            &"\u{e01}".repeat(100_001).replacen('\u{e01}', "ab", 1),
        );
        let view = read_view(tmp.path(), "long.txt").unwrap();
        assert_eq!(view.truncated, Some(true));
        assert!(!view.text.unwrap().contains('\u{fffd}'));
    }
}

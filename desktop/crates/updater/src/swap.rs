//! Putting the new program files in place. A running exe cannot be overwritten on Windows, but it can be renamed: each
//! old file becomes `<name>.old`, the new one takes its name, and the `.old` files are deleted at the next start.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The folder beside the program where a download is unpacked, so that moving it in stays on one volume.
pub const STAGE: &str = "fstack-update";

/// One file's part of a swap, as far as it went.
#[derive(Debug)]
pub struct Moved {
    live: PathBuf,
    /// Where the old file went, once it has.
    old: Option<PathBuf>,
    /// The new file is in place.
    placed: bool,
}

#[derive(Debug)]
pub enum Failure {
    /// A step failed and every file is as it was.
    Undone(io::Error),
    /// A step failed and going back failed too: the `.old` files are what is left of the old version.
    Stuck { error: io::Error, back: io::Error },
}

fn old_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.old"))
}

fn remove_if_there(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Moves `stage/<name>` to `dir/<name>` for each name, the old file of that name aside. A file the old version lacks is
/// just put in place. On a failure everything goes back.
pub fn swap(dir: &Path, stage: &Path, names: &[&str]) -> Result<Vec<Moved>, Failure> {
    let mut done = Vec::new();
    match forward(dir, stage, names, &mut done) {
        Ok(()) => Ok(done),
        Err(error) => match undo(&done) {
            Ok(()) => Err(Failure::Undone(error)),
            Err(back) => Err(Failure::Stuck { error, back }),
        },
    }
}

fn forward(dir: &Path, stage: &Path, names: &[&str], done: &mut Vec<Moved>) -> io::Result<()> {
    for name in names {
        let live = dir.join(name);
        // Pushed first, so that a failure inside this step is undone as far as it got.
        done.push(Moved {
            live: live.clone(),
            old: None,
            placed: false,
        });
        let step = done.last_mut().expect("just pushed");
        if live.exists() {
            let old = old_path(dir, name);
            // One left by an update whose old program was still running at the next start.
            remove_if_there(&old)?;
            std::fs::rename(&live, &old)?;
            step.old = Some(old);
        }
        std::fs::rename(stage.join(name), &live)?;
        step.placed = true;
    }
    Ok(())
}

/// Puts the old files back, in the opposite order.
pub fn undo(done: &[Moved]) -> io::Result<()> {
    for step in done.iter().rev() {
        if step.placed {
            std::fs::remove_file(&step.live)?;
        }
        if let Some(old) = &step.old {
            std::fs::rename(old, &step.live)?;
        }
    }
    Ok(())
}

/// Deletes what an update left: the `.old` files and the stage. An old program that is still exiting holds its file for a
/// moment, so this waits for it, up to 5 s: call it off the UI thread.
pub fn cleanup(dir: &Path, names: &[&str]) {
    let _ = std::fs::remove_dir_all(dir.join(STAGE));
    let mut left: Vec<PathBuf> = names.iter().map(|n| old_path(dir, n)).collect();
    for _ in 0..25 {
        left.retain(|p| p.exists() && std::fs::remove_file(p).is_err());
        if left.is_empty() {
            return;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const NAMES: [&str; 2] = ["fstack.exe", "fgraph.exe"];

    /// An install folder holding the old files, and a stage holding the new ones.
    fn lab() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let (dir, stage) = (root.path().join("app"), root.path().join("app").join(STAGE));
        fs::create_dir_all(&stage).unwrap();
        for n in NAMES {
            fs::write(dir.join(n), format!("old {n}")).unwrap();
            fs::write(stage.join(n), format!("new {n}")).unwrap();
        }
        (root, dir, stage)
    }

    fn read(dir: &Path, name: &str) -> String {
        fs::read_to_string(dir.join(name)).unwrap()
    }

    #[test]
    fn moves_the_new_files_in_and_keeps_the_old_ones_as_old() {
        let (_root, dir, stage) = lab();
        swap(&dir, &stage, &NAMES).unwrap();
        assert_eq!(
            (read(&dir, "fstack.exe"), read(&dir, "fgraph.exe")),
            ("new fstack.exe".into(), "new fgraph.exe".into())
        );
        assert_eq!(read(&dir, "fstack.exe.old"), "old fstack.exe");
        assert_eq!(read(&dir, "fgraph.exe.old"), "old fgraph.exe");
        // The next start deletes them, and the stage.
        cleanup(&dir, &NAMES);
        assert!(!dir.join("fstack.exe.old").exists() && !dir.join("fgraph.exe.old").exists() && !stage.exists());
        assert_eq!(read(&dir, "fstack.exe"), "new fstack.exe");
    }

    #[test]
    fn a_file_the_old_version_lacks_is_put_in_place_and_a_stale_old_one_is_replaced() {
        let (_root, dir, stage) = lab();
        fs::remove_file(dir.join("fgraph.exe")).unwrap();
        fs::write(dir.join("fstack.exe.old"), "older").unwrap();
        swap(&dir, &stage, &NAMES).unwrap();
        assert_eq!(read(&dir, "fgraph.exe"), "new fgraph.exe");
        assert!(!dir.join("fgraph.exe.old").exists());
        assert_eq!(read(&dir, "fstack.exe.old"), "old fstack.exe");
    }

    #[test]
    fn a_failure_in_the_second_file_puts_the_first_back() {
        let (_root, dir, stage) = lab();
        // The second old file cannot be moved aside: a folder holds its place.
        fs::create_dir_all(dir.join("fgraph.exe.old").join("held")).unwrap();
        let Err(Failure::Undone(_)) = swap(&dir, &stage, &NAMES) else {
            panic!("the swap goes back");
        };
        assert_eq!(
            (read(&dir, "fstack.exe"), read(&dir, "fgraph.exe")),
            ("old fstack.exe".into(), "old fgraph.exe".into())
        );
        assert!(!dir.join("fstack.exe.old").exists());
        // The new second file never left the stage.
        assert_eq!(read(&stage, "fgraph.exe"), "new fgraph.exe");
    }

    #[test]
    fn a_new_file_that_cannot_be_placed_undoes_both_steps() {
        let (_root, dir, stage) = lab();
        fs::remove_file(stage.join("fgraph.exe")).unwrap();
        let Err(Failure::Undone(_)) = swap(&dir, &stage, &NAMES) else {
            panic!("the swap goes back");
        };
        assert_eq!(
            (read(&dir, "fstack.exe"), read(&dir, "fgraph.exe")),
            ("old fstack.exe".into(), "old fgraph.exe".into())
        );
        assert!(!dir.join("fstack.exe.old").exists() && !dir.join("fgraph.exe.old").exists());
    }

    #[test]
    fn undo_restores_a_finished_swap() {
        let (_root, dir, stage) = lab();
        let done = swap(&dir, &stage, &NAMES).unwrap();
        undo(&done).unwrap();
        assert_eq!(
            (read(&dir, "fstack.exe"), read(&dir, "fgraph.exe")),
            ("old fstack.exe".into(), "old fgraph.exe".into())
        );
        assert!(!dir.join("fstack.exe.old").exists());
    }

    #[test]
    fn undo_reports_a_file_it_cannot_bring_back() {
        let (_root, dir, stage) = lab();
        let done = swap(&dir, &stage, &NAMES).unwrap();
        fs::remove_file(dir.join("fgraph.exe.old")).unwrap();
        assert!(undo(&done).is_err());
    }
}

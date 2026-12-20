//! Helpers for tests that need a scratch repository or a link. Git here is the real one, run only in temporary folders.

use std::path::Path;
use std::process::Command;

/// A command with no console window, so a test never flashes one at the user.
pub fn quiet(program: &str) -> Command {
    let mut c = Command::new(program);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000);
    c
}

/// Runs git in `dir` as a fixed user, and returns what it printed. Panics when git fails.
pub fn git(dir: &Path, args: &[&str]) -> String {
    let out = quiet("git")
        .args(["-c", "user.email=t@t", "-c", "user.name=t"])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

pub fn write(dir: &Path, name: &str, text: &str) {
    std::fs::write(dir.join(name), text).unwrap();
}

/// A folder link: a junction on Windows, which needs no privilege, and a symbolic link elsewhere.
pub fn link_dir(link: &Path, target: &Path) {
    #[cfg(windows)]
    {
        let r = quiet("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(r.status.success(), "mklink: {}", String::from_utf8_lossy(&r.stdout));
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
}

/// A file link, when this user may make one (on Windows it needs Developer Mode or elevation).
pub fn link_file(link: &Path, target: &Path) -> bool {
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(target, link);
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(target, link);
    made.is_ok()
}

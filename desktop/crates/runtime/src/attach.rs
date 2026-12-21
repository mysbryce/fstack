//! A file attached to a message, written into the workspace folder (`saveAttachment` of server/main.ts).

use crate::validate::ApiError;
use base64::Engine;
use base64::alphabet::STANDARD;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use fstack_folder::changes::inside;
use fstack_folder::graph::FSTACK_IGNORE;
use regex::Regex;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::Path;
use std::sync::LazyLock;

/// The largest file a message may carry.
pub const MAX_FILE: usize = 20 * 1024 * 1024;

static UNSAFE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\p{L}\p{M}\p{N}._-]+").expect("a fixed pattern"));

/// `Buffer.from(text, "base64")` reads what it can: characters outside the alphabet are skipped, padding is optional.
fn decode(text: &str) -> Vec<u8> {
    let engine = GeneralPurpose::new(
        &STANDARD,
        GeneralPurposeConfig::new()
            .with_decode_padding_mode(DecodePaddingMode::Indifferent)
            .with_decode_allow_trailing_bits(true),
    );
    let clean: String = text
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/'))
        .collect();
    engine.decode(clean).unwrap_or_default()
}

/// What a file name keeps: letters (Thai too), digits, dot, dash and underscore, at most 80 characters.
// shortcut: no Unicode normalisation of the name (Bun used NFC); add it when a name from a Mac shows up as two files.
fn safe_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let swapped = UNSAFE.replace_all(base, "-");
    let kept = swapped.trim_start_matches(['.', '-']);
    let tail: String = kept
        .chars()
        .rev()
        .take(80)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    if tail.is_empty() { "file".into() } else { tail }
}

/// Writes an attached file under `<cwd>/.fstack/attachments` and returns its full path, for the message.
pub fn save_attachment(cwd: &Path, name: &str, base64: &str) -> Result<String, ApiError> {
    let data = decode(base64);
    if data.is_empty() {
        return Err(ApiError::new(400, "err.emptyFile"));
    }
    if data.len() > MAX_FILE {
        return Err(ApiError::new(413, "err.tooLarge"));
    }
    let safe = safe_name(name);
    let root = cwd.join(".fstack");
    // .fstack or attachments could be a link or junction to somewhere else: write only inside the workspace folder, and
    // check each level before making the next, so nothing is made outside either.
    let outside = || ApiError::new(400, "err.attachOutside");
    fs::create_dir_all(&root).map_err(ApiError::server)?;
    if !inside(cwd, ".fstack/.gitignore") {
        return Err(outside());
    }
    fs::create_dir_all(root.join("attachments")).map_err(ApiError::server)?;
    if !inside(cwd, ".fstack/attachments/file") {
        return Err(outside());
    }
    // create_new never follows a link already there, also a broken one.
    match OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(root.join(".gitignore"))
    {
        Ok(mut f) => f.write_all(FSTACK_IGNORE.as_bytes()).map_err(ApiError::server)?,
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
        Err(e) => return Err(ApiError::server(e)),
    }
    let stamp = jiff::Timestamp::now().strftime("%Y%m%d-%H%M%S").to_string();
    for i in 0.. {
        let file = root.join("attachments").join(format!(
            "{stamp}{}-{safe}",
            if i > 0 { format!("-{i}") } else { String::new() }
        ));
        match OpenOptions::new().write(true).create_new(true).open(&file) {
            Ok(mut f) => {
                f.write_all(&data).map_err(ApiError::server)?;
                // Full path: the folder may be given relative to the app, and a queued message may outlive a folder change.
                let full = std::path::absolute(&file).unwrap_or(file);
                return Ok(full.to_string_lossy().replace('\\', "/"));
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists && i <= 50 => {}
            Err(e) => return Err(ApiError::server(e)),
        }
    }
    unreachable!("the loop ends by returning")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_a_safe_file_name() {
        assert_eq!(safe_name("C:\\a\\b/ภาพ ของ.png"), "ภาพ-ของ.png");
        assert_eq!(safe_name("..\\.secret"), "secret");
        assert_eq!(safe_name("***"), "file");
        assert_eq!(safe_name(&"x".repeat(100)).len(), 80);
    }

    #[test]
    fn writes_into_the_folder_and_never_over_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = ("aGVsbG8=", "aGVsbG8");
        let first = save_attachment(dir.path(), "x.txt", a).unwrap();
        let second = save_attachment(dir.path(), "x.txt", b).unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::read_to_string(&first).unwrap(), "hello");
        assert_eq!(fs::read_to_string(&second).unwrap(), "hello");
        assert!(first.contains("/.fstack/attachments/") && !first.contains('\\'));
        assert_eq!(
            fs::read_to_string(dir.path().join(".fstack/.gitignore")).unwrap(),
            FSTACK_IGNORE
        );
        assert_eq!(
            save_attachment(dir.path(), "x", "!!!").unwrap_err().key,
            "err.emptyFile"
        );
    }

    /// A junction (Windows) or symbolic link (elsewhere) at `link` that leads to `target`.
    fn link_dir(link: &Path, target: &Path) {
        #[cfg(windows)]
        {
            let r = std::process::Command::new("cmd")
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

    #[test]
    fn a_file_over_20_mb_is_refused_and_one_of_exactly_20_mb_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let engine = base64::engine::general_purpose::STANDARD;
        let big = engine.encode(vec![b'x'; MAX_FILE + 1]);
        let err = save_attachment(dir.path(), "big.bin", &big).unwrap_err();
        assert_eq!((err.status, err.key.as_str()), (413, "err.tooLarge"));
        assert!(
            !dir.path().join(".fstack").exists(),
            "nothing is written for a refused file"
        );
        let exact = engine.encode(vec![b'x'; MAX_FILE]);
        let path = save_attachment(dir.path(), "exact.bin", &exact).unwrap();
        assert_eq!(fs::metadata(path).unwrap().len(), MAX_FILE as u64);
    }

    #[test]
    fn nothing_is_written_when_fstack_or_its_attachments_folder_leads_out_of_the_folder() {
        let top = tempfile::tempdir().unwrap();
        let (ws, out) = (top.path().join("ws"), top.path().join("out"));
        fs::create_dir_all(&ws).unwrap();
        fs::create_dir_all(out.join("attachments")).unwrap();
        // .fstack itself is the link.
        link_dir(&ws.join(".fstack"), &out);
        let err = save_attachment(&ws, "a.txt", "aGVsbG8=").unwrap_err();
        assert_eq!((err.status, err.key.as_str()), (400, "err.attachOutside"));
        assert_eq!(fs::read_dir(out.join("attachments")).unwrap().count(), 0);
        assert!(!out.join(".gitignore").exists());

        // Only the attachments folder is the link.
        let ws2 = top.path().join("ws2");
        let out2 = top.path().join("out2");
        fs::create_dir_all(ws2.join(".fstack")).unwrap();
        fs::create_dir_all(&out2).unwrap();
        link_dir(&ws2.join(".fstack").join("attachments"), &out2);
        let err = save_attachment(&ws2, "a.txt", "aGVsbG8=").unwrap_err();
        assert_eq!(err.key, "err.attachOutside");
        assert_eq!(fs::read_dir(&out2).unwrap().count(), 0);
    }
}

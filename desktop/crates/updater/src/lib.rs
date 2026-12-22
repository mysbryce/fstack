//! The GitHub Releases check and self-update.
//!
//! # The API
//!
//! One [`Updater`] for the app. Every method blocks (the check asks GitHub, the update downloads), so call them off the UI
//! thread.
//!
//! - [`Updater::info`] is `GET /api/update`: the newest release, whether it is newer than [`VERSION`], and whether this
//!   copy can update right now (`can_update`, else `reason` in the language asked). The answer is kept for an hour, and a
//!   failed check is kept like one, so it is not retried before the hour is up.
//! - [`Updater::apply`] is `POST /api/update`: downloads the release's `fstack-windows-x64.zip`, checks its SHA-256
//!   against the `.sha256` file published beside it, and swaps the files beside the running program. It takes the
//!   runtime's `busy()`, and refuses while a turn is running. It returns [`Applied`], or a [`UpdateError`] with the
//!   files as they were. [`Updater::phase`] says which step it is on while it runs.
//! - [`Applied::restart`] then starts the new program with the arguments given and ends this one. Save and shut the
//!   runtime down first. It returns only when the new program cannot start, after putting the old files back.
//! - [`cleanup`] deletes the old files a swap left: call it at start.
//!
//! `FSTACK_RELEASES_URL` replaces GitHub's address, for tests only.

mod cli;
mod rules;
mod swap;
#[cfg(test)]
mod testing;

pub use cli::main;
pub use rules::{Asset, RELEASES_URL, Release};

use fstack_core::{Locale, Param, Params, translate};
use rules::{DOWNLOADS_URL, State, is_newer, parse_checksum, parse_release, pick_assets, refusal};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::convert::Infallible;
use std::error::Error;
use std::fmt;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use swap::{Failure, Moved, STAGE};

/// The version of this build: the `version` in desktop/Cargo.toml, which must equal the release's tag.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const CACHE: Duration = Duration::from_secs(3600);
const ZIP: &str = "fstack-windows-x64.zip";
/// The program and the console program its sessions run: `fgraph.exe` ships beside `fstack.exe`.
const FILES: [&str; 2] = ["fstack.exe", "fgraph.exe"];
const MAX_JSON: u64 = 5_000_000;
const MAX_ZIP: u64 = 1_000_000_000;

// shortcut: Windows x64 only, as the release has no other build; add the other platforms' zips when they ship.
fn zip_name() -> Option<&'static str> {
    cfg!(all(windows, target_arch = "x86_64")).then_some(ZIP)
}

/// What an update is doing now, in the order it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Download,
    Verify,
    Swap,
    Restart,
}

impl Phase {
    /// The locale key of the step's name.
    pub fn key(self) -> &'static str {
        match self {
            Phase::Download => "update.phase.download",
            Phase::Verify => "update.phase.verify",
            Phase::Swap => "update.phase.swap",
            Phase::Restart => "update.phase.relaunch",
        }
    }
}

/// What the update notice shows (`UpdateInfo` of the page).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    pub current: String,
    /// The newest release; None when there is none yet or GitHub could not be asked.
    pub latest: Option<String>,
    /// `latest` is newer than `current`.
    pub available: bool,
    /// The release notes, Markdown.
    pub notes: String,
    pub url: String,
    /// This copy can update itself right now.
    pub can_update: bool,
    /// Why not, in the language asked for; empty when it can.
    pub reason: String,
    /// Set while an update runs.
    pub phase: Option<Phase>,
}

/// Why an update did not happen: a locale key and its parameters, as the runtime's `ApiError`.
#[derive(Debug, Clone, PartialEq)]
pub struct UpdateError {
    pub key: &'static str,
    pub params: Option<Params>,
}

impl UpdateError {
    fn new(key: &'static str) -> Self {
        Self { key, params: None }
    }

    /// A step that failed, and what it said.
    fn step(key: &'static str, step: &str, message: impl fmt::Display) -> Self {
        Self::new(key).and("step", step).and("message", message)
    }

    fn and(mut self, name: &str, value: impl fmt::Display) -> Self {
        self.params
            .get_or_insert_with(Params::new)
            .insert(name.into(), Param::from(value.to_string()));
        self
    }

    pub fn message(&self, locale: Locale) -> String {
        translate(locale, self.key, self.params.as_ref())
    }
}

impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message(Locale::En))
    }
}

impl Error for UpdateError {}

/// The error of a step that failed before anything changed.
fn failed<E: fmt::Display>(step: &'static str) -> impl FnOnce(E) -> UpdateError {
    move |e| UpdateError::step("err.updateFailed", step, e)
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn client(timeout: Duration) -> Result<reqwest::blocking::Client, reqwest::Error> {
    reqwest::blocking::Client::builder()
        .user_agent("fstack")
        .connect_timeout(Duration::from_secs(10))
        .timeout(timeout)
        .build()
}

pub struct Updater {
    url: String,
    current: String,
    /// Where a release's files may come from.
    allowed: Option<String>,
    ttl: Duration,
    /// The newest release, as asked for at that time. A failed check is kept like an answer.
    cache: Mutex<Option<(Instant, Option<Release>)>>,
    phase: Arc<Mutex<Option<Phase>>>,
}

impl Default for Updater {
    fn default() -> Self {
        Self::new()
    }
}

impl Updater {
    pub fn new() -> Self {
        let url = std::env::var("FSTACK_RELEASES_URL").ok().filter(|u| !u.is_empty());
        Self::with(url.as_deref().unwrap_or(RELEASES_URL), VERSION)
    }

    /// An updater that asks `url` and takes itself for version `current`, for a check that must not reach GitHub.
    pub fn with(url: &str, current: &str) -> Self {
        // Whatever the answer says, a download comes from GitHub's release files, or from the test server's own address.
        let allowed = match url == RELEASES_URL {
            true => Some(DOWNLOADS_URL.to_owned()),
            false => reqwest::Url::parse(url)
                .ok()
                .map(|u| u.origin().ascii_serialization() + "/"),
        };
        Self {
            url: url.to_owned(),
            current: current.to_owned(),
            allowed,
            ttl: CACHE,
            cache: Mutex::new(None),
            phase: Arc::default(),
        }
    }

    /// The step an update is on, or None.
    pub fn phase(&self) -> Option<Phase> {
        *lock(&self.phase)
    }

    fn set(&self, phase: Phase) {
        *lock(&self.phase) = Some(phase);
    }

    /// The newest release, asked for at most once an hour. The lock is held while asking, so callers at the same moment
    /// wait for the one request instead of making their own.
    fn latest(&self) -> Option<Release> {
        let mut cache = lock(&self.cache);
        if let Some((at, release)) = &*cache
            && at.elapsed() < self.ttl
        {
            return release.clone();
        }
        let release = ask(&self.url).unwrap_or_else(|err| {
            eprintln!("fstack: update check failed: {err}");
            None
        });
        *cache = Some((Instant::now(), release.clone()));
        release
    }

    /// The zip and its checksum, when this computer has a download and it is on a trusted address.
    fn assets<'a>(&self, release: &'a Release) -> Option<(&'a Asset, &'a Asset)> {
        let (zip, sum) = pick_assets(release, zip_name()?)?;
        let allowed = self.allowed.as_deref()?;
        [zip, sum]
            .iter()
            .all(|a| a.url.starts_with(allowed))
            .then_some((zip, sum))
    }

    /// `busy`: a session in some workspace is running a turn (`Runtime::busy`).
    pub fn info(&self, locale: Locale, busy: bool) -> Info {
        let release = self.latest();
        let phase = self.phase();
        let available = release.as_ref().is_some_and(|r| is_newer(&r.version, &self.current));
        let mut info = Info {
            current: self.current.clone(),
            latest: release.as_ref().map(|r| r.version.clone()),
            available,
            notes: release.as_ref().map_or_else(String::new, |r| r.notes.clone()),
            url: release.as_ref().map_or_else(String::new, |r| r.url.clone()),
            can_update: false,
            reason: String::new(),
            phase,
        };
        // While it runs, the checks would only find the update's own changes.
        if let Some(release) = release.filter(|_| available && phase.is_none()) {
            let why = refusal(&State {
                asset: self.assets(&release).is_some(),
                busy,
            });
            info.can_update = why.is_none();
            info.reason = why.map_or_else(String::new, |key| translate(locale, key, None));
        }
        info
    }

    /// Downloads the newest release, checks it and swaps it in beside the running program. The old program keeps running
    /// until [`Applied::restart`]. `busy` is asked again after the download: a turn may have started meanwhile.
    pub fn apply(&self, busy: impl Fn() -> bool) -> Result<Applied, UpdateError> {
        let exe = std::env::current_exe().map_err(failed("swap"))?;
        self.apply_to(&exe, busy)
    }

    fn apply_to(&self, exe: &Path, busy: impl Fn() -> bool) -> Result<Applied, UpdateError> {
        {
            let mut phase = lock(&self.phase);
            if phase.is_some() {
                return Err(UpdateError::new("err.updateRunning"));
            }
            *phase = Some(Phase::Download);
        }
        let applied = self.run(exe, &busy);
        if applied.is_err() {
            *lock(&self.phase) = None;
        }
        applied
    }

    fn run(&self, exe: &Path, busy: &dyn Fn() -> bool) -> Result<Applied, UpdateError> {
        let release = self
            .latest()
            .filter(|r| is_newer(&r.version, &self.current))
            .ok_or_else(|| UpdateError::new("err.updateNone"))?;
        let (zip, sum) = self
            .assets(&release)
            .ok_or_else(|| UpdateError::new("err.updateNoAsset"))?;
        let idle = || {
            if busy() {
                Err(UpdateError::new("err.updateBusy"))
            } else {
                Ok(())
            }
        };
        idle()?;

        let dir = exe
            .parent()
            .ok_or_else(|| failed("swap")("the program has no folder"))?;
        let stage = Stage::new(dir.join(STAGE)).map_err(failed("download"))?;

        let want = text(&sum.url).map_err(failed("download"))?;
        let file = stage.0.join("download.zip");
        let got = download(&zip.url, &file).map_err(failed("download"))?;

        self.set(Phase::Verify);
        let want = parse_checksum(&want).ok_or_else(|| failed("verify")("the checksum file holds no SHA-256"))?;
        if got != want {
            return Err(UpdateError::new("err.updateChecksum"));
        }
        idle()?;

        self.set(Phase::Swap);
        unpack(&file, &stage.0).map_err(failed("swap"))?;
        let moved = swap::swap(dir, &stage.0, &FILES).map_err(|failure| match failure {
            Failure::Undone(e) => UpdateError::step("err.updateRolledBack", "swap", e),
            Failure::Stuck { error, back } => {
                UpdateError::step("err.updateStuckFiles", "swap", error).and("back", back)
            }
        })?;

        self.set(Phase::Restart);
        Ok(Applied {
            version: release.version,
            exe: dir.join(FILES[0]),
            moved,
            phase: self.phase.clone(),
        })
    }
}

/// An update that is in place on disk and waits for the restart.
#[derive(Debug)]
pub struct Applied {
    /// The version now installed.
    pub version: String,
    exe: PathBuf,
    moved: Vec<Moved>,
    phase: Arc<Mutex<Option<Phase>>>,
}

impl Applied {
    /// Starts the new program hidden, with `args`, and ends this process. It returns only when the new program cannot
    /// start: the old files are back by then, and the error says so.
    pub fn restart(self, args: &[String]) -> Result<Infallible, UpdateError> {
        let exe = self.exe.clone();
        self.relaunch(&exe, args)
    }

    fn relaunch(self, exe: &Path, args: &[String]) -> Result<Infallible, UpdateError> {
        let Err(error) = spawn(exe, args) else {
            std::process::exit(0);
        };
        *lock(&self.phase) = None;
        Err(match swap::undo(&self.moved) {
            Ok(()) => UpdateError::step("err.updateRolledBack", "restart", error),
            Err(back) => UpdateError::step("err.updateStuckFiles", "restart", error).and("back", back),
        })
    }
}

/// Deletes the old files a swap left beside the program, and its stage. Call it at start, off the UI thread: the old
/// program may still be exiting, and this waits for it, up to 5 s.
pub fn cleanup() {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        swap::cleanup(dir, &FILES);
    }
}

/// A folder for the download, deleted when the update ends one way or the other.
struct Stage(PathBuf);

impl Stage {
    fn new(path: PathBuf) -> io::Result<Self> {
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// GitHub's "latest release", or None when there is none yet (404).
fn ask(url: &str) -> Result<Option<Release>, Box<dyn Error>> {
    let res = client(Duration::from_secs(10))?
        .get(url)
        .header("accept", "application/vnd.github+json")
        .send()?;
    if res.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let json: Value = serde_json::from_reader(res.error_for_status()?.take(MAX_JSON))?;
    Ok(parse_release(&json))
}

fn text(url: &str) -> Result<String, Box<dyn Error>> {
    let mut text = String::new();
    client(Duration::from_secs(30))?
        .get(url)
        .send()?
        .error_for_status()?
        .take(MAX_JSON)
        .read_to_string(&mut text)?;
    Ok(text)
}

/// Writes the download to `to` and returns its SHA-256, as lowercase hex.
fn download(url: &str, to: &Path) -> Result<String, Box<dyn Error>> {
    // shortcut: the whole download gets 30 minutes, not an idle timeout; add one if a slow link ever needs longer.
    let mut res = client(Duration::from_secs(1800))?
        .get(url)
        .send()?
        .error_for_status()?
        .take(MAX_ZIP);
    let mut file = File::create(to)?;
    let mut hash = Sha256::new();
    let mut buf = vec![0; 64 * 1024];
    loop {
        let n = res.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        file.write_all(&buf[..n])?;
    }
    Ok(hex(&hash.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Takes the program files out of the zip by name, so that nothing else in it can land anywhere.
fn unpack(zip: &Path, to: &Path) -> Result<(), Box<dyn Error>> {
    let mut archive = zip::ZipArchive::new(File::open(zip)?)?;
    for name in FILES {
        let mut entry = archive.by_name(name).map_err(|e| format!("{name}: {e}"))?;
        let mut file = File::create(to.join(name))?;
        io::copy(&mut entry, &mut file)?;
        // On the disk before it takes the place of the program that runs.
        file.sync_all()?;
    }
    Ok(())
}

fn spawn(exe: &Path, args: &[String]) -> io::Result<()> {
    let mut command = std::process::Command::new(exe);
    // Its output stays the caller's, so a shell that waits on the pipe sees the new program's too.
    command.args(args).stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // No console window, and its own process group so that it outlives this one.
        command.creation_flags(0x0800_0000 | 0x0000_0200);
    }
    command.spawn().map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Server, release, zip_of};
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn every_message_resolves_in_both_languages() {
        let keys = [
            "err.updateNone",
            "err.updateNoAsset",
            "err.updateBusy",
            "err.updateRunning",
            "err.updateFailed",
            "err.updateChecksum",
            "err.updateRolledBack",
            "err.updateStuckFiles",
            Phase::Download.key(),
            Phase::Verify.key(),
            Phase::Swap.key(),
            Phase::Restart.key(),
        ];
        for locale in Locale::ALL {
            for key in keys {
                assert!(locale.messages().contains_key(key), "{key} in {}", locale.id());
            }
        }
    }

    #[test]
    fn asks_for_the_newest_release_once_an_hour() {
        let server = Server::start();
        server.serve("/latest", 200, release("v0.2.0", &server.url, &[]));
        let mut updater = Updater::with(&format!("{}/latest", server.url), "0.1.0");
        let info = updater.info(Locale::En, false);
        assert_eq!((info.latest.as_deref(), info.available), (Some("0.2.0"), true));
        assert_eq!(info.notes, "Notes for v0.2.0");
        assert_eq!(info.current, "0.1.0");
        updater.info(Locale::En, false);
        assert_eq!(server.hits("/latest"), 1);
        updater.ttl = Duration::ZERO;
        updater.info(Locale::En, false);
        assert_eq!(server.hits("/latest"), 2);
        // The same version is no update.
        assert!(
            !Updater::with(&format!("{}/latest", server.url), "0.2.0")
                .info(Locale::En, false)
                .available
        );
    }

    #[test]
    fn a_missing_release_and_a_failed_check_give_no_notice_and_are_not_asked_again() {
        let server = Server::start();
        server.serve("/none", 404, Value::Null);
        server.serve("/broken", 500, Value::Null);
        for path in ["/none", "/broken", "/gone"] {
            let updater = Updater::with(&format!("{}{path}", server.url), "0.1.0");
            let info = updater.info(Locale::En, false);
            assert_eq!(
                (info.latest, info.available, info.can_update),
                (None, false, false),
                "{path}"
            );
            updater.info(Locale::En, false);
            assert!(server.hits(path) <= 1, "{path}");
        }
        // Nobody listens there.
        let info = Updater::with("http://127.0.0.1:1/latest", "0.1.0").info(Locale::En, false);
        assert!(!info.available);
    }

    fn app() -> (tempfile::TempDir, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        for name in FILES {
            fs::write(root.path().join(name), format!("old {name}")).unwrap();
        }
        let exe = root.path().join("fstack.exe");
        (root, exe)
    }

    fn read(dir: &Path, name: &str) -> String {
        fs::read_to_string(dir.join(name)).unwrap()
    }

    /// A server with release v0.2.0, its zip and the checksum of `sum_of` (the zip itself when None).
    fn serve_release(sum_of: Option<&[u8]>, zip: Vec<u8>) -> (Server, Updater) {
        let server = Server::start();
        let sum = hex(&Sha256::digest(sum_of.unwrap_or(&zip)));
        server.serve(
            "/latest",
            200,
            release("v0.2.0", &server.url, &[ZIP, "fstack-windows-x64.zip.sha256"]),
        );
        server.serve_bytes("/dl/fstack-windows-x64.zip", 200, zip);
        server.serve_bytes(
            "/dl/fstack-windows-x64.zip.sha256",
            200,
            format!("{sum}  {ZIP}\n").into_bytes(),
        );
        let updater = Updater::with(&format!("{}/latest", server.url), "0.1.0");
        (server, updater)
    }

    fn new_zip() -> Vec<u8> {
        zip_of(&[
            ("fstack.exe", "new fstack.exe"),
            ("fgraph.exe", "new fgraph.exe"),
            ("README", "ignored"),
        ])
    }

    #[test]
    fn an_update_puts_the_new_files_in_and_leaves_the_old_ones_for_the_next_start() {
        let (_root, exe) = app();
        let dir = exe.parent().unwrap();
        let (server, updater) = serve_release(None, new_zip());
        let info = updater.info(Locale::En, false);
        assert!(info.can_update, "{}", info.reason);
        let applied = updater.apply_to(&exe, || false).unwrap();
        assert_eq!(applied.version, "0.2.0");
        assert_eq!(
            (read(dir, "fstack.exe"), read(dir, "fgraph.exe")),
            ("new fstack.exe".into(), "new fgraph.exe".into())
        );
        assert_eq!(
            (read(dir, "fstack.exe.old"), read(dir, "fgraph.exe.old")),
            ("old fstack.exe".into(), "old fgraph.exe".into())
        );
        assert!(!dir.join(STAGE).exists() && !dir.join("README").exists());
        // While it waits for the restart, the notice shows the step and offers nothing.
        let info = updater.info(Locale::En, false);
        assert_eq!((info.phase, info.can_update), (Some(Phase::Restart), false));
        assert_eq!(updater.apply_to(&exe, || false).unwrap_err().key, "err.updateRunning");
        assert_eq!(server.hits("/dl/fstack-windows-x64.zip"), 1);
        swap::cleanup(dir, &FILES);
        assert!(!dir.join("fstack.exe.old").exists());
    }

    /// A second download is saved as `fstack (1).exe`: started again, that one would offer the same update for ever.
    #[test]
    fn a_renamed_program_restarts_as_the_new_one() {
        let (_root, exe) = app();
        let renamed = exe.with_file_name("fstack (1).exe");
        fs::rename(&exe, &renamed).unwrap();
        let (_server, updater) = serve_release(None, new_zip());
        let applied = updater.apply_to(&renamed, || false).unwrap();
        assert_eq!(fs::read_to_string(&applied.exe).unwrap(), "new fstack.exe");
    }

    #[test]
    fn a_download_that_does_not_match_its_checksum_changes_nothing() {
        let (_root, exe) = app();
        let dir = exe.parent().unwrap();
        let (_server, updater) = serve_release(Some(b"some other file"), new_zip());
        let err = updater.apply_to(&exe, || false).unwrap_err();
        assert_eq!(err.key, "err.updateChecksum");
        assert_eq!(
            (read(dir, "fstack.exe"), read(dir, "fgraph.exe")),
            ("old fstack.exe".into(), "old fgraph.exe".into())
        );
        assert!(!dir.join("fstack.exe.old").exists() && !dir.join(STAGE).exists());
        assert_eq!(updater.phase(), None);
        // And the notice is back to offering it.
        assert!(updater.info(Locale::En, false).can_update);
    }

    #[test]
    fn a_checksum_file_that_holds_no_hash_is_refused() {
        let (_root, exe) = app();
        let (server, updater) = serve_release(None, new_zip());
        server.serve_bytes(
            "/dl/fstack-windows-x64.zip.sha256",
            200,
            b"<html>not a checksum</html>".to_vec(),
        );
        let err = updater.apply_to(&exe, || false).unwrap_err();
        assert_eq!(
            (err.key, err.params.unwrap()["step"].to_string()),
            ("err.updateFailed", "verify".into())
        );
        assert_eq!(read(exe.parent().unwrap(), "fstack.exe"), "old fstack.exe");
    }

    #[test]
    fn a_download_that_fails_changes_nothing() {
        let (_root, exe) = app();
        let (server, updater) = serve_release(None, new_zip());
        server.serve_bytes("/dl/fstack-windows-x64.zip", 500, vec![]);
        let err = updater.apply_to(&exe, || false).unwrap_err();
        assert_eq!(err.key, "err.updateFailed");
        assert!(err.message(Locale::En).contains("download"));
        assert_eq!(read(exe.parent().unwrap(), "fstack.exe"), "old fstack.exe");
        assert!(!exe.parent().unwrap().join(STAGE).exists());
    }

    #[test]
    fn refuses_while_a_turn_runs_before_the_download_and_again_after_it() {
        let (_root, exe) = app();
        let dir = exe.parent().unwrap();
        let (server, updater) = serve_release(None, new_zip());
        let info = updater.info(Locale::En, true);
        assert_eq!(
            (info.can_update, info.reason.as_str()),
            (
                false,
                "The team is working. Stop every session in every workspace, then update."
            )
        );
        assert_eq!(updater.apply_to(&exe, || true).unwrap_err().key, "err.updateBusy");
        assert_eq!(server.hits("/dl/fstack-windows-x64.zip"), 0);
        // A turn that starts during the download is caught by the second look.
        let looks = AtomicUsize::new(0);
        let err = updater
            .apply_to(&exe, || looks.fetch_add(1, Ordering::SeqCst) >= 1)
            .unwrap_err();
        assert_eq!(err.key, "err.updateBusy");
        assert_eq!(server.hits("/dl/fstack-windows-x64.zip"), 1);
        assert_eq!(read(dir, "fstack.exe"), "old fstack.exe");
        assert!(!dir.join(STAGE).exists());
    }

    #[test]
    fn a_release_with_no_download_for_this_computer_or_from_elsewhere_cannot_update() {
        let server = Server::start();
        let latest = format!("{}/latest", server.url);
        server.serve(
            "/latest",
            200,
            release("v0.2.0", &server.url, &["fstack-windows-x64.zip"]),
        );
        let info = Updater::with(&latest, "0.1.0").info(Locale::En, false);
        assert!(info.available && !info.can_update, "no checksum file");
        assert!(info.reason.contains("no download"));
        assert_eq!(
            Updater::with(&latest, "0.1.0")
                .apply_to(&app().1, || false)
                .unwrap_err()
                .key,
            "err.updateNoAsset"
        );
        // Files listed on another host are not fetched.
        server.serve(
            "/latest",
            200,
            release("v0.2.0", "http://127.0.0.2:9", &[ZIP, "fstack-windows-x64.zip.sha256"]),
        );
        assert!(!Updater::with(&latest, "0.1.0").info(Locale::En, false).can_update);
        // Nor are GitHub's, from a test server's answer.
        server.serve(
            "/latest",
            200,
            release(
                "v0.2.0",
                "https://github.com/mysbryce/fstack/releases",
                &[ZIP, "fstack-windows-x64.zip.sha256"],
            ),
        );
        assert!(!Updater::with(&latest, "0.1.0").info(Locale::En, false).can_update);
    }

    #[test]
    fn there_is_nothing_to_apply_without_a_newer_release() {
        let (_root, exe) = app();
        let (_server, mut updater) = serve_release(None, new_zip());
        updater.current = "0.2.0".into();
        assert_eq!(updater.apply_to(&exe, || false).unwrap_err().key, "err.updateNone");
        assert_eq!(updater.phase(), None);
    }

    #[test]
    fn a_zip_without_a_program_file_changes_nothing() {
        let (_root, exe) = app();
        let dir = exe.parent().unwrap();
        let (_server, updater) = serve_release(None, zip_of(&[("fstack.exe", "new fstack.exe")]));
        let err = updater.apply_to(&exe, || false).unwrap_err();
        assert_eq!(err.key, "err.updateFailed");
        assert!(err.message(Locale::En).contains("fgraph.exe"), "{err}");
        assert_eq!(
            (read(dir, "fstack.exe"), read(dir, "fgraph.exe")),
            ("old fstack.exe".into(), "old fgraph.exe".into())
        );
        assert!(!dir.join(STAGE).exists());
    }

    #[test]
    fn a_swap_that_fails_goes_back_to_the_old_files() {
        let (_root, exe) = app();
        let dir = exe.parent().unwrap();
        let (_server, updater) = serve_release(None, new_zip());
        // The second file cannot be moved aside: a folder holds its place.
        fs::create_dir_all(dir.join("fgraph.exe.old").join("held")).unwrap();
        let err = updater.apply_to(&exe, || false).unwrap_err();
        assert_eq!(err.key, "err.updateRolledBack");
        assert!(err.message(Locale::En).contains("went back to the old version"));
        assert_eq!(
            (read(dir, "fstack.exe"), read(dir, "fgraph.exe")),
            ("old fstack.exe".into(), "old fgraph.exe".into())
        );
        assert!(!dir.join("fstack.exe.old").exists() && !dir.join(STAGE).exists());
        assert_eq!(updater.phase(), None);
    }

    #[test]
    fn a_restart_that_cannot_start_puts_the_old_files_back() {
        let (_root, exe) = app();
        let dir = exe.parent().unwrap();
        let (_server, updater) = serve_release(None, new_zip());
        let applied = updater.apply_to(&exe, || false).unwrap();
        assert_eq!(read(dir, "fstack.exe"), "new fstack.exe");
        // A file of text is no program: the new one does not start.
        let Err(err) = applied.relaunch(&dir.join("fstack.exe"), &[]);
        assert_eq!(err.key, "err.updateRolledBack");
        assert_eq!(
            (read(dir, "fstack.exe"), read(dir, "fgraph.exe")),
            ("old fstack.exe".into(), "old fgraph.exe".into())
        );
        assert_eq!(updater.phase(), None);
    }

    #[test]
    fn errors_translate_with_their_parameters() {
        let err = UpdateError::step("err.updateRolledBack", "swap", "Access is denied.");
        assert_eq!(
            err.message(Locale::En),
            "The update failed at swap, so fstack went back to the old version: Access is denied."
        );
        assert!(err.message(Locale::Th).contains("Access is denied."));
    }
}

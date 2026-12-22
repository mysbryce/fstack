//! The data folder: where each file lives, how it is read, and how it is saved. The formats are the Bun server's, so
//! either app can open what the other saved.

use crate::api_session::Message;
use crate::saved::{CliCommands, SavedProvider, SavedWorkspace};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

/// The data folder: `FSTACK_DATA` when set, else `fstack` in the OS data dir (`%APPDATA%` on Windows).
pub fn data_dir() -> PathBuf {
    resolve_data_dir(std::env::var_os("FSTACK_DATA"), dirs::data_dir())
}

/// `data_dir` with its two sources given: what `FSTACK_DATA` holds and the OS data dir.
fn resolve_data_dir(var: Option<std::ffi::OsString>, os_dir: Option<PathBuf>) -> PathBuf {
    var.map(PathBuf::from)
        .or_else(|| os_dir.map(|dir| dir.join("fstack")))
        .unwrap_or_else(|| PathBuf::from("data"))
}

pub fn workspaces_dir(data: &Path) -> PathBuf {
    data.join("workspaces")
}

pub fn workspace_file(data: &Path, id: &str) -> PathBuf {
    workspaces_dir(data).join(format!("{id}.json"))
}

pub fn providers_file(data: &Path) -> PathBuf {
    data.join("providers.json")
}

pub fn cli_commands_file(data: &Path) -> PathBuf {
    data.join("cli-commands.json")
}

/// The id keeps only letters, digits, `_` and `-`, so it cannot lead out of the folder.
pub fn api_session_file(data: &Path, id: &str) -> PathBuf {
    let safe: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .collect();
    data.join("api-sessions").join(format!("{safe}.json"))
}

fn invalid(path: &Path, err: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("{}: {err}", path.display()))
}

// shortcut: a string where shared/types.ts says number, or a lone surrogate escape, fails the whole file; relax if a real
// file has one.
fn read<T: DeserializeOwned>(path: &Path) -> io::Result<T> {
    let bytes = std::fs::read(path).map_err(|err| io::Error::new(err.kind(), format!("{}: {err}", path.display())))?;
    serde_json::from_slice(&bytes).map_err(|err| invalid(path, err))
}

/// A file that is not there yet is the empty value, as for a fresh install.
fn read_or_default<T: DeserializeOwned + Default>(path: &Path) -> io::Result<T> {
    match read(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(T::default()),
        found => found,
    }
}

/// Writes `<path>.tmp`, then renames it over `path`, so a crash leaves the old file or the new one, never half of one.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let mut file = std::fs::File::create(&tmp)?;
    file.write_all(bytes)?;
    // On the disk before the rename, or a power cut could leave the new name on an empty file.
    file.sync_all()?;
    drop(file);
    // A virus scanner or a backup may hold the old file for a moment: without another try the save would be lost.
    for _ in 0..10 {
        if std::fs::rename(&tmp, path).is_ok() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    std::fs::rename(&tmp, path)
}

fn compact(path: &Path, value: &impl Serialize) -> io::Result<()> {
    write_atomic(path, &serde_json::to_vec(value).map_err(|err| invalid(path, err))?)
}

pub fn load_workspace(path: &Path) -> io::Result<SavedWorkspace> {
    read(path)
}

/// Compact JSON, as `save` in state.ts writes it.
pub fn save_workspace(data: &Path, saved: &SavedWorkspace) -> io::Result<()> {
    compact(&workspace_file(data, &saved.workspace.id), saved)
}

pub fn load_providers(data: &Path) -> io::Result<Vec<SavedProvider>> {
    read_or_default(&providers_file(data))
}

/// Indented by two spaces, as providers.ts writes it.
pub fn save_providers(data: &Path, providers: &[SavedProvider]) -> io::Result<()> {
    let path = providers_file(data);
    // The efforts' request JSON is free-form: written in the order JavaScript gives its keys.
    let mut value = serde_json::to_value(providers).map_err(|err| invalid(&path, err))?;
    js_key_order(&mut value);
    write_atomic(
        &path,
        &serde_json::to_vec_pretty(&value).map_err(|err| invalid(&path, err))?,
    )
}

/// Orders every object's keys as `JSON.stringify` does: whole-number keys (`"0"`, `"7"`, `"50256"`) first, smallest
/// first, then the rest as they were added. A `logit_bias` map in an effort's JSON holds such keys.
fn js_key_order(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(js_key_order),
        Value::Object(map) => {
            let mut entries: Vec<(String, Value)> = std::mem::take(map).into_iter().collect();
            entries.iter_mut().for_each(|(_, v)| js_key_order(v));
            // Array indexes run up to 2^32 - 2, without a sign or a leading zero.
            let index = |k: &str| k.parse::<u32>().ok().filter(|n| *n != u32::MAX && n.to_string() == k);
            entries.sort_by_key(|(k, _)| index(k).map_or((1, 0), |n| (0, n)));
            map.extend(entries);
        }
        _ => {}
    }
}

pub fn load_cli_commands(data: &Path) -> io::Result<CliCommands> {
    read_or_default(&cli_commands_file(data))
}

pub fn save_cli_commands(data: &Path, reported: &CliCommands) -> io::Result<()> {
    compact(&cli_commands_file(data), reported)
}

pub fn load_api_session(data: &Path, id: &str) -> io::Result<Vec<Message>> {
    read(&api_session_file(data, id))
}

pub fn save_api_session(data: &Path, id: &str, messages: &[Message]) -> io::Result<()> {
    compact(&api_session_file(data, id), &messages)
}

/// A workspace as far as a list needs it. Serde skips the rest of the file.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSummary {
    pub id: String,
    pub name: String,
    pub created_at: u64,
}

/// The saved file around the workspace.
#[derive(Deserialize)]
struct SavedSummary {
    workspace: WorkspaceSummary,
}

/// The workspaces saved in `<data>/workspaces/*.json`, newest first, as the Bun app lists them.
/// A missing folder is a fresh install; a file that does not parse is skipped.
pub fn list_workspaces(data: &Path) -> Vec<WorkspaceSummary> {
    let Ok(entries) = std::fs::read_dir(workspaces_dir(data)) else {
        return Vec::new();
    };
    let mut found: Vec<WorkspaceSummary> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .filter_map(|path| match read::<SavedSummary>(&path) {
            Ok(saved) => Some(saved.workspace),
            Err(err) => {
                eprintln!("skipping {err}");
                None
            }
        })
        .collect();
    found.sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| a.id.cmp(&b.id)));
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{first_difference, fixtures};
    use serde_json::Value;

    #[test]
    fn fstack_data_names_the_data_folder_else_it_is_fstack_in_the_os_data_dir() {
        let os = Some(PathBuf::from("C:/Users/me/AppData/Roaming"));
        assert_eq!(
            resolve_data_dir(Some("D:/clone/data".into()), os.clone()),
            PathBuf::from("D:/clone/data")
        );
        assert_eq!(
            resolve_data_dir(None, os),
            PathBuf::from("C:/Users/me/AppData/Roaming").join("fstack")
        );
        assert_eq!(resolve_data_dir(None, None), PathBuf::from("data"));
    }

    fn json_files(dir: &Path) -> Vec<PathBuf> {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut files: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|ext| ext == "json"))
            .collect();
        files.sort();
        files
    }

    /// Loads every file of a data folder and saves it to a new one. Returns each file's kind and whether the saved
    /// bytes equal the original; the JSON value is always checked to be unchanged.
    fn round_trip(data: &Path) -> Vec<(&'static str, bool)> {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path();
        let mut found = Vec::new();
        let mut check = |kind, from: &Path, to: &Path| {
            let (before, after) = (std::fs::read(from).unwrap(), std::fs::read(to).unwrap());
            let value = |bytes: &[u8]| serde_json::from_slice::<Value>(bytes).unwrap();
            assert_eq!(
                first_difference(&value(&before), &value(&after), ""),
                None,
                "{}",
                from.display()
            );
            found.push((kind, before == after));
        };
        for path in json_files(&workspaces_dir(data)) {
            let saved = load_workspace(&path).unwrap();
            save_workspace(out, &saved).unwrap();
            check("workspace", &path, &workspace_file(out, &saved.workspace.id));
        }
        for path in json_files(&data.join("api-sessions")) {
            let id = path.file_stem().unwrap().to_str().unwrap();
            save_api_session(out, id, &load_api_session(data, id).unwrap()).unwrap();
            check("api-session", &path, &api_session_file(out, id));
        }
        if providers_file(data).exists() {
            save_providers(out, &load_providers(data).unwrap()).unwrap();
            check("providers", &providers_file(data), &providers_file(out));
        }
        if cli_commands_file(data).exists() {
            save_cli_commands(out, &load_cli_commands(data).unwrap()).unwrap();
            check("cli-commands", &cli_commands_file(data), &cli_commands_file(out));
        }
        found
    }

    #[test]
    fn every_file_of_the_fixture_data_folder_round_trips_byte_for_byte() {
        let found = round_trip(&fixtures().join("data"));
        // Five workspaces, two conversations, the providers and the command names.
        assert_eq!(found.len(), 9, "{found:?}");
        assert!(found.iter().all(|(_, same)| *same), "{found:?}");
    }

    #[test]
    fn a_providers_file_gets_its_keys_in_the_order_javascript_writes_them() {
        let fixture = std::fs::read_to_string(fixtures().join("data/providers.json")).unwrap();
        // The fixture is what JSON.stringify wrote: the whole-number keys of the bias map first, smallest first.
        let (sorted, added) = (
            "\"7\": 1,\n                \"50256\": -100",
            "\"50256\": -100,\n                \"7\": 1",
        );
        assert!(fixture.contains(sorted));
        // Typed in another order, they come out the same.
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(providers_file(dir.path()), fixture.replace(sorted, added)).unwrap();
        save_providers(dir.path(), &load_providers(dir.path()).unwrap()).unwrap();
        assert_eq!(std::fs::read_to_string(providers_file(dir.path())).unwrap(), fixture);
    }

    #[test]
    fn keys_that_are_not_whole_numbers_keep_the_order_they_were_added_in() {
        let mut value = serde_json::json!({ "b": 1, "10": 2, "a": { "z": 1, "2": 2, "1": 3 }, "9": 4, "01": 5, "-1": 6, "4294967295": 7 });
        js_key_order(&mut value);
        fn keys(v: &Value) -> Vec<&str> {
            v.as_object().unwrap().keys().map(String::as_str).collect()
        }
        // 4294967295 is past the last array index (2^32 - 2), and a leading zero or a sign makes a name of it.
        assert_eq!(keys(&value), ["9", "10", "b", "a", "01", "-1", "4294967295"]);
        assert_eq!(keys(&value["a"]), ["1", "2", "z"]);
    }

    // A file from before backfilled fields existed gains them on load, as `hydrate` in state.ts adds them. The bytes
    // differ from the TypeScript's: it appends the new keys to each object in the order it adds them, serde writes
    // the keys in field order.
    #[test]
    fn a_legacy_workspace_gains_what_the_typescript_gives_it() {
        let dir = tempfile::tempdir().unwrap();
        let saved = load_workspace(&fixtures().join("legacy/workspace.json")).unwrap();
        save_workspace(dir.path(), &saved).unwrap();
        let read = |path: &Path| serde_json::from_slice::<Value>(&std::fs::read(path).unwrap()).unwrap();
        let (ours, golden) = (
            read(&workspace_file(dir.path(), &saved.workspace.id)),
            read(&fixtures().join("golden/legacy-workspace.json")),
        );
        assert_eq!(first_difference(&ours, &golden, ""), None);
    }

    // Run by hand against a copy of a real data folder, never the folder itself:
    // `FSTACK_DATA=<copy> cargo test -p fstack-core real_data -- --ignored --nocapture`.
    #[test]
    #[ignore = "reads the folder FSTACK_DATA points at"]
    fn real_data_round_trips() {
        let found = round_trip(&data_dir());
        let same = found.iter().filter(|(_, same)| *same).count();
        println!(
            "{} files round-trip with the same JSON; {same} with the same bytes",
            found.len()
        );
        for (kind, _) in found.iter().filter(|(_, same)| !*same) {
            println!("bytes differ: a {kind} file");
        }
    }

    #[test]
    fn saving_replaces_the_file_and_leaves_no_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("nested/file.json");
        write_atomic(&file, b"first").unwrap();
        write_atomic(&file, b"second").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"second");
        let names: Vec<_> = std::fs::read_dir(file.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["file.json"]);
    }

    #[test]
    fn a_missing_providers_file_is_an_empty_list_and_a_broken_one_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load_providers(dir.path()).unwrap().is_empty());
        assert!(load_cli_commands(dir.path()).unwrap().is_empty());
        std::fs::write(providers_file(dir.path()), "{").unwrap();
        assert_eq!(
            load_providers(dir.path()).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn a_conversation_id_cannot_lead_out_of_its_folder() {
        let file = api_session_file(Path::new("data"), "../../x/y-1_z");
        assert_eq!(file, Path::new("data").join("api-sessions").join("xy-1_z.json"));
    }

    #[test]
    fn lists_workspaces_newest_first_and_ignores_other_files_and_fields() {
        let names: Vec<String> = list_workspaces(&fixtures().join("data"))
            .into_iter()
            .map(|w| w.name)
            .collect();
        assert_eq!(
            names,
            [
                "Sample docs site (ภาษาไทย)",
                "Sample storefront",
                "Sample feed",
                "Sample review",
                "Sample rail"
            ]
        );
    }

    #[test]
    fn a_missing_folder_lists_nothing() {
        assert!(list_workspaces(&fixtures().join("nowhere")).is_empty());
    }

    /// A virus scanner or a backup opens a file for a moment without letting it be replaced.
    #[cfg(windows)]
    #[test]
    fn a_save_waits_out_a_program_that_holds_the_file_for_a_moment() {
        use std::os::windows::fs::OpenOptionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("ws.json");
        std::fs::write(&path, "old").unwrap();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&path)
            .unwrap();
        let reader = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(200));
            drop(held);
        });
        write_atomic(&path, b"new").unwrap();
        reader.join().unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
    }
}

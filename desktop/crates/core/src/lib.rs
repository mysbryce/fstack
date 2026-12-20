//! What fstack keeps on disk: the data folder and the files in it (types and saving come in Phase 1).

use serde::Deserialize;
use std::path::{Path, PathBuf};

/// The data folder: `FSTACK_DATA` when set, else `fstack` in the OS data dir (`%APPDATA%` on Windows).
pub fn data_dir() -> PathBuf {
    std::env::var_os("FSTACK_DATA")
        .map(PathBuf::from)
        .or_else(|| dirs::data_dir().map(|dir| dir.join("fstack")))
        .unwrap_or_else(|| PathBuf::from("data"))
}

/// A workspace as far as a list needs it. Serde skips the rest of the file until its full types exist.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSummary {
    pub id: String,
    pub name: String,
    pub created_at: u64,
}

/// The saved file around the workspace.
#[derive(Deserialize)]
struct SavedWorkspace {
    workspace: WorkspaceSummary,
}

/// The workspaces saved in `<data>/workspaces/*.json`, newest first, as the Bun app lists them.
/// A missing folder is a fresh install; a file that does not parse is skipped.
pub fn list_workspaces(data: &Path) -> Vec<WorkspaceSummary> {
    let Ok(entries) = std::fs::read_dir(data.join("workspaces")) else {
        return Vec::new();
    };
    let mut found: Vec<WorkspaceSummary> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .filter_map(|path| {
            let saved = std::fs::read_to_string(&path)
                .map_err(|err| err.to_string())
                .and_then(|text| serde_json::from_str::<SavedWorkspace>(&text).map_err(|err| err.to_string()));
            match saved {
                Ok(saved) => Some(saved.workspace),
                Err(err) => {
                    eprintln!("skipping {}: {err}", path.display());
                    None
                }
            }
        })
        .collect();
    found.sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| a.id.cmp(&b.id)));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/data")
    }

    #[test]
    fn lists_workspaces_newest_first_and_ignores_other_files_and_fields() {
        let names: Vec<String> = list_workspaces(&fixtures()).into_iter().map(|w| w.name).collect();
        assert_eq!(names, ["Sample docs site (ภาษาไทย)", "Sample storefront"]);
    }

    #[test]
    fn a_missing_folder_lists_nothing() {
        assert!(list_workspaces(&fixtures().join("nowhere")).is_empty());
    }
}

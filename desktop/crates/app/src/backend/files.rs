//! The workspace folder's files and code graph: what the file and graph tabs ask for (`api.file`, `saveFile`, `complete`,
//! `graph` and `rawUrl` of the page).

use super::{Env, Failure};
use fstack_core::{FileView, GraphNode, Suggestions};
use fstack_folder::files::Image;
use fstack_folder::symbols::CodeMap;

/// The refusal `saveFile` answers when the file changed since the edits began.
pub const FILE_CHANGED: &str = "err.fileChanged";
/// And when it was deleted since.
pub const FILE_GONE: &str = "err.fileGone";

pub fn file(env: &Env, id: &str, path: &str) -> Result<FileView, Failure> {
    Ok(env.runtime.file(id, path)?)
}

/// Saves `text`. `mtime`: the file's time when the edits began, so a file an agent changed since stays as it is (a
/// `FILE_CHANGED` or `FILE_GONE` failure); none writes over it, or makes it again.
pub fn save_file(env: &Env, id: &str, path: &str, text: &str, mtime: Option<f64>) -> Result<FileView, Failure> {
    Ok(env.runtime.save_file(id, path, text, mtime)?)
}

/// What the file's language server offers at a line and column (UTF-16 units, both from 0); none when no server answers
/// for this kind of file.
pub async fn complete(
    env: &Env,
    id: &str,
    path: &str,
    text: &str,
    line: usize,
    character: usize,
) -> Result<Option<Suggestions>, Failure> {
    Ok(env.runtime.complete(id, path, text, line, character).await?)
}

/// The nodes sessions keep, and the symbols of the code itself.
pub async fn graph(env: &Env, id: &str) -> Result<(Vec<GraphNode>, CodeMap), Failure> {
    Ok((env.runtime.graph(id).await?, env.runtime.symbols(id).await?))
}

/// An image of the folder, for the preview.
pub fn raw(env: &Env, id: &str, path: &str) -> Result<Image, Failure> {
    Ok(env.runtime.raw(id, path)?)
}

#[cfg(test)]
mod tests {
    use super::{FILE_CHANGED, complete, file, save_file};
    use crate::backend::{Env, create};
    use crate::testing::SERVERS;
    use fstack_core::{AgentConfig, AgentKind, Permission, WorkspaceConfig};
    use std::path::Path;
    use std::time::Duration;

    fn copy_dir(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_dir(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), target).unwrap();
            }
        }
    }

    /// The code project of `fixtures/code` as a workspace of its own copy, so a save changes nothing under the repository.
    fn shop(scratch: &tempfile::TempDir) -> (Env, String) {
        let cwd = scratch.path().join("shop");
        copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/code"), &cwd);
        let env = Env::offline(scratch.path().join("data"), scratch.path().join("home")).unwrap();
        let config = WorkspaceConfig {
            name: "shop".into(),
            cwd: cwd.to_string_lossy().into_owned(),
            permission: Permission::Edit,
            allow: Vec::new(),
            instructions: String::new(),
            orchestrator: AgentConfig {
                agent: AgentKind::Claude,
                model: String::new(),
                effort: String::new(),
            },
            fallbacks: Vec::new(),
            roster: Vec::new(),
            agents: vec![AgentKind::Claude],
            budget: 0,
            max_workers: 6,
            review: false,
        };
        let id = create(&env, &config).unwrap().id;
        (env, id)
    }

    #[test]
    fn a_save_is_refused_when_the_file_changed_since_it_was_read_and_goes_through_when_forced() {
        let scratch = tempfile::tempdir().unwrap();
        let (env, id) = shop(&scratch);
        let opened = file(&env, &id, "web/cart.ts").unwrap();
        assert!(
            opened
                .text
                .as_deref()
                .is_some_and(|t| t.starts_with("// A shopping cart"))
        );

        // The editor's first save, from the time it read the file.
        let saved = save_file(&env, &id, "web/cart.ts", "// mine\n", Some(opened.mtime)).unwrap();
        assert_eq!(
            file(&env, &id, "web/cart.ts").unwrap().text.as_deref(),
            Some("// mine\n")
        );

        // An agent writes the file; the editor still holds the time of its own save.
        std::thread::sleep(Duration::from_millis(30));
        std::fs::write(Path::new(&scratch.path().join("shop/web/cart.ts")), "// agent\n").unwrap();
        let refused = save_file(&env, &id, "web/cart.ts", "// mine, again\n", Some(saved.mtime)).unwrap_err();
        assert_eq!(refused.key, FILE_CHANGED);
        assert_eq!(
            file(&env, &id, "web/cart.ts").unwrap().text.as_deref(),
            Some("// agent\n")
        );

        // "Save over it": no time to compare.
        save_file(&env, &id, "web/cart.ts", "// mine, again\n", None).unwrap();
        assert_eq!(
            file(&env, &id, "web/cart.ts").unwrap().text.as_deref(),
            Some("// mine, again\n")
        );
        // Only a whole text file of the folder can be saved.
        assert!(save_file(&env, &id, "../outside.ts", "x", None).is_err());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn typescripts_server_completes_the_text_being_edited_in_the_project() {
        let installed = fstack_folder::lsp::SERVERS[0]
            .command()
            .and_then(|c| std::process::Command::new(&c[0]).arg("--version").output().ok())
            .is_some_and(|o| o.stdout.starts_with(b"Version 7"));
        if !installed {
            eprintln!("skipped: no TypeScript 7 on the PATH (npm install -g typescript)");
            return;
        }
        let _running = SERVERS.read().await;
        let scratch = tempfile::tempdir().unwrap();
        let (env, id) = shop(&scratch);
        let opened = file(&env, &id, "web/cart.ts").unwrap();
        // The page's own scenario: a new last line, `cart.`, unsaved.
        let text = format!("{}\ncart.", opened.text.unwrap());
        let line = text.matches('\n').count();
        let mut labels = Vec::new();
        // The server reads the project first, and answers with an empty list until it has.
        for _ in 0..20 {
            let answer = complete(&env, &id, "web/cart.ts", &text, line, 5)
                .await
                .unwrap()
                .unwrap();
            labels = answer.items.iter().map(|s| s.label.clone()).collect();
            if !labels.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        assert!(
            labels.contains(&"add".to_owned()) && labels.contains(&"total".to_owned()),
            "{labels:?}"
        );
        // After the save the same text completes the same way, from the file on disk.
        let saved = save_file(&env, &id, "web/cart.ts", &text, Some(opened.mtime)).unwrap();
        assert_eq!(saved.size as usize, text.len());
        let again = complete(&env, &id, "web/cart.ts", &text, line, 5)
            .await
            .unwrap()
            .unwrap();
        assert!(again.items.iter().any(|s| s.label == "add"));
        // A file of no language server's kind has no completion to ask for.
        assert_eq!(complete(&env, &id, "package.json", "{", 0, 1).await.unwrap(), None);
        // Only this test's folder: the other test's server may be starting, and the registry is the whole process's.
        fstack_folder::lsp::stop_servers_in(&scratch.path().join("shop")).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn rust_analyzer_completes_the_rust_file_when_it_is_installed() {
        // `where rust-analyzer` finds rustup's shim even when the component is not installed, so it is run to find out.
        let runs = std::process::Command::new("rust-analyzer")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success());
        if !runs {
            eprintln!("skipped: rust-analyzer is not installed (rustup's shim answers, the component is missing)");
            return;
        }
        let _running = SERVERS.read().await;
        let scratch = tempfile::tempdir().unwrap();
        let (env, id) = shop(&scratch);
        let opened = file(&env, &id, "src/lib.rs").unwrap();
        // Inside `Cart::add`, after `self.`.
        let text = opened
            .text
            .unwrap()
            .replace("self.lines.push(line);", "self.lines.push(line);\n        self.");
        let line = text.lines().position(|l| l.trim() == "self.").unwrap();
        let mut labels = Vec::new();
        // rust-analyzer loads the crate before it answers; a cold start takes a while.
        for _ in 0..120 {
            let answer = complete(&env, &id, "src/lib.rs", &text, line, 13)
                .await
                .unwrap()
                .unwrap();
            labels = answer.items.iter().map(|s| s.label.clone()).collect();
            if labels.iter().any(|l| l == "lines") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        assert!(
            labels.iter().any(|l| l == "lines") && labels.iter().any(|l| l == "discounts"),
            "{labels:?}"
        );
        fstack_folder::lsp::stop_servers_in(&scratch.path().join("shop")).await;
    }
}

//! Embeds the skills fstack ships (`skills/` at the top of the repository) in the library, as a table of path and bytes.

use std::fmt::Write;
use std::path::Path;
use std::{env, fs};

/// What a copy of a skill leaves out: git metadata, and a project bundled under vendor/'s tests, benchmarks, docker
/// files and builds. The same rule as `skipped` in src/skills.rs, which a test there keeps in step.
fn skipped(rel: &str) -> bool {
    let parts: Vec<&str> = rel.split('/').collect();
    let n = parts.len();
    parts[n - 1] == ".git"
        || (n >= 3
            && parts[n - 3] == "vendor"
            && (["tests", "benchmark", "docker", "build"].contains(&parts[n - 1])
                || (parts[n - 1].len() > ".egg-info".len() && parts[n - 1].ends_with(".egg-info"))))
}

/// Real files and folders only, so a link cannot pull files from elsewhere into the binary.
fn collect(root: &Path, rel: &str, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(root.join(rel)) else {
        return;
    };
    for e in entries.flatten() {
        let (Ok(kind), Some(name)) = (e.file_type(), e.file_name().to_str().map(String::from)) else {
            continue;
        };
        let rel = if rel.is_empty() { name } else { format!("{rel}/{name}") };
        if skipped(&rel) {
            continue;
        }
        if kind.is_dir() {
            collect(root, &rel, out);
        } else if kind.is_file() {
            out.push(rel);
        }
    }
}

fn main() {
    let root = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../../skills");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut files = vec![];
    collect(&root, "", &mut files);
    files.sort();
    let mut table = String::from("pub static FILES: &[(&str, &[u8])] = &[\n");
    for rel in &files {
        writeln!(table, "    ({rel:?}, include_bytes!({:?})),", root.join(rel)).unwrap();
    }
    table.push_str("];\n");
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join("skills.rs"), table).unwrap();
}

//! Installs the skills fstack ships, and the ones /learn-my-flow drafted, into a workspace or the user's home
//! (server/agents/skills.ts).
//!
//! fstack's skills are embedded in the library when it is built, from `skills/` at the top of the repository (see
//! build.rs), so the app is one file that an update replaces whole, and a skill is the one the build was tested with. The
//! git submodules a skill bundles (`skills/*/vendor/`) are in the binary only if they were checked out when it was built.

use crate::commands::frontmatter;
use crate::learn::LEARNED_DIR;
use fstack_core::{AgentKind, SkillInfo};
use fstack_folder::files::within;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/skills.rs"));
}

/// Where each CLI looks for project skills, relative to the workspace folder.
pub fn skill_path(agent: AgentKind) -> &'static str {
    match agent {
        AgentKind::Claude => ".claude/skills",
        AgentKind::Codex | AgentKind::Agy | AgentKind::Api => ".agents/skills",
    }
}

/// Where each CLI looks for the user's own skills, relative to the home folder, so they apply in every project.
// shortcut: the api agent reads only the workspace's .agents/skills, so one installed for every project misses it; read ~/.agents/skills there once someone needs it.
const USER_SKILL_PATHS: [&str; 3] = [".claude/skills", ".agents/skills", ".gemini/config/skills"];

/// What a copy leaves out: git metadata, and a project bundled under vendor/'s tests, benchmarks, docker files and builds.
fn skipped(path: &str) -> bool {
    let parts: Vec<&str> = path.split(['/', '\\']).collect();
    let n = parts.len();
    parts[n - 1] == ".git"
        || (n >= 3
            && parts[n - 3] == "vendor"
            && (["tests", "benchmark", "docker", "build"].contains(&parts[n - 1])
                || (parts[n - 1].len() > ".egg-info".len() && parts[n - 1].ends_with(".egg-info"))))
}

enum Source {
    /// A folder of the embedded table, by the skill's name.
    Shipped,
    Learned(PathBuf),
}

struct Found {
    name: String,
    description: String,
    source: Source,
}

impl Found {
    fn learned(&self) -> bool {
        matches!(self.source, Source::Learned(_))
    }
}

fn describe(skill_md: &[u8]) -> String {
    frontmatter(&String::from_utf8_lossy(skill_md))
        .remove("description")
        .unwrap_or_default()
}

/// The skills that ship with fstack: one folder each with a SKILL.md.
fn shipped() -> Vec<Found> {
    embedded::FILES
        .iter()
        .filter_map(|(path, bytes)| {
            let name = path.strip_suffix("/SKILL.md").filter(|n| !n.contains('/'))?;
            Some(Found {
                name: name.into(),
                description: describe(bytes),
                source: Source::Shipped,
            })
        })
        .collect()
}

/// Skill folders in `root`: real folders only, so a link cannot pull files from elsewhere into a copy.
fn learned_in(root: Option<PathBuf>) -> Vec<Found> {
    let mut dirs: Vec<(String, PathBuf)> = root
        .and_then(|r| fs::read_dir(r).ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && e.path().join("SKILL.md").exists())
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .collect();
    // The order a Windows file system lists them.
    dirs.sort_by_key(|(name, _)| (name.to_uppercase(), name.clone()));
    dirs.into_iter()
        .map(|(name, dir)| {
            let description = fs::read(dir.join("SKILL.md")).map(|b| describe(&b)).unwrap_or_default();
            Found {
                name,
                description,
                source: Source::Learned(dir),
            }
        })
        .collect()
}

/// fstack's own skills, then the ones /learn-my-flow drafted in this folder; the first of a name wins.
fn found(cwd: &Path) -> Vec<Found> {
    let mut all = shipped();
    all.extend(learned_in(within(cwd, LEARNED_DIR)));
    let mut names = std::collections::HashSet::new();
    all.retain(|s| names.insert(s.name.clone()));
    all
}

fn info(cwd: &Path, home: &Path, skill: &Found) -> SkillInfo {
    let has = |base: &Path, dir: &str| base.join(dir).join(&skill.name).join("SKILL.md").exists();
    SkillInfo {
        name: skill.name.clone(),
        description: skill.description.clone(),
        installed: AgentKind::ALL
            .into_iter()
            .filter(|a| has(cwd, skill_path(*a)))
            .collect(),
        learned: skill.learned().then_some(true),
        everywhere: USER_SKILL_PATHS.iter().all(|dir| has(home, dir)),
    }
}

pub fn list_skills(cwd: &Path, home: &Path) -> Vec<SkillInfo> {
    found(cwd).iter().map(|s| info(cwd, home, s)).collect()
}

/// A folder written as a relative path or under a base: with the separators of the system, as Node's `path.join` has them.
fn native(dir: &str) -> PathBuf {
    dir.split('/').collect()
}

fn copy_dir(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)? {
        let e = e?;
        let (path, kind) = (e.path(), e.file_type()?);
        // A link is left out, whatever it leads to.
        if kind.is_symlink() || skipped(&path.to_string_lossy()) {
            continue;
        }
        if kind.is_dir() {
            copy_dir(&path, &to.join(e.file_name()))?;
        } else {
            fs::copy(&path, to.join(e.file_name()))?;
        }
    }
    Ok(())
}

fn copy_skill(skill: &Found, to: &Path) -> io::Result<()> {
    match &skill.source {
        Source::Learned(dir) => copy_dir(dir, to),
        Source::Shipped => {
            let prefix = format!("{}/", skill.name);
            for (path, bytes) in embedded::FILES.iter().filter(|(p, _)| p.starts_with(&prefix)) {
                let file = to.join(native(&path[prefix.len()..]));
                fs::create_dir_all(file.parent().unwrap_or(to))?;
                fs::write(file, bytes)?;
            }
            Ok(())
        }
    }
}

pub struct Installed {
    pub skill: SkillInfo,
    /// Where the copies are: relative to the workspace folder, or with `everywhere` whole.
    pub paths: Vec<String>,
}

/// Copies a skill into every CLI's skill folder: the workspace's, or with `everywhere` the user's own, which every
/// project reads. Returns None for an unknown skill.
pub fn install_skill(cwd: &Path, home: &Path, name: &str, everywhere: bool) -> io::Result<Option<Installed>> {
    // Only names from the listing reach the file system, so `name` cannot point outside the skill folders.
    let Some(skill) = found(cwd).into_iter().find(|s| s.name == name) else {
        return Ok(None);
    };
    let (base, dirs): (&Path, &[&str]) = if everywhere {
        (home, &USER_SKILL_PATHS)
    } else {
        (cwd, &[".claude/skills", ".agents/skills"])
    };
    let mut paths = vec![];
    for dir in dirs {
        let to = base.join(native(dir)).join(&skill.name);
        copy_skill(&skill, &to)?;
        let shown = if everywhere { to } else { native(dir).join(&skill.name) };
        paths.push(shown.to_string_lossy().into_owned());
    }
    Ok(Some(Installed {
        skill: info(cwd, home, &skill),
        paths,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::fixture;
    use serde_json::{Value, json};

    fn golden(path: &str) -> Value {
        serde_json::from_slice(&fs::read(fixture(path)).unwrap()).unwrap()
    }

    fn write_learned(cwd: &Path) {
        for (file, text) in golden("learned.json").as_object().unwrap() {
            let to = cwd.join(file);
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::write(to, text.as_str().unwrap()).unwrap();
        }
    }

    const BUNDLED: &str = "audier/vendor/faster-whisper/faster_whisper/transcribe.py";

    #[test]
    fn installing_a_skill_copies_its_bundled_project_without_git_metadata_or_tests() {
        // Only when the submodule was checked out where this was built.
        if !embedded::FILES.iter().any(|(p, _)| *p == BUNDLED) {
            eprintln!("skipped: skills/audier/vendor/faster-whisper is not checked out");
            return;
        }
        let (cwd, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        assert!(
            install_skill(cwd.path(), home.path(), "audier", false)
                .unwrap()
                .is_some()
        );
        let at = |p: &str| cwd.path().join(".agents/skills/audier").join(p).exists();
        assert!(at("SKILL.md") && at("scripts/audier.py"));
        assert!(at("vendor/faster-whisper/faster_whisper/transcribe.py") && at("vendor/faster-whisper/setup.py"));
        assert!(!at("vendor/faster-whisper/.git"));
        assert!(!at("vendor/faster-whisper/tests"));
        assert!(!at("vendor/faster-whisper/benchmark"));
        assert!(cwd.path().join(".claude/skills/audier/SKILL.md").exists());
    }

    #[test]
    fn nothing_that_is_skipped_is_embedded() {
        // build.rs has its own copy of the rule; every folder on the way to a file must pass this one too.
        assert!(!embedded::FILES.is_empty());
        for (path, _) in embedded::FILES {
            let ends: Vec<usize> = path.match_indices('/').map(|(i, _)| i).chain([path.len()]).collect();
            assert!(ends.iter().all(|&end| !skipped(&path[..end])), "{path}");
        }
    }

    #[test]
    fn the_rule_for_what_a_copy_leaves_out() {
        for left_out in [
            "a/.git",
            "v/vendor/p/tests",
            "vendor/p/benchmark",
            "vendor/p/docker",
            "x\\vendor\\p\\build",
            "vendor/p/p.egg-info",
        ] {
            assert!(skipped(left_out), "{left_out}");
        }
        for kept in [
            "a/.github",
            "vendor/tests",
            "vendor/p/src",
            "tests/kept.md",
            "vendor/p/.egg-info",
            "vendor/p/a/tests",
        ] {
            assert!(!skipped(kept), "{kept}");
        }
    }

    /// Every file under `dir` but the learned folder, as `{ path, size }`, sorted.
    fn files(dir: &Path, base: &Path, out: &mut Vec<Value>) {
        for e in fs::read_dir(dir).unwrap().flatten() {
            let rel = e
                .path()
                .strip_prefix(base)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if e.file_type().unwrap().is_dir() {
                files(&e.path(), base, out);
            } else if !rel.starts_with(".fstack/") && !rel.contains("/vendor/") {
                out.push(json!({ "path": rel, "size": e.metadata().unwrap().len() }));
            }
        }
    }

    fn without_home(skills: Vec<SkillInfo>) -> Value {
        let mut list = serde_json::to_value(skills).unwrap();
        for s in list.as_array_mut().unwrap() {
            s.as_object_mut().unwrap().remove("everywhere");
        }
        list
    }

    #[test]
    fn listing_and_installing_match_the_typescript() {
        let g = golden("skills.json");
        let (cwd, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (cwd, home) = (cwd.path(), home.path());
        write_learned(cwd);
        let before = list_skills(cwd, home);
        assert_eq!(without_home(before.clone()), g["before"]);
        assert!(before.iter().all(|s| !s.everywhere));
        for skill in before {
            let done = install_skill(cwd, home, &skill.name, false).unwrap().unwrap();
            let paths: Vec<String> = done.paths.iter().map(|p| p.replace('\\', "/")).collect();
            let expected = &g["installs"][&skill.name];
            assert_eq!(
                without_home(vec![done.skill]),
                json!([expected["skill"]]),
                "{}",
                skill.name
            );
            assert_eq!(json!(paths), expected["paths"], "{}", skill.name);
        }
        assert_eq!(without_home(list_skills(cwd, home)), g["after"]);
        let mut installed = vec![];
        files(cwd, cwd, &mut installed);
        installed.sort_by_key(|f| f["path"].as_str().unwrap().to_string());
        assert_eq!(Value::Array(installed), g["installed"]);
        assert!(install_skill(cwd, home, "nope", false).unwrap().is_none());
        // A name that is a path is not a skill.
        assert!(install_skill(cwd, home, "../fx-learned", false).unwrap().is_none());
    }

    #[test]
    fn a_skill_for_every_project_goes_to_the_users_home() {
        let (cwd, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (cwd, home) = (cwd.path(), home.path());
        let done = install_skill(cwd, home, "cost-saver", true).unwrap().unwrap();
        assert!(done.skill.everywhere && done.skill.installed.is_empty());
        for dir in USER_SKILL_PATHS {
            assert!(home.join(dir).join("cost-saver/SKILL.md").exists(), "{dir}");
        }
        assert_eq!(done.paths.len(), 3);
        assert!(Path::new(&done.paths[0]).starts_with(home));
        assert!(!cwd.join(".claude").exists());
    }

    #[test]
    fn a_learned_skill_named_like_a_shipped_one_does_not_replace_it() {
        let (cwd, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        write_learned(cwd.path());
        let list = list_skills(cwd.path(), home.path());
        let saver: Vec<_> = list.iter().filter(|s| s.name == "cost-saver").collect();
        assert_eq!((saver.len(), saver[0].learned), (1, None));
        assert!(list.iter().any(|s| s.name == "fx-learned" && s.learned == Some(true)));
    }
}

//! The / commands, skills and plugins each CLI can use in a folder (server/agents/commands.ts).

use crate::node::resolve;
use crate::protocol::agent_name;
use crate::protocol::js::{head, is_space, len16, trim};
use fstack_core::{AgentKind, CliCommand, CliCommands, CommandKind, CommandSource};
use regex::Regex;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

const MAX_DESC: usize = 240;

/// Reads `key: value` frontmatter, folded and literal block values (`>-`, `|`) included.
pub fn frontmatter(text: &str) -> HashMap<String, String> {
    static HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^---\r?\n(?s:(.*?))\r?\n---").unwrap());
    let mut out = HashMap::new();
    let Some(head) = HEAD.captures(text).map(|c| c.get(1).map_or("", |m| m.as_str())) else {
        return out;
    };
    let lines: Vec<&str> = head.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
    let mut i = 0;
    while i < lines.len() {
        if let Some((key, value)) = key_line(lines[i]) {
            let mut value = value.to_string();
            if is_block_marker(&value) {
                // The indented (or empty) lines after the marker, joined by a space.
                let mut block = vec![];
                while i + 1 < lines.len() && lines[i + 1].chars().next().is_none_or(is_space) {
                    i += 1;
                    block.push(trim(lines[i]));
                }
                value = block
                    .into_iter()
                    .filter(|l| !l.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
            }
            let value = value.strip_prefix(['"', '\'']).unwrap_or(&value);
            out.insert(
                key.to_string(),
                value.strip_suffix(['"', '\'']).unwrap_or(value).to_string(),
            );
        }
        i += 1;
    }
    out
}

/// `/^(\w[\w-]*):\s*(.*)$/`, where `.` does not match a line break (and `\w` is ASCII).
fn key_line(line: &str) -> Option<(&str, &str)> {
    let (key, rest) = line.split_once(':')?;
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut chars = key.chars();
    if !chars.next().is_some_and(word) || !chars.all(|c| word(c) || c == '-') {
        return None;
    }
    let value = rest.trim_start_matches(is_space);
    (!value.contains(['\n', '\r', '\u{2028}', '\u{2029}'])).then_some((key, value))
}

fn is_block_marker(value: &str) -> bool {
    let mut chars = value.chars();
    matches!(chars.next(), Some('>' | '|')) && matches!(chars.as_str(), "" | "-" | "+")
}

fn read_meta(file: &Path) -> HashMap<String, String> {
    fs::read(file)
        .map(|b| frontmatter(&String::from_utf8_lossy(&b)))
        .unwrap_or_default()
}

/// The folders inside `dir`, in the order a Windows file system lists them. Links are not folders here.
// shortcut: that order is NTFS's (names upper-cased); other systems list them differently, so sort by it where they run.
fn dirs(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort_by_key(|n| (n.to_uppercase(), n.clone()));
    names
}

fn clip(s: &str) -> String {
    if len16(s) > MAX_DESC {
        format!("{}…", head(s, MAX_DESC - 1))
    } else {
        s.to_string()
    }
}

fn skill(name: String, description: &str, source: CommandSource) -> CliCommand {
    CliCommand {
        name,
        description: clip(description),
        kind: CommandKind::Skill,
        source,
        hint: None,
        id: None,
    }
}

/// Every `<dir>/<name>/SKILL.md`.
fn skills_in(dir: &Path, source: CommandSource, prefix: &str) -> Vec<CliCommand> {
    dirs(dir)
        .into_iter()
        .filter(|n| !n.starts_with('.') && dir.join(n).join("SKILL.md").exists())
        .map(|n| {
            let meta = read_meta(&dir.join(&n).join("SKILL.md"));
            let name = meta.get("name").filter(|s| !s.is_empty()).unwrap_or(&n);
            skill(
                format!("{prefix}{name}"),
                meta.get("description").map_or("", String::as_str),
                source,
            )
        })
        .collect()
}

/// claude's `commands/*.md`; a subfolder becomes a `folder:name` namespace.
fn commands_in(dir: &Path, source: CommandSource, prefix: &str) -> Vec<CliCommand> {
    fn walk(dir: &Path, ns: &str, source: CommandSource, prefix: &str, out: &mut Vec<CliCommand>) {
        let mut entries: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten().collect();
        entries.sort_by_key(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            (name.to_uppercase(), name)
        });
        for e in entries {
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_dir() && ns.is_empty() {
                walk(&e.path(), &format!("{name}:"), source, prefix, out);
            } else if kind.is_file()
                && let Some(stem) = name.strip_suffix(".md")
            {
                let meta = read_meta(&e.path());
                out.push(CliCommand {
                    name: format!("{prefix}{ns}{stem}"),
                    description: clip(meta.get("description").map_or("", String::as_str)),
                    kind: CommandKind::Command,
                    source,
                    hint: meta.get("argument-hint").cloned(),
                    id: None,
                });
            }
        }
    }
    let mut out = vec![];
    walk(dir, "", source, prefix, &mut out);
    out
}

fn read_json(file: &Path) -> Value {
    fs::read(file)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null)
}

fn claude(cwd: &Path, home: &Path, seen: &[String]) -> Vec<CliCommand> {
    use CommandSource::{Project, User};
    let mut out = [
        commands_in(&cwd.join(".claude/commands"), Project, ""),
        skills_in(&cwd.join(".claude/skills"), Project, ""),
        commands_in(&home.join(".claude/commands"), User, ""),
        skills_in(&home.join(".claude/skills"), User, ""),
    ]
    .concat();
    let settings = read_json(&home.join(".claude/settings.json"));
    let installed = read_json(&home.join(".claude/plugins/installed_plugins.json"));
    for (id, copies) in installed["plugins"].as_object().into_iter().flatten() {
        let Some(dir) = copies
            .as_array()
            .and_then(|c| c.last())
            .and_then(|c| c["installPath"].as_str())
        else {
            continue;
        };
        if settings["enabledPlugins"][id] == false {
            continue;
        }
        let plugin = id.split('@').next().unwrap_or(id);
        let dir = Path::new(dir);
        let prefix = format!("{plugin}:");
        out.extend(commands_in(&dir.join("commands"), CommandSource::Plugin, &prefix));
        out.extend(skills_in(&dir.join("skills"), CommandSource::Plugin, &prefix));
    }
    // The names claude itself reported at the start of its last turn cover its built-in commands too.
    let known: HashSet<String> = out.iter().map(|c| c.name.clone()).collect();
    for name in seen.iter().filter(|n| !known.contains(*n)) {
        let (kind, source) = (CommandKind::Command, CommandSource::Builtin);
        out.push(CliCommand {
            name: name.clone(),
            description: String::new(),
            kind,
            source,
            hint: None,
            id: None,
        });
    }
    out
}

fn codex(cwd: &Path, home: &Path) -> Vec<CliCommand> {
    use CommandSource::{Builtin, Project, User};
    let mut out = [
        skills_in(&cwd.join(".agents/skills"), Project, ""),
        skills_in(&home.join(".agents/skills"), User, ""),
        skills_in(&home.join(".codex/skills"), User, ""),
        skills_in(&home.join(".codex/skills/.system"), Builtin, ""),
    ]
    .concat();
    static PLUGIN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?m)^\[plugins\."([^"@]+)@([^"]+)"\]([^\[]*)"#).unwrap());
    static OFF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*enabled\s*=\s*false").unwrap());
    let config = fs::read(home.join(".codex/config.toml")).map(|b| String::from_utf8_lossy(&b).into_owned());
    // No codex config: no plugins.
    for m in PLUGIN.captures_iter(config.as_deref().unwrap_or("")) {
        let (plugin, market, body) = (&m[1], &m[2], &m[3]);
        if OFF.is_match(body) {
            continue;
        }
        let cache = home.join(".codex/plugins/cache").join(market).join(plugin);
        let mut versions = dirs(&cache);
        // Plain string order, so the newest version is the one that sorts last.
        versions.sort();
        let Some(newest) = versions.last() else { continue };
        let dir = cache.join(newest);
        let meta = read_json(&dir.join(".codex-plugin/plugin.json"));
        let short = &meta["interface"]["shortDescription"];
        let description = if short.is_null() { &meta["description"] } else { short };
        out.push(CliCommand {
            name: plugin.into(),
            description: clip(description.as_str().unwrap_or("")),
            kind: CommandKind::Plugin,
            source: CommandSource::Plugin,
            hint: None,
            id: Some(format!("{plugin}@{market}")),
        });
        out.extend(skills_in(
            &dir.join("skills"),
            CommandSource::Plugin,
            &format!("{plugin}:"),
        ));
    }
    out
}

fn agy(cwd: &Path, home: &Path) -> Vec<CliCommand> {
    let mut out = vec![];
    // agy looks in these from the folder up to the drive root (it stops at the repo root; close enough here).
    for dir in cwd.ancestors().filter(|d| !d.as_os_str().is_empty()) {
        for sub in [".agents", ".agent", "_agents", "_agent"] {
            out.extend(skills_in(&dir.join(sub).join("skills"), CommandSource::Project, ""));
        }
    }
    out.extend(skills_in(&home.join(".gemini/config/skills"), CommandSource::User, ""));
    out.extend(skills_in(
        &home.join(".gemini/antigravity/builtin/skills"),
        CommandSource::Builtin,
        "",
    ));
    for base in [cwd.join(".agents/plugins"), home.join(".gemini/config/plugins")] {
        for plugin in dirs(&base) {
            let meta = read_json(&base.join(&plugin).join("plugin.json"));
            let name = meta["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(&plugin);
            out.extend(skills_in(
                &base.join(&plugin).join("skills"),
                CommandSource::Plugin,
                &format!("{name}:"),
            ));
        }
    }
    out
}

/// What `reported` is keyed by: the agent and the folder, lower-cased where file names are not case-sensitive.
fn folder_key(agent: AgentKind, cwd: &Path) -> String {
    let path: PathBuf = resolve(cwd);
    let path = path.to_string_lossy();
    format!(
        "{}:{}",
        agent_name(agent),
        if cfg!(windows) {
            path.to_lowercase()
        } else {
            path.into_owned()
        }
    )
}

/// Notes the command names claude's `system:init` event listed for a folder: its built-ins are in no file, and the list
/// also holds that folder's project commands, which must not show up in another workspace. Returns whether `reported`
/// changed, so the caller saves it (`save_cli_commands`).
pub fn remember_commands(reported: &mut CliCommands, agent: AgentKind, cwd: &str, names: &[String]) -> bool {
    if cwd.is_empty() {
        return false;
    }
    let key = folder_key(agent, Path::new(cwd));
    let list: Vec<String> = names.iter().take(500).cloned().collect();
    if reported.get(&key) == Some(&list) {
        return false;
    }
    reported.insert(key, list);
    true
}

/// Commands, skills and plugins the CLI can use in this folder, first one of each name wins. `home` is the user's home
/// folder, and `reported` what `remember_commands` kept.
pub fn list_commands(agent: AgentKind, cwd: &Path, home: &Path, reported: &CliCommands) -> Vec<CliCommand> {
    let all = match agent {
        AgentKind::Api => return vec![],
        AgentKind::Claude => {
            let seen = reported.get(&folder_key(agent, cwd));
            claude(cwd, home, seen.map_or(&[], Vec::as_slice))
        }
        AgentKind::Codex => codex(cwd, home),
        AgentKind::Agy => agy(cwd, home),
    };
    let mut seen = HashSet::new();
    all.into_iter()
        .filter(|c| seen.insert((c.kind as u8, c.name.clone())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::fixture;
    use serde_json::json;

    fn golden(path: &str) -> Value {
        serde_json::from_slice(&fs::read(fixture(path)).unwrap()).unwrap()
    }

    #[test]
    fn frontmatter_reads_plain_quoted_and_block_values() {
        let fm = frontmatter(
            "---\nname: \"theme\"\ndescription: >-\n  Create themes.\n  Use for /theme.\nargument-hint: [file]\n---\nbody",
        );
        let expected: HashMap<String, String> = [
            ("name", "theme"),
            ("description", "Create themes. Use for /theme."),
            ("argument-hint", "[file]"),
        ]
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .into();
        assert_eq!(fm, expected);
    }

    #[test]
    fn frontmatter_matches_the_typescript() {
        let cases = fs::read_to_string(fixture("frontmatter.json")).unwrap();
        for case in serde_json::from_str::<Vec<Value>>(&cases).unwrap() {
            let fields = frontmatter(case["text"].as_str().unwrap());
            assert_eq!(
                serde_json::to_value(fields).unwrap(),
                case["fields"],
                "{}",
                case["text"]
            );
        }
    }

    /// Writes the golden tree (`@ROOT@` is where it goes) and lists every CLI's commands in its project.
    fn listing(root: &Path) -> Value {
        for (file, text) in golden("tree.json").as_object().unwrap() {
            let to = root.join(file);
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::write(
                to,
                text.as_str()
                    .unwrap()
                    .replace("@ROOT@", &root.to_string_lossy().replace('\\', "\\\\")),
            )
            .unwrap();
        }
        let (home, project) = (root.join("home"), root.join("project"));
        // agy also reads every folder above the project, which on a real machine holds the user's own skills.
        let keep = |list: Vec<CliCommand>| -> Vec<CliCommand> {
            list.into_iter()
                .filter(|c| c.name.rsplit(':').next().unwrap().starts_with("fx-"))
                .collect()
        };
        let none = CliCommands::new();
        let all = |agent| serde_json::to_value(keep(list_commands(agent, &project, &home, &none))).unwrap();
        json!({ "claude": all(AgentKind::Claude), "codex": all(AgentKind::Codex), "agy": all(AgentKind::Agy) })
    }

    #[test]
    fn listings_match_the_typescript() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(listing(root.path()), golden("listing.json"));
    }

    #[test]
    fn list_commands_returns_unique_entries_for_every_cli() {
        let root = tempfile::tempdir().unwrap();
        listing(root.path());
        let (home, project) = (root.path().join("home"), root.path().join("project"));
        for agent in [AgentKind::Claude, AgentKind::Codex, AgentKind::Agy] {
            let all = list_commands(agent, &project, &home, &CliCommands::new());
            let unique: HashSet<_> = all.iter().map(|c| (c.kind as u8, c.name.clone())).collect();
            assert_eq!(unique.len(), all.len());
        }
        assert!(list_commands(AgentKind::Api, &project, &home, &CliCommands::new()).is_empty());
    }

    #[test]
    fn claude_names_not_in_any_file_are_its_built_ins() {
        let root = tempfile::tempdir().unwrap();
        let (home, project) = (root.path().join("home"), root.path().join("project"));
        fs::create_dir_all(project.join(".claude/commands")).unwrap();
        fs::write(
            project.join(".claude/commands/mine.md"),
            "---\ndescription: Mine.\n---\n",
        )
        .unwrap();
        let mut reported = CliCommands::new();
        let cwd = project.to_string_lossy();
        assert!(remember_commands(
            &mut reported,
            AgentKind::Claude,
            &cwd,
            &["compact".into(), "mine".into()]
        ));
        // The same list again changes nothing, and a folder spelled another way is the same folder.
        let again = format!("{}{}.", cwd, std::path::MAIN_SEPARATOR);
        assert!(!remember_commands(
            &mut reported,
            AgentKind::Claude,
            &again,
            &["compact".into(), "mine".into()]
        ));
        assert!(!remember_commands(&mut reported, AgentKind::Claude, "", &["x".into()]));
        let list = list_commands(AgentKind::Claude, &project, &home, &reported);
        let names: Vec<_> = list.iter().map(|c| (c.name.as_str(), c.source)).collect();
        assert_eq!(
            names,
            [("mine", CommandSource::Project), ("compact", CommandSource::Builtin)]
        );
        // Another folder does not see them.
        assert!(list_commands(AgentKind::Claude, &home, &home, &reported).is_empty());
        // At most 500 names are kept.
        let many: Vec<String> = (0..600).map(|i| i.to_string()).collect();
        assert!(remember_commands(&mut reported, AgentKind::Claude, "/other", &many));
        assert_eq!(reported.values().last().unwrap().len(), 500);
    }

    // fixtures/data/cli-commands.json has what the Bun app wrote for a Windows folder.
    #[cfg(windows)]
    #[test]
    fn the_reported_key_is_the_one_the_bun_app_writes() {
        let mut reported = CliCommands::new();
        remember_commands(&mut reported, AgentKind::Claude, "F:/work/./sample-storefront/", &[]);
        assert_eq!(
            reported.keys().collect::<Vec<_>>(),
            ["claude:f:\\work\\sample-storefront"]
        );
    }

    #[test]
    fn long_descriptions_are_cut_in_utf16_units() {
        assert_eq!(clip(&"a".repeat(240)), "a".repeat(240));
        assert_eq!(clip(&"a".repeat(241)), format!("{}…", "a".repeat(239)));
        // 242 units: the cut at 239 falls inside the 120th emoji.
        assert_eq!(clip(&"🎉".repeat(121)), format!("{}\u{fffd}…", "🎉".repeat(119)));
    }
}

//! The system prompt (`systemPrompt` of `server/agents/api/agent.ts`): the tools, a few rules, and where the agent is.

use crate::js;
use crate::tools::Tool;
use regex::Regex;
use std::path::Path;
use std::sync::LazyLock;
use std::time::SystemTime;

const MAX_AGENTS_MD: usize = 20_000;

/// `key: value` frontmatter, folded and literal block values (`>-`, `|`) included: `frontmatter` of commands.ts.
// shortcut: a copy of what Phase 3 ports into `agents`; use that one when both are merged.
fn frontmatter(text: &str) -> Vec<(String, String)> {
    static HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^---\r?\n((?s:.)*?)\r?\n---").unwrap());
    static KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([A-Za-z0-9_][A-Za-z0-9_-]*):\s*(.*)$").unwrap());
    static BLOCK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[>|][-+]?$").unwrap());
    let head = HEAD.captures(text).map_or("", |m| m.get(1).unwrap().as_str());
    let lines: Vec<&str> = head.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
    let mut out: Vec<(String, String)> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if let Some(m) = KEY.captures(lines[i]) {
            let mut value = m[2].to_owned();
            if BLOCK.is_match(&value) {
                let mut block = Vec::new();
                while i + 1 < lines.len() && lines[i + 1].chars().next().is_none_or(js::is_space) {
                    i += 1;
                    block.push(js::trim(lines[i]));
                }
                value = block
                    .into_iter()
                    .filter(|l| !l.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
            }
            let value = value.strip_prefix(['"', '\'']).unwrap_or(&value);
            let value = value.strip_suffix(['"', '\'']).unwrap_or(value);
            match out.iter_mut().find(|(k, _)| *k == m[1]) {
                Some(slot) => slot.1 = value.to_owned(),
                None => out.push((m[1].to_owned(), value.to_owned())),
            }
        }
        i += 1;
    }
    out
}

/// `new Date().toISOString().slice(0, 10)`: today's date in UTC.
fn today() -> String {
    let secs = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    date_of((secs / 86_400) as i64)
}

/// The calendar date of a day count from 1970-01-01 (days from civil, in reverse).
fn date_of(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let year_of_era = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let day_of_year = doe - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let m = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * m + 2) / 5 + 1;
    let month = if m < 10 { m + 3 } else { m - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// `process.platform`.
fn platform() -> &'static str {
    match std::env::consts::OS {
        "windows" => "win32",
        "macos" => "darwin",
        other => other,
    }
}

pub fn system_prompt(cwd: &Path, tools: &[Tool]) -> String {
    let has = |name| tools.iter().any(|t| t.name == name);
    let list: Vec<String> = tools.iter().map(|t| format!("- {}: {}", t.name, t.summary)).collect();
    let mut guidelines = vec![
        "Guidelines:",
        "- Use read to examine files instead of shell commands such as cat.",
    ];
    if has("edit") {
        guidelines.extend([
            "- Use edit for targeted changes. Batch changes to one file in a single call.",
            "- Each edits[].oldText must match the file exactly and only once. Keep matches short and apart from each other.",
            "- Use write only for new files or complete rewrites.",
        ]);
    } else {
        guidelines.push("- You can read but not change anything: describe the change instead of making it.");
    }
    guidelines.extend([
        "- Be concise in your responses.",
        "- Show file paths clearly when working with files.",
    ]);
    let mut parts = vec![
        "You are a coding assistant running inside fstack, a local app that runs several coding agents as one team. Help the user inspect files, run commands and change code.".to_owned(),
        format!("Available tools:\n{}", list.join("\n")),
        guidelines.join("\n"),
    ];
    if let Ok(agents_md) = std::fs::read(cwd.join("AGENTS.md")) {
        let text = String::from_utf8_lossy(&agents_md);
        parts.push(format!(
            "Project instructions from AGENTS.md:\n{}",
            js::head(&text, MAX_AGENTS_MD)
        ));
    }
    let skills_dir = cwd.join(".agents").join("skills");
    let mut dirs: Vec<String> = std::fs::read_dir(&skills_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|d| d.file_type().is_ok_and(|t| t.is_dir()) && d.path().join("SKILL.md").exists())
        .map(|d| d.file_name().to_string_lossy().into_owned())
        .collect();
    dirs.sort_by_key(|d| d.to_lowercase());
    let skills: Vec<String> = dirs
        .iter()
        .map(|name| {
            let file = format!(".agents/skills/{name}/SKILL.md");
            let meta = frontmatter(&std::fs::read_to_string(cwd.join(&file)).unwrap_or_default());
            let get = |key| meta.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
            let name = get("name").filter(|n| !n.is_empty()).unwrap_or(name);
            format!("- {name}: {} ({file})", get("description").unwrap_or_default())
        })
        .collect();
    if !skills.is_empty() {
        parts.push(format!(
            "Skills: when a task matches one, read its file first and follow it.\n{}",
            skills.join("\n")
        ));
    }
    let shell_note = if platform() == "win32" && has("shell") {
        " (the shell tool runs PowerShell)"
    } else {
        ""
    };
    parts.push(
        [
            format!("Current date: {}", today()),
            format!("Current working directory: {}", cwd.display()),
            format!("Platform: {}{shell_note}", platform()),
        ]
        .join("\n"),
    );
    parts.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use fstack_core::Permission;

    #[test]
    fn dates_come_from_day_counts() {
        assert_eq!(date_of(0), "1970-01-01");
        assert_eq!(date_of(19_723), "2024-01-01");
        assert_eq!(date_of(19_782), "2024-02-29");
        assert_eq!(date_of(20_443), "2025-12-21");
        assert_eq!(today().len(), 10);
    }

    #[test]
    fn frontmatter_reads_plain_folded_and_quoted_values() {
        let text = "---\nname: \"demo\"\ndescription: >-\n  folds over\n  two lines\nother: x\n---\nbody: not me\n";
        let meta = frontmatter(text);
        assert_eq!(
            meta,
            [
                ("name".into(), "demo".into()),
                ("description".into(), "folds over two lines".into()),
                ("other".into(), "x".into())
            ]
        );
        assert!(frontmatter("no head: here").is_empty());
    }

    #[test]
    fn the_prompt_names_the_tools_the_instructions_and_the_skills() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("AGENTS.md"), "Be kind.").unwrap();
        let skill = dir.path().join(".agents").join("skills").join("tidy");
        std::fs::create_dir_all(&skill).unwrap();
        std::fs::write(skill.join("SKILL.md"), "---\ndescription: Tidies up\n---\n").unwrap();
        let read = crate::tools::Toolbox::new(dir.path(), Permission::Read, &[]).unwrap();
        let prompt = system_prompt(dir.path(), &read.tools);
        assert!(
            prompt.contains("- read: Read file contents, text or images\n- grep: "),
            "{prompt}"
        );
        assert!(prompt.contains("You can read but not change anything"));
        assert!(prompt.contains("Project instructions from AGENTS.md:\nBe kind."));
        assert!(prompt.contains("Skills: when a task matches one, read its file first and follow it.\n- tidy: Tidies up (.agents/skills/tidy/SKILL.md)"));
        let edit = crate::tools::Toolbox::new(dir.path(), Permission::Full, &[]).unwrap();
        let prompt = system_prompt(dir.path(), &edit.tools);
        assert!(prompt.contains("- Use edit for targeted changes."));
        assert!(prompt.ends_with(&format!(
            "Platform: {}{}",
            platform(),
            if cfg!(windows) {
                " (the shell tool runs PowerShell)"
            } else {
                ""
            }
        )));
    }
}

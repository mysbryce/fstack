//! The api agent's tools (`server/agents/api/tools.ts`): which a permission level gets, how each runs, and what each
//! refuses. A tool that fails answers with its message, which the model reads as `error: ...`.

use crate::js;
use base64::{Engine, engine::general_purpose::STANDARD};
use fstack_core::Permission;
use globset::GlobBuilder;
use icu_collator::{Collator, CollatorPreferences, options::CollatorOptions};
use regex::{Regex, RegexBuilder};
use serde_json::{Value, json};
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, LazyLock, Mutex};
use tokio::io::{AsyncRead, AsyncReadExt};

const MAX_LINES: usize = 2000;
const MAX_CHARS: usize = 50_000;
const MAX_FILE: u64 = 2_000_000;
const MAX_IMAGE: u64 = 5_000_000;
/// How long a command's last output may take to arrive once it has ended.
const LAST_OUTPUT: std::time::Duration = std::time::Duration::from_secs(3);
/// `CREATE_NO_WINDOW`: a child of the app opens no console.
#[cfg(windows)]
const NO_WINDOW: u32 = 0x0800_0000;

/// A tool's answer: text, or text with an image the model is shown after the tool results.
#[derive(Debug, PartialEq, Eq)]
pub enum Output {
    Text(String),
    Image { text: String, url: String },
}

pub struct Tool {
    pub name: &'static str,
    /// One line for the system prompt's tool list.
    pub summary: String,
    pub description: String,
    pub parameters: Value,
}

type Run<T = Output> = Result<T, String>;
type Matcher = Box<dyn Fn(&str) -> bool>;

fn tool(name: &'static str, summary: &str, description: String, parameters: Value) -> Tool {
    Tool {
        name,
        summary: summary.to_owned(),
        description,
        parameters,
    }
}

/// The tools a turn may use at one permission level, and the folder they work in.
pub struct Toolbox {
    pub tools: Vec<Tool>,
    cwd: PathBuf,
    /// `cwd` with links followed, which the paths the tools make are shown against.
    root: PathBuf,
    permission: Permission,
    allow: Vec<String>,
}

impl Toolbox {
    pub fn new(cwd: &Path, permission: Permission, allow: &[String]) -> Run<Self> {
        let cwd = std::path::absolute(cwd).map_err(|e| fs_err("realpath", cwd, e))?;
        let root = dunce::canonicalize(&cwd).map_err(|e| fs_err("realpath", &cwd, e))?;
        let shell = shell_tool(permission, allow);
        let tools = if permission == Permission::Read {
            // At the read level, `allow` holds only commands that read, such as fgraph find.
            [
                Some(read_tool()),
                Some(grep_tool()),
                Some(find_tool()),
                Some(ls_tool()),
                (!allow.is_empty()).then_some(shell),
            ]
            .into_iter()
            .flatten()
            .collect()
        } else {
            let shell = (permission == Permission::Full || !allow.is_empty()).then_some(shell);
            [
                Some(read_tool()),
                Some(write_tool()),
                Some(edit_tool()),
                shell,
                Some(grep_tool()),
                Some(find_tool()),
                Some(ls_tool()),
            ]
            .into_iter()
            .flatten()
            .collect()
        };
        Ok(Self {
            tools,
            cwd,
            root,
            permission,
            allow: allow.to_vec(),
        })
    }

    /// The line the activity log shows for a call.
    pub fn describe(&self, name: &str, args: &Value) -> String {
        let arg = |key| js::display(args.get(key));
        match name {
            "read" | "write" | "edit" => format!("{name} {}", arg("path")),
            "ls" => format!(
                "ls {}",
                Some(arg("path"))
                    .filter(|p| !p.is_empty())
                    .unwrap_or_else(|| ".".into())
            ),
            "find" | "grep" => format!("{name} {}", arg("pattern")),
            _ => format!("$ {}", arg("command")),
        }
    }

    pub async fn run(&self, name: &str, args: &Value) -> Run {
        match name {
            "read" => self.read(args),
            "ls" => self.ls(args).map(Output::Text),
            "find" => self.find(args).map(Output::Text),
            "grep" => self.grep(args).map(Output::Text),
            "write" => self.write(args).map(Output::Text),
            "edit" => self.edit(args).map(Output::Text),
            "shell" => self.shell(args).await.map(Output::Text),
            other => Err(format!("no tool named {other}")),
        }
    }

    fn at(&self, p: Option<&Value>) -> Run<PathBuf> {
        match p {
            Some(Value::String(p)) => path_in(&self.cwd, p, self.permission == Permission::Full),
            _ => Err("path is required".into()),
        }
    }

    /// `at` for a file to change. Below full permission .git is refused: git would run a hook or a command put there.
    fn at_to_write(&self, p: Option<&Value>) -> Run<PathBuf> {
        let file = self.at(p)?;
        let in_git = |rel: &Path| rel.components().any(|c| c.as_os_str().eq_ignore_ascii_case(".git"));
        if self.permission != Permission::Full && file.strip_prefix(&self.root).is_ok_and(in_git) {
            return Err(format!(
                "{} is in .git, which only git commands may change",
                js::display(p)
            ));
        }
        Ok(file)
    }

    /// `path` as the tools show it: against the real folder when inside it.
    fn shown(&self, full: &Path) -> String {
        match full.strip_prefix(&self.root) {
            Ok(rel) if !rel.as_os_str().is_empty() => slash(rel),
            _ => slash(full),
        }
    }

    /// The `path` argument when given, else the working directory.
    fn dir_arg(&self, a: &Value) -> Run<PathBuf> {
        let path = a.get("path").filter(|p| js::truthy(Some(p)));
        self.at(Some(path.unwrap_or(&json!("."))))
    }

    fn read(&self, a: &Value) -> Run {
        let file = self.at(a.get("path"))?;
        let name = js::display(a.get("path"));
        let ext = file.extension().map(|e| e.to_string_lossy().to_lowercase());
        let mime = match ext.as_deref() {
            Some("png") => Some("image/png"),
            Some("jpg" | "jpeg") => Some("image/jpeg"),
            Some("gif") => Some("image/gif"),
            Some("webp") => Some("image/webp"),
            _ => None,
        };
        if let Some(mime) = mime {
            let size = std::fs::metadata(&file).map_err(|e| fs_err("stat", &file, e))?.len();
            if size > MAX_IMAGE {
                return Err(format!(
                    "{name} is {:.1} MB: images over {} MB need a smaller copy first",
                    size as f64 / 1e6,
                    MAX_IMAGE / 1_000_000
                ));
            }
            let bytes = std::fs::read(&file).map_err(|e| fs_err("open", &file, e))?;
            return Ok(Output::Image {
                text: format!("{name}: image, {} KB, shown below", size.div_ceil(1000)),
                url: format!("data:{mime};base64,{}", STANDARD.encode(bytes)),
            });
        }
        let buf = read_file(&file)?;
        if is_binary(&buf) {
            return Ok(Output::Text(format!("{name} is a binary file of {} bytes", buf.len())));
        }
        let text = String::from_utf8_lossy(&buf);
        let lines = split_lines(&text);
        let start = (js::number_or(a.get("offset"), 1.0).max(1.0) - 1.0) as usize;
        if start >= lines.len() {
            let offset = js::display(a.get("offset"));
            return Err(format!(
                "offset {offset} is past the end: the file has {} lines",
                lines.len()
            ));
        }
        let max = lines
            .len()
            .min(start + js::number_or(a.get("limit"), MAX_LINES as f64).max(1.0) as usize);
        let (mut end, mut size) = (start, 0);
        while end < max && (end == start || size + lines[end].chars().count() < MAX_CHARS) {
            size += lines[end].chars().count() + 1;
            end += 1;
        }
        let shown = js::head(&lines[start..end].join("\n"), MAX_CHARS);
        let more = format!(
            "\n\n[lines {}-{end} of {}; offset={} reads on]",
            start + 1,
            lines.len(),
            end + 1
        );
        Ok(Output::Text(if end < lines.len() { shown + &more } else { shown }))
    }

    fn ls(&self, a: &Value) -> Run<String> {
        let limit = js::number_or(a.get("limit"), 500.0).max(1.0) as usize;
        let dir = self.dir_arg(a)?;
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .and_then(|entries| {
                entries
                    .map(|e| {
                        let e = e?;
                        let name = e.file_name().to_string_lossy().into_owned();
                        Ok(if e.file_type()?.is_dir() { name + "/" } else { name })
                    })
                    .collect()
            })
            .map_err(|e| fs_err("scandir", &dir, e))?;
        // `localeCompare` of the TypeScript: ICU's root collation, which JavaScript runs for any language.
        let collator = Collator::try_new(CollatorPreferences::default(), CollatorOptions::default())
            .map_err(|e| format!("no collation: {e}"))?;
        names.sort_by(|x, y| collator.compare(x, y));
        if names.is_empty() {
            return Ok("(empty directory)".into());
        }
        let more = names.len().saturating_sub(limit);
        names.truncate(limit);
        Ok(names.join("\n") + &more_note(more))
    }

    fn find(&self, a: &Value) -> Run<String> {
        let pattern = str_arg(a.get("pattern"), "pattern")?;
        let dir = self.dir_arg(a)?;
        let limit = js::number_or(a.get("limit"), 1000.0).max(1.0) as usize;
        let wanted = glob_match(&pattern)?;
        let hits: Vec<String> = list_files(&dir).into_iter().filter(|f| wanted(f)).collect();
        if hits.is_empty() {
            return Ok("no files found".into());
        }
        let shown: Vec<String> = hits.iter().take(limit).map(|f| self.shown(&dir.join(f))).collect();
        let more = hits.len().saturating_sub(limit);
        Ok(shown.join("\n") + &more_note(more))
    }

    // shortcut: the regex crate's syntax, not JavaScript's (no lookaround or backreferences, `\d` and `\w` take Unicode);
    // upgrade with fancy-regex if models write such patterns.
    fn grep(&self, a: &Value) -> Run<String> {
        let pattern = str_arg(a.get("pattern"), "pattern")?;
        let source = if js::truthy(a.get("literal")) {
            regex::escape(&pattern)
        } else {
            pattern
        };
        let re = RegexBuilder::new(&source)
            .case_insensitive(js::truthy(a.get("ignoreCase")))
            .build()
            .map_err(|e| format!("Invalid regular expression: /{source}/: {e}"))?;
        let target = self.dir_arg(a)?;
        let one = std::fs::metadata(&target)
            .map_err(|e| fs_err("stat", &target, e))?
            .is_file();
        let dir = if one {
            target.parent().unwrap_or(&target).to_path_buf()
        } else {
            target.clone()
        };
        let files = if one {
            vec![
                target
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            ]
        } else {
            list_files(&dir)
        };
        let limit = js::number_or(a.get("limit"), 100.0).max(1.0) as usize;
        let around = js::number(a.get("context")).max(0.0) as usize;
        let wanted = match a.get("glob").filter(|g| js::truthy(Some(g))) {
            Some(g) => glob_match(&js::display(Some(g)))?,
            None => Box::new(|_: &str| true),
        };
        let mut out: Vec<String> = Vec::new();
        let mut found = 0;
        for f in files {
            if found >= limit {
                break;
            }
            if !wanted(&f) {
                continue;
            }
            let file = dir.join(&f);
            // Git lists what is behind a link too, which below full permission may lead out of the folder.
            if self.permission != Permission::Full
                && !dunce::canonicalize(&file).is_ok_and(|real| real.starts_with(&self.root))
            {
                continue;
            }
            let Ok(buf) = std::fs::read(&file) else { continue };
            if buf.len() as u64 > MAX_FILE || is_binary(&buf) {
                continue;
            }
            let name = self.shown(&dir.join(&f));
            let text = String::from_utf8_lossy(&buf);
            let lines = split_lines(&text);
            let mut printed: Option<usize> = None;
            for (i, line) in lines.iter().enumerate() {
                if found >= limit {
                    break;
                }
                if !re.is_match(line) {
                    continue;
                }
                found += 1;
                let from = printed.map_or(0, |p| p + 1).max(i.saturating_sub(around));
                let to = (i + around).min(lines.len() - 1);
                for (j, text) in lines.iter().enumerate().take(to + 1).skip(from) {
                    let sep = if j == i { ':' } else { '-' };
                    out.push(format!("{name}{sep}{}{sep} {}", j + 1, js::head(text, 500)));
                    printed = Some(j);
                }
            }
        }
        if out.is_empty() {
            return Ok("no matches".into());
        }
        let stopped = format!("\n[stopped at {limit} matches]");
        Ok(tail(&out.join("\n")) + if found >= limit { &stopped } else { "" })
    }

    fn write(&self, a: &Value) -> Run<String> {
        let file = self.at_to_write(a.get("path"))?;
        let content = str_arg(a.get("content"), "content")?;
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| fs_err("mkdir", dir, e))?;
        }
        std::fs::write(&file, &content).map_err(|e| fs_err("open", &file, e))?;
        Ok(format!("wrote {} bytes to {}", content.len(), self.shown(&file)))
    }

    fn edit(&self, a: &Value) -> Run<String> {
        let file = self.at_to_write(a.get("path"))?;
        let name = js::display(a.get("path"));
        // Read loosely, the bytes that are not text would be written back as U+FFFD.
        let raw = String::from_utf8(read_file(&file)?)
            .map_err(|_| format!("{name} is not UTF-8 text: edit it with a command that knows its encoding"))?;
        // Matched on \n endings, so a model that writes \n still edits a CRLF file, which keeps CRLF.
        let text = raw.replace("\r\n", "\n");
        // Where `text` lost a \r, to find a place of it in the file again.
        let lost: Vec<usize> = raw
            .match_indices("\r\n")
            .enumerate()
            .map(|(i, (at, _))| at - i)
            .collect();
        let in_raw = |at: usize| at + lost.partition_point(|l| *l < at);
        let edits = a
            .get("edits")
            .and_then(Value::as_array)
            .filter(|e| !e.is_empty())
            .ok_or("edits must list at least one {oldText, newText}")?;
        let mut spans = Vec::new();
        for (i, e) in edits.iter().enumerate() {
            let old = str_arg(e.get("oldText"), &format!("edits[{i}].oldText"))?.replace("\r\n", "\n");
            let new = str_arg(e.get("newText"), &format!("edits[{i}].newText"))?.replace("\r\n", "\n");
            if old.is_empty() {
                return Err(format!("edits[{i}].oldText is empty"));
            }
            let from = text
                .find(&old)
                .ok_or_else(|| format!("edits[{i}].oldText is not in {name}"))?;
            let after = from + old.chars().next().map_or(1, char::len_utf8);
            if text[after..].contains(&old) {
                return Err(format!(
                    "edits[{i}].oldText occurs more than once in {name}: add lines around it"
                ));
            }
            spans.push((from, from + old.len(), new));
        }
        spans.sort_by_key(|s| s.0);
        if spans.windows(2).any(|w| w[1].0 < w[0].1) {
            return Err("two edits overlap: merge them into one".into());
        }
        let (mut out, mut pos) = (String::new(), 0);
        for (from, to, new) in &spans {
            out.push_str(&raw[pos..in_raw(*from)]);
            if lost.is_empty() {
                out.push_str(new);
            } else {
                out.push_str(&new.replace('\n', "\r\n"));
            }
            pos = in_raw(*to);
        }
        out.push_str(&raw[pos..]);
        std::fs::write(&file, out).map_err(|e| fs_err("open", &file, e))?;
        let n = spans.len();
        Ok(format!(
            "edited {}: {n} change{}",
            self.shown(&file),
            if n == 1 { "" } else { "s" }
        ))
    }

    async fn shell(&self, a: &Value) -> Run<String> {
        let command = str_arg(a.get("command"), "command")?;
        if self.permission != Permission::Full && !allowed_command(&command, &self.allow) {
            let allow = self.allow.join(", ");
            return Err(format!(
                "not allowed: commands must start with one of {allow} and hold no ; & | < > $ ( )"
            ));
        }
        let seconds = js::number_or(a.get("timeout"), 0.0);
        Ok(run_shell(&self.cwd, &command, (seconds > 0.0).then_some(seconds)).await)
    }
}

fn read_tool() -> Tool {
    tool(
        "read",
        "Read file contents, text or images",
        format!(
            "Read a text file, or look at an image (png, jpg, gif, webp). Long files come in parts of {MAX_LINES} lines or {} KB: use offset and limit to read on.",
            MAX_CHARS / 1000
        ),
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "File path, relative to the working directory or absolute" },
                "offset": { "type": "integer", "description": "First line to read, from 1" },
                "limit": { "type": "integer", "description": "Most lines to read" },
            },
            "required": ["path"],
        }),
    )
}

fn ls_tool() -> Tool {
    tool(
        "ls",
        "List directory contents",
        "List a directory's entries, folders marked with a trailing /, dotfiles included.".into(),
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Directory, the working directory by default" },
                "limit": { "type": "integer", "description": "Most entries, 500 by default" },
            },
        }),
    )
}

fn find_tool() -> Tool {
    tool(
        "find",
        "Find files by glob pattern (respects .gitignore)",
        "Find files by glob. A pattern without \"/\" matches file names at any depth (\"*.ts\"); one with \"/\" matches paths (\"src/**/*.ts\").".into(),
        json!({
            "type": "object",
            "properties": {
                "pattern": { "type": "string", "description": "Glob pattern" },
                "path": { "type": "string", "description": "Directory to search, the working directory by default" },
                "limit": { "type": "integer", "description": "Most results, 1000 by default" },
            },
            "required": ["pattern"],
        }),
    )
}

fn grep_tool() -> Tool {
    tool(
        "grep",
        "Search file contents for patterns (respects .gitignore)",
        "Search file contents with a regular expression, or plain text when literal is true. Prints path:line: text."
            .into(),
        json!({
            "type": "object",
            "properties": {
                "pattern": { "type": "string", "description": "Regular expression (JavaScript syntax), or text when literal" },
                "path": { "type": "string", "description": "File or directory to search, the working directory by default" },
                "glob": { "type": "string", "description": "Only files matching this glob, e.g. \"*.ts\"" },
                "ignoreCase": { "type": "boolean" },
                "literal": { "type": "boolean", "description": "Treat pattern as plain text" },
                "context": { "type": "integer", "description": "Lines to show around each match" },
                "limit": { "type": "integer", "description": "Most matches, 100 by default" },
            },
            "required": ["pattern"],
        }),
    )
}

fn write_tool() -> Tool {
    tool(
        "write",
        "Create or overwrite files",
        "Write a whole file, making its folders. For a change to an existing file, use edit.".into(),
        json!({
            "type": "object",
            "properties": { "path": { "type": "string" }, "content": { "type": "string" } },
            "required": ["path", "content"],
        }),
    )
}

fn edit_tool() -> Tool {
    tool(
        "edit",
        "Make precise file edits with exact text replacement, including multiple disjoint edits in one call",
        "Replace exact text in a file. Each oldText must match the file exactly once, and edits must not overlap; all are matched against the file as it was before the call.".into(),
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string" },
                "edits": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": { "oldText": { "type": "string" }, "newText": { "type": "string" } },
                        "required": ["oldText", "newText"],
                    },
                },
            },
            "required": ["path", "edits"],
        }),
    )
}

fn shell_tool(permission: Permission, allow: &[String]) -> Tool {
    let name = if cfg!(windows) { "PowerShell" } else { "sh" };
    let allow = allow.join(", ");
    let full = permission == Permission::Full;
    tool(
        "shell",
        &if full {
            format!("Run {name} commands")
        } else {
            format!("Run {name} commands that start with: {allow}")
        },
        format!("Run a {name} command in the working directory and get its combined output and exit code.")
            + &if full {
                String::new()
            } else {
                format!(" Only commands that start with one of these run, with no ; & | < > $ ( ): {allow}")
            },
        json!({
            "type": "object",
            "properties": {
                "command": { "type": "string" },
                "timeout": { "type": "number", "description": "Seconds before the command is stopped; none by default" },
            },
            "required": ["command"],
        }),
    )
}

/// The line that says how many entries a list left out.
fn more_note(more: usize) -> String {
    if more > 0 {
        format!("\n[{more} more]")
    } else {
        String::new()
    }
}

fn str_arg(v: Option<&Value>, name: &str) -> Run<String> {
    match v {
        Some(Value::String(s)) => Ok(s.clone()),
        _ => Err(format!("{name} must be a string")),
    }
}

/// An I/O error in the words Node uses, which the model has read many times: `ENOENT: no such file or directory, open 'x'`.
fn fs_err(op: &str, path: &Path, err: std::io::Error) -> String {
    let what = match err.kind() {
        ErrorKind::NotFound => "ENOENT: no such file or directory",
        ErrorKind::PermissionDenied => "EACCES: permission denied",
        ErrorKind::AlreadyExists => "EEXIST: file already exists",
        _ => return format!("{op} '{}': {err}", path.display()),
    };
    format!("{what}, {op} '{}'", path.display())
}

fn read_file(file: &Path) -> Run<Vec<u8>> {
    if file.is_dir() {
        return Err("EISDIR: illegal operation on a directory, read".into());
    }
    std::fs::read(file).map_err(|e| fs_err("open", file, e))
}

/// Keeps the end of long output, where results and errors land.
fn tail(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out = if lines.len() > MAX_LINES {
        lines[lines.len() - MAX_LINES..].join("\n")
    } else {
        text.to_owned()
    };
    let chars = out.chars().count();
    if chars > MAX_CHARS {
        out = out.chars().skip(chars - MAX_CHARS).collect();
    }
    let (all, kept) = (text.chars().count(), out.chars().count());
    if kept < all {
        format!("[earlier output left out: {} characters]\n{out}", all - kept)
    } else {
        out
    }
}

fn is_binary(buf: &[u8]) -> bool {
    buf[..buf.len().min(8000)].contains(&0)
}

/// `split(/\r?\n/)`: a file that ends in a newline has an empty last line.
fn split_lines(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    let last = lines.len() - 1;
    for line in &mut lines[..last] {
        *line = line.strip_suffix('\r').unwrap_or(line);
    }
    lines
}

fn slash(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// At the edit level a command runs only when it is an allowed prefix, plain: nothing chained, piped or redirected.
pub fn allowed_command(command: &str, allow: &[String]) -> bool {
    if command.contains([';', '&', '|', '<', '>', '`', '$', '(', ')', '{', '}', '\r', '\n']) {
        return false;
    }
    let c = js::trim(command);
    allow
        .iter()
        .any(|p| c == p || c.strip_prefix(p.as_str()).is_some_and(|rest| rest.starts_with(' ')))
}

/// `path.resolve` without touching the disk: `.` and `..` read lexically.
fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

/// A path the tools may use. Below full permission it must stay inside the workspace folder, links followed.
pub fn path_in(root: &Path, p: &str, anywhere: bool) -> Run<PathBuf> {
    if p.is_empty() {
        return Err("path is required".into());
    }
    let full = normalize(&root.join(p));
    if anywhere {
        return Ok(full);
    }
    // A file about to be made has no real path yet: resolve the part that exists and keep the rest.
    let mut probe = full.as_path();
    let mut rest = Vec::new();
    while probe.symlink_metadata().is_err() {
        let (Some(name), Some(parent)) = (probe.file_name(), probe.parent()) else {
            break;
        };
        rest.push(name);
        probe = parent;
    }
    let real = dunce::canonicalize(probe).map_err(|e| fs_err("realpath", probe, e))?;
    let real = rest.iter().rev().fold(real, |path, name| path.join(name));
    if real
        .strip_prefix(dunce::canonicalize(root).map_err(|e| fs_err("realpath", root, e))?)
        .is_err()
    {
        return Err(format!("{p} is outside the workspace folder"));
    }
    Ok(real)
}

/// Files under `dir`, relative to it: git's list where there is one, so ignored files stay out.
fn list_files(dir: &Path) -> Vec<String> {
    let mut git = std::process::Command::new("git");
    git.args(["ls-files", "-co", "--exclude-standard", "-z"])
        .current_dir(dir)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut git, NO_WINDOW);
    if let Ok(out) = git
        .output()
        .map_err(drop)
        .and_then(|o| o.status.success().then_some(o).ok_or(()))
    {
        return String::from_utf8_lossy(&out.stdout)
            .split('\0')
            .filter(|f| !f.is_empty())
            .map(str::to_owned)
            .collect();
    }
    // No git here, or no repository: walk the folder instead.
    fn walk(dir: &Path, rel: &str, files: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir.join(rel)) else {
            return;
        };
        for entry in entries.flatten() {
            if files.len() >= 100_000 {
                return;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == ".git" || name == "node_modules" {
                continue;
            }
            let r = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            match entry.file_type() {
                Ok(t) if t.is_dir() => walk(dir, &r, files),
                Ok(t) if t.is_file() => files.push(r),
                _ => {}
            }
        }
    }
    let mut files = Vec::new();
    walk(dir, "", &mut files);
    files
}

/// A glob without "/" matches a file name at any depth, as `find -name` does.
// shortcut: globset's syntax, which differs from Bun.Glob's at the edges (negation, extglobs); upgrade if a pattern differs.
fn glob_match(glob: &str) -> Run<Matcher> {
    let g = GlobBuilder::new(glob)
        .literal_separator(true)
        .build()
        .map_err(|e| format!("invalid pattern {glob}: {e}"))?
        .compile_matcher();
    Ok(if glob.contains('/') {
        Box::new(move |f| g.is_match(f))
    } else {
        Box::new(move |f| g.is_match(f.rsplit('/').next().unwrap_or(f)))
    })
}

/// PowerShell writes errors to a redirected stderr as CLIXML: keep their text and drop progress records.
pub fn from_clixml(text: &str) -> String {
    static OBJS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<Objs [^>]*>(.*?)</Objs>").unwrap());
    static ERROR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?s)<S S="Error">(.*?)</S>"#).unwrap());
    static ESCAPE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"_x([0-9A-F]{4})_").unwrap());
    static ENTITY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"&(lt|gt|quot|apos|amp);").unwrap());
    let text = text.replace("#< CLIXML\r\n", "").replace("#< CLIXML\n", "");
    OBJS.replace_all(&text, |body: &regex::Captures| {
        let errors: String = ERROR
            .captures_iter(&body[1])
            .map(|m| {
                ESCAPE
                    .replace_all(&m[1], |hex: &regex::Captures| {
                        let unit = u32::from_str_radix(&hex[1], 16).unwrap_or(0xFFFD);
                        char::from_u32(unit).unwrap_or('\u{FFFD}').to_string()
                    })
                    .into_owned()
            })
            .collect();
        let decode = |e: &regex::Captures| match &e[1] {
            "lt" => "<",
            "gt" => ">",
            "quot" => "\"",
            "apos" => "'",
            _ => "&",
        };
        ENTITY.replace_all(&errors, decode).into_owned()
    })
    .into_owned()
}

/// Stops a command and everything it started: PowerShell's own children die with it only through taskkill's tree kill.
fn kill_tree(child: &mut tokio::process::Child) {
    #[cfg(windows)]
    if let Some(pid) = child.id() {
        let mut kill = std::process::Command::new("taskkill");
        kill.args(["/pid", &pid.to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        std::os::windows::process::CommandExt::creation_flags(&mut kill, NO_WINDOW);
        let _ = kill.status();
        return;
    }
    let _ = child.start_kill();
}

/// Reads a pipe into the one text both pipes share, so output lands in the order it arrives, as a terminal shows it.
async fn drain(mut pipe: impl AsyncRead + Unpin, out: Arc<Mutex<Vec<u8>>>) {
    let mut chunk = [0u8; 8192];
    while let Ok(n @ 1..) = pipe.read(&mut chunk).await {
        let mut out = out.lock().unwrap();
        out.extend_from_slice(&chunk[..n]);
        let extra = out.len().saturating_sub(MAX_CHARS * 4);
        out.drain(..extra);
    }
}

async fn run_shell(cwd: &Path, command: &str, seconds: Option<f64>) -> String {
    #[cfg(windows)]
    let mut cmd = {
        // Encoded, so quotes in the command reach PowerShell as written.
        let script = format!(
            "try{{[Console]::OutputEncoding=[Text.Encoding]::UTF8}}catch{{}};$ProgressPreference='SilentlyContinue';{command}"
        );
        let units: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let mut cmd = tokio::process::Command::new("powershell.exe");
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-EncodedCommand",
            &STANDARD.encode(units),
        ]);
        cmd.creation_flags(NO_WINDOW);
        cmd
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut cmd = tokio::process::Command::new("sh");
        cmd.args(["-c", command]);
        cmd
    };
    cmd.current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(err) => return format!("could not run the command: {err}"),
    };
    let out = Arc::new(Mutex::new(Vec::new()));
    let (stdout, stderr) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let mut timed_out = false;
    let status = {
        let mut wait = std::pin::pin!(async {
            let limit = async {
                match seconds {
                    Some(s) => tokio::time::sleep(std::time::Duration::from_secs_f64(s)).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                status = child.wait() => status,
                () = limit => {
                    timed_out = true;
                    kill_tree(&mut child);
                    child.wait().await
                }
            }
        });
        let mut drained =
            std::pin::pin!(async { tokio::join!(drain(stdout, out.clone()), drain(stderr, out.clone())) });
        tokio::select! {
            _ = &mut drained => wait.await,
            status = &mut wait => {
                // A process the command left running (a dev server) holds the pipes open: the tool does not wait for that one.
                let _ = tokio::time::timeout(LAST_OUTPUT, drained).await;
                status
            }
        }
    };
    let code = status.ok().and_then(|s| s.code()).unwrap_or(0);
    let text = String::from_utf8_lossy(&out.lock().unwrap()).into_owned();
    let text = if cfg!(windows) { from_clixml(&text) } else { text };
    let status = if timed_out {
        format!("[stopped after {}s]", seconds.unwrap_or_default())
    } else if code != 0 {
        format!("[exit code {code}]")
    } else {
        String::new()
    };
    let body = tail(text.trim_end_matches(js::is_space));
    [
        if body.is_empty() {
            "(no output)".to_owned()
        } else {
            body
        },
        status,
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tmp() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    fn toolbox(cwd: &Path, permission: Permission) -> Toolbox {
        Toolbox::new(cwd, permission, &["npm test".to_owned()]).unwrap()
    }

    async fn text(t: &Toolbox, name: &str, args: Value) -> String {
        match t.run(name, &args).await {
            Ok(Output::Text(s)) => s,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_edit_level_runs_only_plain_commands_that_start_with_an_allowed_prefix() {
        let allow = ["npm test".to_owned(), "git status".to_owned()];
        for ok in ["npm test", "npm test -- --watch", "git status -s"] {
            assert!(allowed_command(ok, &allow), "{ok}");
        }
        for no in [
            "npm testing",
            "rm -rf x",
            "npm test; rm x",
            "npm test | tee x",
            "npm test > x",
            "git status\nrm x",
            "npm test $(rm x)",
        ] {
            assert!(!allowed_command(no, &allow), "{no}");
        }
    }

    #[test]
    fn file_tools_stay_in_the_workspace_folder_below_full_permission() {
        let dir = tmp();
        let cwd = dir.path();
        let real = dunce::canonicalize(cwd).unwrap();
        assert_eq!(path_in(cwd, "a/b.txt", false).unwrap(), real.join("a").join("b.txt"));
        assert!(
            path_in(cwd, "../x.txt", false)
                .unwrap_err()
                .contains("outside the workspace")
        );
        let elsewhere = std::env::temp_dir().join("elsewhere.txt");
        assert!(
            path_in(cwd, &elsewhere.to_string_lossy(), false)
                .unwrap_err()
                .contains("outside the workspace")
        );
        assert_eq!(
            path_in(cwd, "../x.txt", true).unwrap(),
            normalize(&cwd.join("../x.txt"))
        );
        assert_eq!(path_in(cwd, "", false).unwrap_err(), "path is required");
    }

    #[test]
    fn a_link_that_leads_out_is_refused() {
        let (dir, outside) = (tmp(), tmp());
        std::fs::write(outside.path().join("secret.txt"), "x").unwrap();
        let link = dir.path().join("out");
        // A junction needs no privilege on Windows, a symlink does; either leads out the same way.
        #[cfg(windows)]
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(outside.path())
            .stdout(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        #[cfg(not(windows))]
        let made = std::os::unix::fs::symlink(outside.path(), &link).is_ok();
        if !made {
            eprintln!("no junction or symlink here: skipped");
            return;
        }
        assert!(
            path_in(dir.path(), "out/secret.txt", false)
                .unwrap_err()
                .contains("outside the workspace")
        );
        assert!(
            path_in(dir.path(), "out/new.txt", false)
                .unwrap_err()
                .contains("outside the workspace")
        );
    }

    /// Git lists what is behind a link as files of the repository.
    #[tokio::test]
    async fn grep_reads_nothing_behind_a_link_that_leads_out() {
        let (dir, outside) = (tmp(), tmp());
        std::fs::write(outside.path().join("secret.txt"), "the secret\n").unwrap();
        std::fs::write(dir.path().join("mine.txt"), "no secret here\n").unwrap();
        let run = |program: &str, args: &[&std::ffi::OsStr]| {
            let mut cmd = std::process::Command::new(program);
            cmd.args(args).current_dir(dir.path()).stdout(Stdio::null());
            #[cfg(windows)]
            std::os::windows::process::CommandExt::creation_flags(&mut cmd, NO_WINDOW);
            assert!(cmd.status().unwrap().success(), "{program}");
        };
        run("git", &["init".as_ref(), "-q".as_ref()]);
        let link = dir.path().join("out");
        #[cfg(windows)]
        run(
            "cmd",
            &[
                "/C".as_ref(),
                "mklink".as_ref(),
                "/J".as_ref(),
                link.as_ref(),
                outside.path().as_ref(),
            ],
        );
        #[cfg(not(windows))]
        std::os::unix::fs::symlink(outside.path(), &link).unwrap();
        // A symlink to a file needs a privilege on Windows: tried where it can be made.
        #[cfg(windows)]
        let _ = std::os::windows::fs::symlink_file(outside.path().join("secret.txt"), dir.path().join("file.txt"));
        #[cfg(not(windows))]
        std::os::unix::fs::symlink(outside.path().join("secret.txt"), dir.path().join("file.txt")).unwrap();
        let t = toolbox(dir.path(), Permission::Edit);
        assert_eq!(
            text(&t, "grep", json!({ "pattern": "secret" })).await,
            "mine.txt:1: no secret here"
        );
    }

    #[test]
    fn each_permission_level_gets_its_own_tools() {
        let dir = tmp();
        let names = |p, allow: &[&str]| {
            let allow: Vec<String> = allow.iter().map(|s| (*s).to_owned()).collect();
            Toolbox::new(dir.path(), p, &allow)
                .unwrap()
                .tools
                .iter()
                .map(|t| t.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(names(Permission::Read, &[]), ["read", "grep", "find", "ls"]);
        // Read only gets a shell for commands that only read, such as fgraph find.
        assert_eq!(
            names(Permission::Read, &["fgraph find"]),
            ["read", "grep", "find", "ls", "shell"]
        );
        assert_eq!(
            names(Permission::Edit, &[]),
            ["read", "write", "edit", "grep", "find", "ls"]
        );
        assert_eq!(
            names(Permission::Edit, &["npm test"]),
            ["read", "write", "edit", "shell", "grep", "find", "ls"]
        );
        assert_eq!(
            names(Permission::Full, &[]),
            ["read", "write", "edit", "shell", "grep", "find", "ls"]
        );
    }

    #[tokio::test]
    async fn edit_matches_on_lf_endings_and_keeps_a_crlf_file_crlf() {
        let dir = tmp();
        std::fs::write(dir.path().join("f.txt"), "a\r\nb\r\nc\r\nb2\r\n").unwrap();
        let t = toolbox(dir.path(), Permission::Edit);
        let edit = |edits: Value| json!({ "path": "f.txt", "edits": edits });
        let done = text(
            &t,
            "edit",
            edit(json!([{ "oldText": "b\nc", "newText": "B\nC" }, { "oldText": "a", "newText": "A" }])),
        )
        .await;
        assert_eq!(done, "edited f.txt: 2 changes");
        assert_eq!(
            std::fs::read_to_string(dir.path().join("f.txt")).unwrap(),
            "A\r\nB\r\nC\r\nb2\r\n"
        );
        let fail = |edits: Value| async { t.run("edit", &edit(edits)).await.unwrap_err() };
        assert!(
            fail(json!([{ "oldText": "\n", "newText": "x" }]))
                .await
                .contains("more than once")
        );
        assert!(
            fail(json!([{ "oldText": "A\nB", "newText": "x" }, { "oldText": "B\nC", "newText": "y" }]))
                .await
                .contains("overlap")
        );
        assert!(
            fail(json!([{ "oldText": "zzz", "newText": "x" }]))
                .await
                .contains("not in f.txt")
        );
        assert_eq!(fail(json!([])).await, "edits must list at least one {oldText, newText}");
    }

    #[tokio::test]
    async fn only_full_permission_changes_a_file_in_git() {
        let dir = tmp();
        let hook = dir.path().join(".git").join("hooks").join("pre-commit");
        std::fs::create_dir_all(dir.path().join(".git")).unwrap();
        for path in [".git/hooks/pre-commit", "a/../.GIT/hooks/pre-commit"] {
            let args = json!({ "path": path, "content": "x" });
            let t = toolbox(dir.path(), Permission::Edit);
            let err = t.run("write", &args).await.unwrap_err();
            assert!(err.contains("is in .git"), "{err}");
        }
        assert!(!hook.exists());
        let args = json!({ "path": ".git/hooks/pre-commit", "content": "x" });
        toolbox(dir.path(), Permission::Full).run("write", &args).await.unwrap();
        assert!(hook.exists());
        let args = json!({ "path": ".git/hooks/pre-commit", "edits": [{ "oldText": "x", "newText": "y" }] });
        let err = toolbox(dir.path(), Permission::Edit)
            .run("edit", &args)
            .await
            .unwrap_err();
        assert!(err.contains("is in .git"), "{err}");
    }

    #[tokio::test]
    async fn edit_leaves_a_file_that_is_not_utf8_as_it_is() {
        let dir = tmp();
        // "caf\xe9" in Windows-1252: read as text, its last letter is a replacement character.
        let old = b"caf\xe9\nprice\n";
        std::fs::write(dir.path().join("old.txt"), old).unwrap();
        let t = toolbox(dir.path(), Permission::Edit);
        let args = json!({ "path": "old.txt", "edits": [{ "oldText": "price", "newText": "cost" }] });
        let err = t.run("edit", &args).await.unwrap_err();
        assert!(err.contains("not UTF-8"), "{err}");
        assert_eq!(std::fs::read(dir.path().join("old.txt")).unwrap(), old);
    }

    #[tokio::test]
    async fn edit_changes_no_line_ending_outside_the_text_it_replaces() {
        let dir = tmp();
        std::fs::write(dir.path().join("mixed.txt"), "one\r\ntwo\nthree\r\nfour\n").unwrap();
        let t = toolbox(dir.path(), Permission::Edit);
        let args = json!({ "path": "mixed.txt", "edits": [{ "oldText": "two\nthree\n", "newText": "2\n3\n" }] });
        text(&t, "edit", args).await;
        assert_eq!(
            std::fs::read_to_string(dir.path().join("mixed.txt")).unwrap(),
            "one\r\n2\r\n3\r\nfour\n"
        );
    }

    #[tokio::test]
    async fn read_grep_find_and_ls_work_on_a_folder_that_is_not_a_git_repo() {
        let dir = tmp();
        let t = toolbox(dir.path(), Permission::Edit);
        text(
            &t,
            "write",
            json!({ "path": "src/a.ts", "content": "one\ntwo\nthree\n" }),
        )
        .await;
        text(&t, "write", json!({ "path": "src/b.md", "content": "two words\n" })).await;
        assert_eq!(
            text(&t, "read", json!({ "path": "src/a.ts", "offset": 2, "limit": 1 })).await,
            "two\n\n[lines 2-2 of 4; offset=3 reads on]"
        );
        assert_eq!(
            text(&t, "grep", json!({ "pattern": "two", "glob": "*.ts" })).await,
            "src/a.ts:2: two"
        );
        let args = json!({ "pattern": "TWO", "ignoreCase": true, "path": "src/b.md" });
        assert_eq!(text(&t, "grep", args).await, "src/b.md:1: two words");
        assert_eq!(text(&t, "find", json!({ "pattern": "*.md" })).await, "src/b.md");
        assert_eq!(text(&t, "find", json!({ "pattern": "src/**/*.ts" })).await, "src/a.ts");
        assert_eq!(text(&t, "ls", json!({ "path": "." })).await, "src/");
        assert_eq!(
            text(&t, "grep", json!({ "pattern": "t", "context": 1, "path": "src/a.ts" }))
                .await
                .lines()
                .count(),
            4
        );
    }

    #[tokio::test]
    async fn read_shows_an_image_and_tells_a_binary_file_from_text() {
        let dir = tmp();
        let t = toolbox(dir.path(), Permission::Read);
        let png = [
            0x89, b'P', b'N', b'G', 13, 10, 26, 10, 0, 0, 0, 13, b'I', b'H', b'D', b'R',
        ];
        std::fs::write(dir.path().join("a.PNG"), png).unwrap();
        std::fs::write(dir.path().join("b.bin"), [1u8, 0, 2]).unwrap();
        let Ok(Output::Image { text: note, url }) = t.run("read", &json!({ "path": "a.PNG" })).await else {
            panic!()
        };
        assert_eq!(note, "a.PNG: image, 1 KB, shown below");
        assert_eq!(url, format!("data:image/png;base64,{}", STANDARD.encode(png)));
        assert_eq!(
            text(&t, "read", json!({ "path": "b.bin" })).await,
            "b.bin is a binary file of 3 bytes"
        );
        let err = t.run("read", &json!({ "path": "a.txt" })).await.unwrap_err();
        assert!(err.starts_with("ENOENT: no such file or directory, open '"), "{err}");
        let err = t.run("read", &json!({ "path": "." })).await.unwrap_err();
        assert_eq!(err, "EISDIR: illegal operation on a directory, read");
    }

    #[tokio::test]
    async fn the_shell_runs_allowed_commands_and_reports_exit_codes_and_timeouts() {
        let dir = tmp();
        let allow = vec![
            "echo".to_owned(),
            "exit".to_owned(),
            "sleep".to_owned(),
            "Start-Sleep".to_owned(),
        ];
        let t = Toolbox::new(dir.path(), Permission::Edit, &allow).unwrap();
        assert_eq!(text(&t, "shell", json!({ "command": "echo hi" })).await, "hi");
        let code = text(&t, "shell", json!({ "command": "exit 3" })).await;
        assert_eq!(code, "(no output)\n[exit code 3]");
        let sleep = if cfg!(windows) { "Start-Sleep 20" } else { "sleep 20" };
        let timed = text(&t, "shell", json!({ "command": sleep, "timeout": 1 })).await;
        assert_eq!(timed, "(no output)\n[stopped after 1s]");
        let refused = t
            .run("shell", &json!({ "command": "echo hi; echo there" }))
            .await
            .unwrap_err();
        assert!(
            refused.starts_with("not allowed: commands must start with one of echo, exit"),
            "{refused}"
        );
    }

    #[test]
    fn a_process_a_command_leaves_running_does_not_hold_the_tool() {
        let dir = tmp();
        let t = toolbox(dir.path(), Permission::Full);
        let leave = if cfg!(windows) {
            "Start-Process -NoNewWindow ping '-n 30 127.0.0.1'; 'started'"
        } else {
            "sleep 30 & echo started"
        };
        let start = std::time::Instant::now();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let out = rt.block_on(text(&t, "shell", json!({ "command": leave })));
        // Its drop would wait for the read that process still holds up.
        rt.shutdown_background();
        assert!(out.contains("started"), "{out}");
        assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
    }

    #[test]
    fn powershells_clixml_errors_read_as_their_text_without_progress_records() {
        let raw = "out\r\n#< CLIXML\r\n<Objs Version=\"1.1.0.1\" xmlns=\"x\"><Obj S=\"progress\" RefId=\"0\"><TN RefId=\"0\"><T>A</T></TN></Obj>\
            <S S=\"Error\">bad &amp; &lt;worse&gt;_x000D__x000A_</S><S S=\"Error\">    + CategoryInfo : x_x000D__x000A_</S></Objs>";
        assert_eq!(from_clixml(raw), "out\r\nbad & <worse>\r\n    + CategoryInfo : x\r\n");
        assert_eq!(from_clixml("plain\n"), "plain\n");
    }

    /// The seed tree and calls of `desktop/tools/api-goldens.ts`, with what the TypeScript tools answered.
    #[tokio::test]
    async fn the_tools_answer_as_the_typescript_ones_did() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/golden/api-tools.json");
        let golden: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let tmp = tmp();
        let work = tmp.path().join("work");
        let put = |file: &str, bytes: &[u8]| {
            std::fs::create_dir_all(work.join(file).parent().unwrap()).unwrap();
            std::fs::write(work.join(file), bytes).unwrap();
        };
        for (file, text) in golden["files"].as_object().unwrap() {
            put(file, text.as_str().unwrap().as_bytes());
        }
        for dir in golden["dirs"].as_array().unwrap() {
            std::fs::create_dir_all(work.join(dir.as_str().unwrap())).unwrap();
        }
        for (file, b64) in golden["binary"].as_object().unwrap() {
            put(file, &STANDARD.decode(b64.as_str().unwrap()).unwrap());
        }
        std::fs::write(tmp.path().join("outside.txt"), "outside\n").unwrap();
        let (work, around) = (
            dunce::canonicalize(&work).unwrap(),
            dunce::canonicalize(tmp.path()).unwrap(),
        );
        let generic = |s: &str| {
            let (w, t) = (slash(&work), slash(&around));
            s.replace('\\', "/").replace(&w, "<root>").replace(&t, "<tmp>")
        };
        let mut wrong = Vec::new();
        let calls = golden["calls"].as_array().unwrap();
        for call in calls {
            let permission = serde_json::from_value(call["permission"].clone()).unwrap_or(Permission::Edit);
            let toolbox = Toolbox::new(&work, permission, &[]).unwrap();
            let out = match toolbox.run(call["tool"].as_str().unwrap(), &call["args"]).await {
                Ok(Output::Text(text)) => json!({ "text": generic(&text) }),
                Ok(Output::Image { text, url }) => json!({ "text": generic(&text), "image": url }),
                Err(error) => json!({ "error": generic(&error) }),
            };
            if out != call["out"] {
                let (tool, args) = (&call["tool"], &call["args"]);
                wrong.push(format!("{tool} {args}\n  ts  : {}\n  rust: {out}", call["out"]));
            }
        }
        assert!(
            wrong.is_empty(),
            "{} of {} differ:\n{}",
            wrong.len(),
            calls.len(),
            wrong.join("\n")
        );
    }

    #[test]
    fn long_output_keeps_its_end() {
        let many = (1..=2500).map(|n| n.to_string()).collect::<Vec<_>>().join("\n");
        let kept = tail(&many);
        assert!(kept.starts_with("[earlier output left out: "), "{kept}");
        assert!(kept.ends_with("\n2500") && kept.contains("\n501\n"));
        assert_eq!(tail("short"), "short");
    }
}

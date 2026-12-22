//! The language-server client behind the editor's completion: one server per workspace folder and kind of file, kept
//! warm between requests and stopped after ten idle minutes.

use crate::collate::compare;
use crate::exec::{command, kill};
use crate::files::{real, within};
use fstack_core::{Suggestion, Suggestions};
use regex::Regex;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, Once};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::ChildStdin;
use tokio::sync::{Notify, oneshot, watch};

/// A program the user installed, found on the PATH, with its arguments.
struct Installed(&'static str, &'static [&'static str]);

/// A language server, and the language id LSP gives each file extension it answers for.
pub struct LanguageServer {
    pub name: &'static str,
    start: Installed,
    pub languages: &'static [(&'static str, &'static str)],
}

pub static SERVERS: [LanguageServer; 13] = [
    LanguageServer {
        name: "typescript",
        // TypeScript 7's compiler is a language server too; an older one has no --lsp and ends at once.
        start: Installed("tsc", &["--lsp", "--stdio"]),
        languages: &[
            ("ts", "typescript"),
            ("mts", "typescript"),
            ("cts", "typescript"),
            ("tsx", "typescriptreact"),
            ("js", "javascript"),
            ("mjs", "javascript"),
            ("cjs", "javascript"),
            ("jsx", "javascriptreact"),
        ],
    },
    LanguageServer {
        name: "pyright",
        start: Installed("pyright-langserver", &["--stdio"]),
        languages: &[("py", "python"), ("pyi", "python")],
    },
    LanguageServer {
        name: "rust-analyzer",
        start: Installed("rust-analyzer", &[]),
        languages: &[("rs", "rust")],
    },
    LanguageServer {
        name: "gopls",
        start: Installed("gopls", &[]),
        languages: &[("go", "go")],
    },
    LanguageServer {
        name: "clangd",
        start: Installed("clangd", &[]),
        languages: &[
            ("c", "c"),
            ("h", "c"),
            ("cc", "cpp"),
            ("cpp", "cpp"),
            ("cxx", "cpp"),
            ("hh", "cpp"),
            ("hpp", "cpp"),
            ("hxx", "cpp"),
        ],
    },
    LanguageServer {
        name: "jdtls",
        start: Installed("jdtls", &[]),
        languages: &[("java", "java")],
    },
    LanguageServer {
        name: "csharp-ls",
        start: Installed("csharp-ls", &[]),
        languages: &[("cs", "csharp")],
    },
    LanguageServer {
        name: "kotlin",
        start: Installed("kotlin-language-server", &[]),
        languages: &[("kt", "kotlin"), ("kts", "kotlin")],
    },
    LanguageServer {
        name: "sourcekit-lsp",
        start: Installed("sourcekit-lsp", &[]),
        languages: &[("swift", "swift")],
    },
    LanguageServer {
        name: "dart",
        start: Installed("dart", &["language-server"]),
        languages: &[("dart", "dart")],
    },
    LanguageServer {
        name: "lua",
        start: Installed("lua-language-server", &[]),
        languages: &[("lua", "lua")],
    },
    LanguageServer {
        name: "intelephense",
        start: Installed("intelephense", &["--stdio"]),
        languages: &[("php", "php")],
    },
    LanguageServer {
        name: "solargraph",
        start: Installed("solargraph", &["stdio"]),
        languages: &[("rb", "ruby")],
    },
];

impl LanguageServer {
    /// The command line, or None when it is not installed.
    pub fn command(&self) -> Option<Vec<String>> {
        let Installed(bin, rest) = self.start;
        let program = which::which(bin).ok()?.to_string_lossy().into_owned();
        Some(
            std::iter::once(program)
                .chain(rest.iter().map(|a| (*a).to_owned()))
                .collect(),
        )
    }

    fn language(&self, ext: &str) -> Option<&'static str> {
        self.languages.iter().find(|(e, _)| *e == ext).map(|(_, l)| *l)
    }
}

static CONTENT_LENGTH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)content-length: *([0-9]+)").unwrap());

/// Takes the messages a server wrote off the front of `buf`, each after a `Content-Length` header; what is left over
/// (a message cut off) stays for the next read.
pub fn read_messages(buf: &mut Vec<u8>) -> Vec<Value> {
    let mut out = Vec::new();
    while let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
        let start = end + 4;
        let header = String::from_utf8_lossy(&buf[..end]).into_owned();
        let Some(length) = CONTENT_LENGTH
            .captures(&header)
            .and_then(|c| c[1].parse::<usize>().ok())
        else {
            buf.drain(..start);
            continue;
        };
        if buf.len() < start + length {
            break;
        }
        // A message that is not JSON is dropped; the ones after it still arrive.
        if let Ok(m) = serde_json::from_str(&String::from_utf8_lossy(&buf[start..start + length])) {
            out.push(m);
        }
        buf.drain(..start + length);
    }
    out
}

static PLACEHOLDER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\$\{[0-9]+:([^${}]*)\}").unwrap());
static CHOICE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\$\{[0-9]+\|([^,|]*)[^}]*\}").unwrap());
static STOP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\$\{[0-9]+\}|\$[0-9]+").unwrap());
static ESCAPE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\\([$}\\])").unwrap());

/// A snippet as plain text: placeholders keep their text, tab stops and choices beyond the first go.
pub fn plain(snippet: &str) -> String {
    let mut s = snippet.to_owned();
    loop {
        let was = s.clone();
        s = CHOICE
            .replace_all(&PLACEHOLDER.replace_all(&s, "$1"), "$1")
            .into_owned();
        if was == s {
            break;
        }
    }
    ESCAPE.replace_all(&STOP.replace_all(&s, ""), "$1").into_owned()
}

fn word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '$'
}

/// The first `units` UTF-16 units of `s`: the editor counts columns the way LSP does.
fn utf16_prefix(s: &str, units: usize) -> &str {
    let mut n = 0;
    for (i, c) in s.char_indices() {
        if n >= units {
            return &s[..i];
        }
        n += c.len_utf16();
    }
    s
}

fn js_string(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_owned)
}

/// The part of a server's completion the editor uses: what goes on from the word before the caret, best first.
pub fn to_suggestions(result: &Value, line_text: &str, character: usize) -> Suggestions {
    let before = utf16_prefix(line_text, character);
    let head = before.trim_end_matches(word_char);
    let (prefix, from) = (&before[head.len()..], head.encode_utf16().count() as u64);
    let low = prefix.to_lowercase();
    let list = result
        .as_array()
        .or_else(|| result.get("items").and_then(Value::as_array));
    let key = |it: &Value| {
        let text = it
            .get("filterText")
            .filter(|f| !f.is_null())
            .or_else(|| it.get("label"))
            .map(js_string)
            .unwrap_or_default();
        text.trim_start_matches(|c| !word_char(c)).to_owned()
    };
    let sort_text = |it: &Value| {
        js_string(
            it.get("sortText")
                .filter(|f| !f.is_null())
                .or_else(|| it.get("label"))
                .unwrap_or(&Value::Null),
        )
    };
    let mut picked: Vec<(&Value, String)> = list
        .into_iter()
        .flatten()
        .filter(|it| it.get("label").is_some_and(Value::is_string))
        .map(|it| (it, key(it)))
        .filter(|(_, k)| k.to_lowercase().starts_with(&low))
        .collect();
    let label = |it: &Value| it["label"].as_str().unwrap_or("").to_owned();
    picked.sort_by(|(a, ka), (b, kb)| {
        (!ka.starts_with(prefix))
            .cmp(&!kb.starts_with(prefix))
            .then_with(|| compare(&sort_text(a), &sort_text(b)))
            .then_with(|| compare(&label(a), &label(b)))
    });
    let items = picked
        .iter()
        .take(200)
        .map(|(it, _)| {
            let edit = it.get("textEdit");
            let range = edit.and_then(|e| e.get("range").filter(|r| !r.is_null()).or_else(|| e.get("replace")));
            let text = edit
                .and_then(|e| e.get("newText"))
                .or_else(|| it.get("insertText"))
                .and_then(Value::as_str)
                .map_or_else(|| label(it), str::to_owned);
            let detail = it
                .pointer("/labelDetails/description")
                .filter(|d| !d.is_null())
                .or_else(|| it.get("detail"));
            // An edit that starts before the word, such as `.` becoming `?.` or `->`, replaces from there.
            let start = range.and_then(|r| {
                Some((
                    r.pointer("/start/line")?.as_u64()?,
                    r.pointer("/start/character")?.as_u64()?,
                    r.pointer("/end/line")?.as_u64()?,
                ))
            });
            Suggestion {
                label: label(it),
                insert: if it["insertTextFormat"] == 2 {
                    plain(&text)
                } else {
                    text
                },
                kind: it
                    .get("kind")
                    .and_then(Value::as_u64)
                    .and_then(|k| u32::try_from(k).ok()),
                detail: detail
                    .and_then(Value::as_str)
                    .filter(|d| !d.is_empty())
                    .map(|d| d.split('\n').next().unwrap_or("").chars().take(200).collect()),
                from: start
                    .filter(|(line, col, end)| line == end && *col < from)
                    .and_then(|(_, col, _)| u32::try_from(col).ok()),
            }
        })
        .collect::<Vec<_>>();
    let incomplete = result.get("isIncomplete").and_then(Value::as_bool) == Some(true) || picked.len() > items.len();
    Suggestions { items, incomplete }
}

type Reply = Result<Value, String>;

/// One language server running for one folder, kept warm between requests.
struct Connection {
    stdin: tokio::sync::Mutex<ChildStdin>,
    next: AtomicI64,
    pending: Mutex<HashMap<i64, oneshot::Sender<Reply>>>,
    docs: Mutex<HashMap<String, (i64, String)>>,
    used: Mutex<Instant>,
    /// None while it starts, then whether `initialize` went through.
    ready: watch::Receiver<Option<bool>>,
    exited: watch::Receiver<bool>,
    kill: Notify,
}

impl Connection {
    /// Starts the server. `on_exit` runs once it has stopped.
    fn start(command: &[String], root: &Path, on_exit: impl FnOnce() + Send + 'static) -> std::io::Result<Arc<Self>> {
        let mut child = command_in(command, root).spawn()?;
        let (stdin, mut stdout) = (child.stdin.take().expect("piped"), child.stdout.take().expect("piped"));
        let (ready_tx, ready) = watch::channel(None);
        let (exited_tx, exited) = watch::channel(false);
        let conn = Arc::new(Connection {
            stdin: tokio::sync::Mutex::new(stdin),
            next: AtomicI64::new(1),
            pending: Mutex::default(),
            docs: Mutex::default(),
            used: Mutex::new(Instant::now()),
            ready,
            exited,
            kill: Notify::new(),
        });
        let reader = conn.clone();
        tokio::spawn(async move {
            let (mut buf, mut chunk) = (Vec::new(), vec![0; 1 << 16]);
            while let Ok(n @ 1..) = stdout.read(&mut chunk).await {
                buf.extend_from_slice(&chunk[..n]);
                for m in read_messages(&mut buf) {
                    reader.dispatch(m).await;
                }
            }
        });
        let waiter = conn.clone();
        tokio::spawn(async move {
            tokio::select! {
                _ = child.wait() => {}
                _ = waiter.kill.notified() => {
                    // One installed with npm is a .cmd that starts node: ending the .cmd alone leaves the server running.
                    if let Some(pid) = child.id() {
                        kill(pid).await;
                    }
                    let _ = child.kill().await;
                }
            }
            let _ = exited_tx.send(true);
            for (_, p) in waiter.pending.lock().unwrap().drain() {
                let _ = p.send(Err("the language server stopped".into()));
            }
            on_exit();
        });
        let init = conn.clone();
        let root = root.to_owned();
        tokio::spawn(async move {
            let ok = init.initialize(&root).await.is_ok();
            // A server that never gets ready is stopped, so the next request starts it again.
            if !ok {
                init.kill.notify_one();
            }
            let _ = ready_tx.send(Some(ok));
        });
        Ok(conn)
    }

    async fn initialize(&self, root: &Path) -> Result<(), String> {
        let uri = file_uri(root).ok_or("no uri")?;
        let name = root
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let kinds: Vec<u32> = (1..=25).collect();
        let params = json!({
            "processId": std::process::id(),
            "rootUri": uri,
            "workspaceFolders": [{ "uri": uri, "name": name }],
            "capabilities": {
                "general": { "positionEncodings": ["utf-16"] },
                "textDocument": {
                    "synchronization": { "dynamicRegistration": false },
                    "completion": {
                        "completionItem": { "snippetSupport": false, "labelDetailsSupport": true },
                        "completionItemKind": { "valueSet": kinds },
                        "contextSupport": true,
                    },
                },
                "workspace": { "configuration": true, "workspaceFolders": true },
            },
        });
        self.request("initialize", params, 120_000).await?;
        self.notify("initialized", json!({})).await;
        Ok(())
    }

    async fn dispatch(&self, m: Value) {
        match (m.get("method"), m.get("id")) {
            // The few things servers ask of the editor: settings (none, so their defaults), and leave to show progress.
            (Some(method), Some(id)) => {
                let result = if *method == "workspace/configuration" {
                    let items = m.pointer("/params/items").and_then(Value::as_array).map_or(0, Vec::len);
                    Value::Array(vec![Value::Null; items])
                } else {
                    Value::Null
                };
                self.send(&json!({ "jsonrpc": "2.0", "id": id, "result": result }))
                    .await;
            }
            (None, Some(id)) => {
                let Some(p) = id.as_i64().and_then(|id| self.pending.lock().unwrap().remove(&id)) else {
                    return;
                };
                let _ = p.send(match m.pointer("/error/message") {
                    Some(e) => Err(js_string(e)),
                    None => Ok(m.get("result").cloned().unwrap_or(Value::Null)),
                });
            }
            _ => {}
        }
    }

    async fn send(&self, message: &Value) {
        let body = message.to_string();
        let frame = format!("Content-Length: {}\r\n\r\n{body}", body.len());
        let mut stdin = self.stdin.lock().await;
        // It stopped: the exit handler answers what is pending.
        let _ = stdin.write_all(frame.as_bytes()).await;
        let _ = stdin.flush().await;
    }

    async fn notify(&self, method: &str, params: Value) {
        self.send(&json!({ "jsonrpc": "2.0", "method": method, "params": params }))
            .await;
    }

    async fn request(&self, method: &str, params: Value, ms: u64) -> Reply {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
            .await;
        match tokio::time::timeout(Duration::from_millis(ms), rx).await {
            Ok(reply) => reply.unwrap_or_else(|_| Err("the language server stopped".into())),
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                self.notify("$/cancelRequest", json!({ "id": id })).await;
                Err(format!("{method} took over {ms} ms"))
            }
        }
    }

    /// Gives the server the editor's text of a file, which may not be saved yet.
    async fn sync(&self, uri: &str, language: &str, text: &str) {
        let message = {
            let mut docs = self.docs.lock().unwrap();
            match docs.get_mut(uri) {
                None => {
                    docs.insert(uri.to_owned(), (1, text.to_owned()));
                    Some((
                        "textDocument/didOpen",
                        json!({ "textDocument": { "uri": uri, "languageId": language, "version": 1, "text": text } }),
                    ))
                }
                Some((version, old)) if old != text => {
                    *version += 1;
                    *old = text.to_owned();
                    Some((
                        "textDocument/didChange",
                        json!({ "textDocument": { "uri": uri, "version": *version }, "contentChanges": [{ "text": text }] }),
                    ))
                }
                Some(_) => None,
            }
        };
        if let Some((method, params)) = message {
            self.notify(method, params).await;
        }
    }

    async fn wait_ready(&self) -> Result<(), String> {
        let mut ready = self.ready.clone();
        match ready.wait_for(Option::is_some).await.map(|r| *r) {
            Ok(Some(true)) => Ok(()),
            _ => Err("the language server did not start".into()),
        }
    }

    fn running(&self) -> bool {
        !*self.exited.borrow()
    }
}

fn command_in(argv: &[String], root: &Path) -> tokio::process::Command {
    let mut c = command(&argv[0]);
    c.args(&argv[1..])
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    c
}

fn file_uri(p: &Path) -> Option<String> {
    url::Url::from_file_path(p).ok().map(String::from)
}

const IDLE: Duration = Duration::from_secs(600);

/// A server per kind of server and folder; None where it is not installed or would not start.
static RUNNING: LazyLock<Mutex<HashMap<String, Option<Arc<Connection>>>>> = LazyLock::new(Mutex::default);
static SWEEPER: Once = Once::new();

/// The folder's server for a kind of file, started the first time; None when none is installed or it will not start.
fn connect(server: &LanguageServer, root: PathBuf) -> Option<Arc<Connection>> {
    let key = format!("{}\0{}", server.name, root.display());
    // Held while starting, so a server that stops at once is forgotten only after it was remembered.
    let mut running = RUNNING.lock().unwrap();
    if let Some(conn) = running.get(&key) {
        return conn.clone();
    }
    let forget = key.clone();
    // It cannot be spawned: asked again only after fstack restarts.
    let conn = server
        .command()
        .and_then(|cmd| Connection::start(&cmd, &root, move || drop(RUNNING.lock().unwrap().remove(&forget))).ok());
    running.insert(key, conn.clone());
    SWEEPER.call_once(|| {
        tokio::spawn(async {
            let mut tick = tokio::time::interval(Duration::from_secs(60));
            loop {
                tick.tick().await;
                for c in RUNNING.lock().unwrap().values().flatten() {
                    if c.used.lock().unwrap().elapsed() > IDLE {
                        c.kill.notify_one();
                    }
                }
            }
        });
    });
    conn
}

/// Stops every language server and waits for them; on Windows each holds its folder open. Call it when the app quits.
pub async fn stop_servers() {
    stop_where(|_| true).await;
}

/// Stops the servers of one folder only, for whoever is done with that folder while others still complete in theirs.
pub async fn stop_servers_in(root: &Path) {
    let Ok(root) = real(root) else { return };
    let tail = format!("\0{}", root.display());
    stop_where(|key| key.ends_with(&tail)).await;
}

async fn stop_where(chosen: impl Fn(&str) -> bool) {
    let all: Vec<Arc<Connection>> = RUNNING
        .lock()
        .unwrap()
        .iter()
        .filter(|(key, _)| chosen(key))
        .filter_map(|(_, conn)| conn.clone())
        .collect();
    for c in &all {
        c.kill.notify_one();
    }
    for c in all {
        let _ = c.exited.clone().wait_for(|e| *e).await;
    }
}

/// Completion at a position of the editor's text of a file, from the language server for its kind. None when no server
/// answers for it, so the page stops asking; empty while the server is still loading the folder.
pub async fn complete(cwd: &Path, file: &str, text: &str, line: usize, character: usize) -> Option<Suggestions> {
    let ext = file.rsplit('.').next().unwrap_or("").to_lowercase();
    let server = SERVERS.iter().find(|s| s.language(&ext).is_some())?;
    let full = within(cwd, file)?;
    let conn = connect(server, real(cwd).ok()?)?;
    *conn.used.lock().unwrap() = Instant::now();
    let line_text = text.split('\n').nth(line).unwrap_or("").trim_end_matches('\r');
    let answer = async {
        conn.wait_ready().await?;
        let uri = file_uri(&full).ok_or("no uri")?;
        conn.sync(&uri, server.language(&ext).unwrap_or(""), text).await;
        let params = json!({ "textDocument": { "uri": uri }, "position": { "line": line, "character": character }, "context": { "triggerKind": 1 } });
        conn.request("textDocument/completion", params, 8000).await
    };
    match answer.await {
        Ok(result) => Some(to_suggestions(&result, line_text, character)),
        Err(_) => conn.running().then_some(Suggestions {
            items: vec![],
            incomplete: true,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(m: &Value) -> Vec<u8> {
        let body = m.to_string();
        format!("Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
    }

    #[test]
    fn messages_split_on_their_byte_length_and_keep_a_cut_off_one_for_later() {
        let all: Vec<u8> = [
            frame(&json!({ "id": 1, "result": "ไทย" })),
            b"Bad: 1\r\n\r\n".to_vec(),
            frame(&json!({ "id": 2 })),
            frame(&json!({ "id": 3 })),
        ]
        .concat();
        let cut = all.len() - 5;
        let mut buf = all[..cut].to_vec();
        assert_eq!(
            read_messages(&mut buf),
            [json!({ "id": 1, "result": "ไทย" }), json!({ "id": 2 })]
        );
        buf.extend_from_slice(&all[cut..]);
        assert_eq!(read_messages(&mut buf), [json!({ "id": 3 })]);
        assert!(buf.is_empty());
        let mut bad = [b"Content-Length: 3\r\n\r\nnop".to_vec(), frame(&json!({ "id": 4 }))].concat();
        assert_eq!(read_messages(&mut bad), [json!({ "id": 4 })]);
    }

    #[test]
    fn snippets_become_plain_text() {
        assert_eq!(plain("log(${1:message}, ${2:args})$0"), "log(message, args)");
        assert_eq!(plain("${1:a${2:b}}c"), "abc");
        assert_eq!(plain("${1|one,two|} \\$x"), "one $x");
    }

    #[test]
    fn suggestions_go_on_from_the_word_before_the_caret_in_its_case_first() {
        let items = json!([
            { "label": "toString", "kind": 2, "sortText": "1" },
            { "label": "TOP", "sortText": "0" },
            { "label": "other" },
            { "label": "toFixed", "sortText": "3", "insertText": "toFixed(${1:digits})", "insertTextFormat": 2, "detail": "(digits?: number)\nmore" },
            { "label": "to-do", "sortText": "2", "textEdit": { "range": { "start": { "line": 0, "character": 1 }, "end": { "line": 0, "character": 4 } }, "newText": "[\"to-do\"]" } },
        ]);
        let r = to_suggestions(&json!({ "items": items, "isIncomplete": false }), "n.to", 4);
        assert_eq!(
            r.items.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(),
            ["toString", "to-do", "toFixed", "TOP"]
        );
        assert_eq!(
            r.items[2],
            Suggestion {
                label: "toFixed".into(),
                insert: "toFixed(digits)".into(),
                kind: None,
                detail: Some("(digits?: number)".into()),
                from: None
            }
        );
        assert_eq!(r.items[1].from, Some(1));
        assert!(!r.incomplete);
        let many: Vec<Value> = (0..250).map(|i| json!({ "label": format!("a{i}") })).collect();
        assert!(to_suggestions(&Value::Array(many), "a", 1).incomplete);
        assert_eq!(
            to_suggestions(&Value::Null, "", 0),
            Suggestions {
                items: vec![],
                incomplete: false
            }
        );
    }

    fn has_typescript() -> bool {
        SERVERS[0]
            .command()
            .and_then(|c| std::process::Command::new(&c[0]).arg("--version").output().ok())
            .is_some_and(|o| o.stdout.starts_with(b"Version 7"))
    }

    /// A server that npm installed: a .cmd which starts the real program.
    #[cfg(windows)]
    #[tokio::test]
    async fn stopping_a_server_stops_what_its_shim_started() {
        let dir = tempfile::tempdir().unwrap();
        let (shim, pid) = (dir.path().join("server.cmd"), dir.path().join("pid"));
        let run = "$PID | Out-File -Encoding ascii pid.tmp; Move-Item pid.tmp pid; Start-Sleep 60";
        std::fs::write(&shim, format!("@powershell -NoProfile -Command \"{run}\"\r\n")).unwrap();
        let conn = Connection::start(&[shim.to_string_lossy().into_owned()], dir.path(), || {}).unwrap();
        for _ in 0..200 {
            if pid.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let started = std::fs::read_to_string(&pid).expect("the shim started its program");
        conn.kill.notify_one();
        conn.exited.clone().wait_for(|e| *e).await.unwrap();
        let filter = format!("PID eq {}", started.trim());
        let list = command("tasklist")
            .args(["/FI", &filter, "/NH"])
            .output()
            .await
            .unwrap();
        assert!(
            !String::from_utf8_lossy(&list.stdout).contains("powershell"),
            "still running"
        );
    }

    #[tokio::test]
    async fn typescripts_own_server_completes_from_the_editors_unsaved_text() {
        if !has_typescript() {
            eprintln!("skipped: no TypeScript 7 on the PATH (npm install -g typescript)");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.ts"), "").unwrap();
        std::fs::write(dir.path().join("notes.txt"), "").unwrap();
        let r = complete(dir.path(), "a.ts", "const s = \"x\";\ns.toU", 1, 5).await;
        assert!(r.is_some_and(|r| r.items.iter().any(|s| s.label == "toUpperCase")));
        assert_eq!(complete(dir.path(), "notes.txt", "x", 0, 1).await, None);
        assert_eq!(complete(dir.path(), "../a.ts", "x", 0, 1).await, None);
        stop_servers_in(dir.path()).await;
    }

    #[tokio::test]
    async fn stopping_one_folders_servers_leaves_the_others_completing() {
        if !has_typescript() {
            eprintln!("skipped: no TypeScript 7 on the PATH (npm install -g typescript)");
            return;
        }
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let text = "const s = \"x\";\ns.toU";
        for dir in [&a, &b] {
            std::fs::write(dir.path().join("a.ts"), "").unwrap();
            assert!(complete(dir.path(), "a.ts", text, 1, 5).await.is_some());
        }
        stop_servers_in(a.path()).await;
        let r = complete(b.path(), "a.ts", text, 1, 5).await;
        assert!(r.is_some_and(|r| r.items.iter().any(|s| s.label == "toUpperCase")));
        stop_servers_in(b.path()).await;
    }
}

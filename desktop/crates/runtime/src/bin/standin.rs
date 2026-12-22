//! A stand-in for the claude, codex and agy CLIs, for tests: copied or linked as `claude`, `codex` or `agy`, it reads
//! the prompt as that CLI would take it and answers with a stream in that CLI's own format. What it answers comes from
//! `standin.json` beside it:
//!
//! ```json
//! { "rules": [ { "for": "claude", "match": ["[from user]\nhello"], "reply": "Hi", "usage": [100, 60, 20] } ] }
//! ```
//!
//! The first rule that fits answers: `for` (the CLI, any when left out), every string of `match` found in the prompt,
//! and fewer than `times` earlier answers (any number when left out). Besides `reply` a rule may carry `error` (to
//! stderr, exit code 1), `stderr`, `exit`, `delay_ms` (before the answer), `stdout` (plain text printed first), `child`
//! (starts a process of its own that waits forever, and writes its id to `child.pid`) and `hang` (print, then wait to be
//! killed). `chunks` (strings) with `chunk_ms` make a claude or agy answer stream: one delta for each chunk, that many ms
//! apart, and the reply is their sum unless `reply` is given. `tools` is how many tool calls the turn makes: each is one
//! more request, and `usage` is what all of them used. A prompt no rule fits is answered "ok". Each launch is also
//! written, as one JSON line (`as`, `args`, `prompt`), to `standin-calls.jsonl` beside the script.

use serde_json::{Value, json};
use std::io::{Read, Write};
use std::time::Duration;

fn say(v: Value) {
    let mut out = std::io::stdout().lock();
    // A reader that quit has nothing more to hear; the process may end either way.
    let _ = writeln!(out, "{v}").and_then(|()| out.flush());
}

fn after<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

/// How many times rule `i` has answered so far, counted in a file beside the script.
fn used(dir: &std::path::Path, i: usize, count: bool) -> usize {
    let file = dir.join(format!("standin-{i}.used"));
    let n = std::fs::read_to_string(&file).map_or(0, |s| s.len());
    if count {
        let _ = std::fs::write(&file, "x".repeat(n + 1));
    }
    n
}

/// codex and agy report what their conversation has used in all: this turn's `usage` added to what a file beside the
/// script holds for it.
fn total(dir: &std::path::Path, id: &str, usage: [u64; 3]) -> [u64; 3] {
    let file = dir.join(format!("standin-{id}.total"));
    let before: [u64; 3] = std::fs::read_to_string(&file)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let sum = [0, 1, 2].map(|i| before[i] + usage[i]);
    let _ = std::fs::write(&file, json!(sum).to_string());
    sum
}

fn main() {
    // The process a rule's `child` starts.
    if std::env::var_os("STANDIN_SLEEP").is_some() {
        loop {
            std::thread::sleep(Duration::from_secs(60));
        }
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let exe = std::env::current_exe().unwrap_or_default();
    let dir = exe.parent().map(std::path::Path::to_path_buf).unwrap_or_default();
    let me = std::env::var("STANDIN_AS").unwrap_or_else(|_| {
        exe.file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    });
    if me == "agy" && args.first().map(String::as_str) == Some("models") {
        println!("gemini-x-high\tGemini X (High)\ngemini-x-low\tGemini X (Low)");
        return;
    }
    // The prompt: agy takes it inline, the others on stdin.
    let prompt = match me.as_str() {
        "agy" => args
            .iter()
            .find_map(|a| a.strip_prefix("--print="))
            .unwrap_or("")
            .to_string(),
        _ => {
            let mut text = String::new();
            let _ = std::io::stdin().read_to_string(&mut text);
            text
        }
    };
    // Every launch, for the tests to read what a CLI was given: one JSON line each.
    if let Ok(mut log) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("standin-calls.jsonl"))
    {
        // One write, so that launches at the same time do not mix their lines.
        let _ = log.write_all(format!("{}\n", json!({ "as": me, "args": args, "prompt": prompt })).as_bytes());
    }
    let script: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("standin.json")).unwrap_or_default())
        .unwrap_or(json!({}));
    let rules = script["rules"].as_array().cloned().unwrap_or_default();
    let found = rules.iter().enumerate().find(|(i, r)| {
        let kind = r["for"].as_str().is_none_or(|k| k == me);
        let fits = r["match"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .all(|m| prompt.contains(m));
        let left = r["times"].as_u64().is_none_or(|t| (used(&dir, *i, false) as u64) < t);
        kind && fits && left
    });
    let rule = match found {
        Some((i, r)) => {
            used(&dir, i, true);
            r.clone()
        }
        None => json!({}),
    };
    if let Some(ms) = rule["delay_ms"].as_u64() {
        std::thread::sleep(Duration::from_millis(ms));
    }
    let id = match me.as_str() {
        "claude" => after(&args, "--resume").or(after(&args, "--session-id")),
        "codex" => args
            .iter()
            .position(|a| a == "resume")
            .and_then(|i| args.get(i + 1))
            .map(String::as_str),
        _ => after(&args, "--conversation"),
    }
    .map_or_else(|| format!("{me}-{}", std::process::id()), String::from);
    let chunks: Vec<&str> = rule["chunks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let joined = chunks.concat();
    let text = rule["reply"].as_str().unwrap_or(if !chunks.is_empty() {
        &joined
    } else if rule["error"].is_null() {
        "ok"
    } else {
        ""
    });
    let pieces = if chunks.is_empty() { vec![text] } else { chunks };
    let pause = Duration::from_millis(rule["chunk_ms"].as_u64().unwrap_or(0));
    // One delta for each piece, `pause` apart.
    let stream = |delta: &dyn Fn(&str) -> Value| {
        for (i, piece) in pieces.iter().enumerate() {
            if i > 0 {
                std::thread::sleep(pause);
            }
            say(delta(piece));
        }
    };
    let [input, cached, output] = rule["usage"]
        .as_array()
        .map(|u| [0, 1, 2].map(|i| u.get(i).and_then(Value::as_u64).unwrap_or(0)))
        .unwrap_or([10, 0, 5]);
    let tools = rule["tools"].as_u64().unwrap_or(0);
    let each = input / (tools + 1);
    // The first line, as each CLI starts its stream.
    match me.as_str() {
        "claude" => say(
            json!({ "type": "system", "subtype": "init", "session_id": id, "cwd": std::env::var("FSTACK_CWD").unwrap_or_default(), "model": "stand-in", "slash_commands": [] }),
        ),
        "codex" => say(json!({ "type": "thread.started", "thread_id": id })),
        _ => say(json!({ "event": "init", "conversation_id": id })),
    }
    if let Some(plain) = rule["stdout"].as_str() {
        print!("{plain}");
        let _ = std::io::stdout().flush();
    }
    if let Some(plain) = rule["stderr"].as_str() {
        eprint!("{plain}");
    }
    if rule["child"].as_bool() == Some(true) {
        // Never waited for: the test ends it by stopping this process's tree.
        #[allow(clippy::zombie_processes)]
        let child = std::process::Command::new(&exe)
            .env("STANDIN_SLEEP", "1")
            .spawn()
            .expect("a child");
        let _ = std::fs::write(dir.join("child.pid"), child.id().to_string());
    }
    if rule["hang"].as_bool() == Some(true) {
        loop {
            std::thread::sleep(Duration::from_secs(60));
        }
    }
    if let Some(error) = rule["error"].as_str() {
        eprintln!("{error}");
        std::process::exit(1);
    }
    if let Some(code) = rule["exit"].as_i64() {
        std::process::exit(code as i32);
    }
    match me.as_str() {
        "claude" => {
            stream(
                &|piece| json!({ "type": "stream_event", "event": { "type": "content_block_delta", "delta": { "type": "text_delta", "text": piece } } }),
            );
            for i in 0..tools {
                let call =
                    json!([{ "type": "tool_use", "name": "Read", "input": { "file_path": format!("{i}.txt") } }]);
                say(json!({ "type": "assistant", "message": { "content": call, "usage": { "input_tokens": each } } }));
            }
            let content = json!([{ "type": "text", "text": text }]);
            say(json!({ "type": "assistant", "message": { "content": content, "usage": { "input_tokens": each } } }));
            let usage = json!({ "input_tokens": input.saturating_sub(cached), "cache_read_input_tokens": cached, "output_tokens": output });
            say(json!({ "type": "result", "is_error": false, "result": text, "usage": usage }));
        }
        "codex" => {
            for i in 0..tools {
                for at in ["started", "completed"] {
                    let item = json!({ "type": "command_execution", "command": format!("run {i}") });
                    say(json!({ "type": format!("item.{at}"), "item": item }));
                }
            }
            say(json!({ "type": "item.completed", "item": { "type": "agent_message", "text": text } }));
            let [input, cached, output] = total(&dir, &id, [input, cached, output]);
            say(
                json!({ "type": "turn.completed", "usage": { "input_tokens": input, "cached_input_tokens": cached, "output_tokens": output } }),
            );
        }
        _ => {
            stream(
                &|piece| json!({ "event": "step_update", "step_update": { "step_type": "agent_response", "text_delta": piece } }),
            );
            say(
                json!({ "event": "step_update", "step_update": { "step_type": "agent_response", "usage": { "input_tokens": each } } }),
            );
            let [input, cached, output] = total(&dir, &id, [input, cached, output]);
            let usage = json!({ "input_tokens": input - cached, "cache_read_tokens": cached, "output_tokens": output });
            say(json!({ "event": "result", "result": { "status": "SUCCESS", "response": text, "usage": usage } }));
        }
    }
}

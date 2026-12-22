//! `fstack api-turn`: one turn as its own process, so stop, the hang watch, retries and usage work as they do for a CLI.
//! It takes the turn as JSON on stdin, works in the current folder and writes its events as JSON lines on stdout, the
//! way `server/agents/api/main.ts` does, so the runtime can launch either.

use crate::agent::{ApiTurn, Event, run_turn};
use crate::providers::resolve_api;
use std::io::{Read, Write};
use std::path::Path;

/// Runs a turn read from `input`, writing each event as a line to `out`. Fails only when the turn cannot be read.
pub async fn api_turn(input: &str, cwd: &Path, data: &Path, mut out: impl Write) -> Result<(), String> {
    let turn: ApiTurn = serde_json::from_str(input).map_err(|e| format!("api-turn: bad turn on stdin: {e}"))?;
    let target = resolve_api(data, &turn.model, &turn.effort);
    let mut emit = |event: Event| {
        // A parent that stopped listening has stopped the turn: there is no one to tell.
        let line = serde_json::to_string(&event).unwrap_or_default();
        let _ = writeln!(out, "{line}").and_then(|()| out.flush());
    };
    run_turn(&turn, cwd, target, data, &mut emit).await;
    Ok(())
}

/// The `api-turn` subcommand: the exit code of the process.
pub fn run() -> i32 {
    let mut input = String::new();
    if let Err(err) = std::io::stdin().read_to_string(&mut input) {
        eprintln!("api-turn: cannot read stdin: {err}");
        return 1;
    }
    let (cwd, data) = (std::env::current_dir().unwrap_or_default(), fstack_core::data_dir());
    let turn = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map(|rt| {
            let done = rt.block_on(api_turn(&input, &cwd, &data, std::io::stdout().lock()));
            // A process a command left running may hold up a read, which a plain drop would wait for.
            rt.shutdown_background();
            done
        });
    match turn {
        Ok(Ok(())) => 0,
        Ok(Err(err)) => {
            eprintln!("{err}");
            1
        }
        Err(err) => {
            eprintln!("api-turn: {err}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::add_provider;
    use crate::standin::{Step, serve};
    use fstack_core::{ProviderInput, ProviderModel};
    use serde_json::{Value, json};

    #[tokio::test]
    async fn a_turn_on_stdin_writes_its_events_as_json_lines() {
        let (cwd, data) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let p = serve(vec![Step::Sse(vec![
            json!({ "choices": [{ "delta": { "content": "hello" } }] }),
        ])])
        .await;
        let model = ProviderModel {
            id: "m".into(),
            label: String::new(),
            efforts: vec![],
        };
        let input = ProviderInput {
            name: "Stand In".into(),
            base_url: p.base_url.clone(),
            api_key: None,
            models: vec![model],
        };
        add_provider(data.path(), input).unwrap();
        let turn = json!({ "model": "stand-in/m", "effort": "", "permission": "read", "allow": [], "resumeId": null, "prompt": "hi" });
        let mut out = Vec::new();
        api_turn(&turn.to_string(), cwd.path(), data.path(), &mut out)
            .await
            .unwrap();
        let lines: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let types: Vec<&str> = lines.iter().map(|l| l["type"].as_str().unwrap()).collect();
        assert_eq!(types, ["session", "model", "text", "text", "done"]);
        assert_eq!(lines[1], json!({ "type": "model", "id": "stand-in/m" }));
        assert_eq!(lines[4], json!({ "type": "done", "text": "hello" }));
        let session = lines[0]["id"].as_str().unwrap();
        assert!(
            data.path()
                .join("api-sessions")
                .join(format!("{session}.json"))
                .exists()
        );
    }

    #[tokio::test]
    async fn a_model_no_provider_has_is_a_done_event_not_a_crash() {
        let (cwd, data) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let turn =
            json!({ "model": "", "effort": "", "permission": "read", "allow": [], "resumeId": null, "prompt": "hi" });
        let mut out = Vec::new();
        api_turn(&turn.to_string(), cwd.path(), data.path(), &mut out)
            .await
            .unwrap();
        let line = String::from_utf8(out).unwrap();
        assert_eq!(
            line,
            "{\"type\":\"done\",\"text\":\"\",\"error\":\"unknown model: add an API provider in Settings\"}\n"
        );
        assert!(api_turn("not json", cwd.path(), data.path(), Vec::new()).await.is_err());
    }
}

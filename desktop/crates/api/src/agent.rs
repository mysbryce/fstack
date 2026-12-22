//! One turn of the api agent (`server/agents/api/agent.ts`): the request, the tools it asks for, and again, until a
//! reply asks for none. The turn's events go out as they happen, and its history is saved after every message.

use crate::js;
use crate::prompt::system_prompt;
use crate::providers::ApiTarget;
use crate::tools::{Output, Toolbox};
use fstack_core::{
    Call, CallFunction, CallKind, Content, ImageUrl, Message, Part, Permission, Usage, api_session_file,
    load_api_session, save_api_session,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::error::Error;
use std::io::ErrorKind;
use std::path::Path;

const MAX_ROUNDS: usize = 300;
const NO_IMAGES: &str = "(image left out: this model does not take images)";

/// What fstack sends the api agent for one turn, on stdin.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiTurn {
    pub model: String,
    pub effort: String,
    pub permission: Permission,
    pub allow: Vec<String>,
    /// The conversation to go on with, or none for a new one.
    #[serde(default)]
    pub resume_id: Option<String>,
    pub prompt: String,
}

/// One line of the api agent's output, which `createParser` in cli.ts reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Event {
    Session {
        id: String,
    },
    Model {
        id: String,
    },
    Text {
        text: String,
    },
    Thinking {
        text: String,
    },
    Tool {
        text: String,
    },
    Usage(Usage),
    Done {
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
}

/// A failed request. The status is what the retry rules and the image fallback read.
#[derive(Debug)]
struct Failure {
    message: String,
    status: Option<u16>,
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self { message, status: None }
    }
}

impl From<serde_json::Error> for Failure {
    fn from(err: serde_json::Error) -> Self {
        err.to_string().into()
    }
}

/// A refusal that may be about the images: a client error other than auth, rate or missing-model ones.
fn refuses_images(err: &Failure) -> bool {
    err.status
        .is_some_and(|s| (400..500).contains(&s) && ![401, 403, 404, 408, 409, 429].contains(&s))
}

fn has_images(messages: &[Message]) -> bool {
    messages.iter().any(|m| {
        matches!(
            m,
            Message::System {
                content: Content::Parts(_)
            } | Message::User {
                content: Content::Parts(_)
            }
        )
    })
}

/// Swaps every image for a note, for a model that refused them.
fn drop_images(messages: &mut [Message]) {
    for m in messages {
        if let Message::System { content } | Message::User { content } = m
            && let Content::Parts(parts) = content
        {
            let notes: Vec<&str> = parts
                .iter()
                .map(|p| match p {
                    Part::Text { text } => text.as_str(),
                    Part::ImageUrl { .. } => NO_IMAGES,
                })
                .collect();
            let joined = notes.join("\n");
            *content = Content::Text(joined);
        }
    }
}

/// A turn stopped while its tools ran leaves calls with no result, which providers refuse.
fn close_open_calls(list: &mut Vec<Message>) {
    let Some(last) = list.iter().rposition(|m| matches!(m, Message::Assistant { .. })) else {
        return;
    };
    let Message::Assistant {
        tool_calls: Some(calls),
        ..
    } = &list[last]
    else {
        return;
    };
    let answered: Vec<&str> = list[last + 1..]
        .iter()
        .filter_map(|m| {
            if let Message::Tool { tool_call_id, .. } = m {
                Some(tool_call_id.as_str())
            } else {
                None
            }
        })
        .collect();
    let open: Vec<String> = calls
        .iter()
        .filter(|c| !answered.contains(&c.id.as_str()))
        .map(|c| c.id.clone())
        .collect();
    for id in open {
        list.push(Message::Tool {
            tool_call_id: id,
            content: "not run: the turn was stopped".into(),
        });
    }
}

/// `could not reach` with what the OS said, led by the Node error code that the retry rules know.
fn cannot_reach(base_url: &str, err: &reqwest::Error) -> Failure {
    let (mut kind, mut deepest) = (None, err.to_string());
    let mut source: Option<&dyn Error> = Some(err);
    while let Some(e) = source {
        kind = e.downcast_ref::<std::io::Error>().map(std::io::Error::kind).or(kind);
        deepest = e.to_string();
        source = e.source();
    }
    let code = match kind {
        _ if err.is_timeout() => "ETIMEDOUT: ",
        Some(ErrorKind::ConnectionRefused) => "ECONNREFUSED: ",
        Some(ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted) => "ECONNRESET: ",
        Some(ErrorKind::TimedOut) => "ETIMEDOUT: ",
        _ if deepest.contains("dns error") => "ENOTFOUND: ",
        _ => "",
    };
    format!("could not reach {base_url}: {code}{deepest}").into()
}

/// `v ?? undefined` for a JSON null: a field that is there but null counts as missing.
fn present(v: Option<&Value>) -> Option<Value> {
    v.filter(|v| !v.is_null()).cloned()
}

/// `j.error?.message ?? (typeof j.error === "string" ? j.error : j.message) ?? raw`, for a body that is JSON.
fn error_message(raw: &str) -> String {
    let Ok(Value::Object(j)) = serde_json::from_str::<Value>(raw) else {
        return raw.to_owned();
    };
    let nested = present(j.get("error").and_then(|e| e.get("message")));
    let msg = nested.or_else(|| match j.get("error") {
        Some(e @ Value::String(_)) => Some(e.clone()),
        _ => present(j.get("message")),
    });
    msg.map_or_else(|| raw.to_owned(), |m| js::display(Some(&m)))
}

#[derive(Default)]
struct Reply {
    content: String,
    /// By the index the stream gives each call, which is how its pieces find it.
    calls: BTreeMap<usize, Call>,
    usage: Option<Value>,
}

impl Reply {
    /// One event of the stream, or the whole reply when the provider did not stream.
    fn take(&mut self, ev: &Value, emit: &mut dyn FnMut(Event)) -> Result<(), Failure> {
        if let Some(error) = ev.get("error").filter(|e| js::truthy(Some(e))) {
            return Err(match error {
                Value::String(s) => s.clone(),
                e => e
                    .get("message")
                    .filter(|m| !m.is_null())
                    .map_or_else(|| e.to_string(), |m| js::display(Some(m))),
            }
            .into());
        }
        if let Some(usage) = ev.get("usage").filter(|u| js::truthy(Some(u))) {
            self.usage = Some(usage.clone());
        }
        let choice = ev.get("choices").and_then(|c| c.get(0));
        let d = choice
            .and_then(|c| present(c.get("delta")).or_else(|| present(c.get("message"))))
            .unwrap_or_else(|| json!({}));
        if let Some(Value::String(text)) = d.get("content").filter(|c| js::truthy(Some(c))) {
            self.content.push_str(text);
            emit(Event::Text { text: text.clone() });
        }
        let thought = present(d.get("reasoning_content")).or_else(|| present(d.get("reasoning")));
        if let Some(Value::String(text)) = thought.filter(|t| js::truthy(Some(t))) {
            emit(Event::Thinking { text });
        }
        for (i, tc) in d
            .get("tool_calls")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
        {
            let index = tc.get("index").and_then(Value::as_u64).map_or(i, |n| n as usize);
            let call = self.calls.entry(index).or_insert_with(|| Call {
                id: String::new(),
                kind: CallKind::Function,
                function: CallFunction {
                    name: String::new(),
                    arguments: String::new(),
                },
            });
            if let Some(id) = tc.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                call.id = id.to_owned();
            }
            if let Some(name) = tc
                .pointer("/function/name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                call.function.name = name.to_owned();
            }
            match tc.pointer("/function/arguments") {
                Some(Value::String(args)) => call.function.arguments.push_str(args),
                Some(args) if js::truthy(Some(args)) => call.function.arguments.push_str(&args.to_string()),
                _ => {}
            }
        }
        Ok(())
    }
}

/// Sends one request and streams the reply. Errors read as `HTTP <status> ...`, which the retry rules classify.
async fn complete(
    client: &reqwest::Client,
    target: &ApiTarget,
    system: &Message,
    history: &[Message],
    tools: &Toolbox,
    emit: &mut dyn FnMut(Event),
) -> Result<Reply, Failure> {
    let mut body = Map::new();
    body.insert("stream_options".into(), json!({ "include_usage": true }));
    body.extend(target.params.clone());
    body.insert("model".into(), target.model.clone().into());
    body.insert(
        "messages".into(),
        serde_json::to_value(std::iter::once(system).chain(history).collect::<Vec<_>>())?,
    );
    let defs = tools.tools.iter().map(|t| {
        json!({ "type": "function", "function": { "name": t.name, "description": t.description, "parameters": t.parameters } })
    });
    body.insert("tools".into(), defs.collect());
    body.insert("stream".into(), true.into());
    // An effort's JSON can drop a field fstack sends by setting it to null.
    body.retain(|_, v| !v.is_null());

    let url = format!("{}/chat/completions", target.base_url.trim_end_matches('/'));
    let mut req = client
        .post(url)
        .header("content-type", "application/json")
        .body(serde_json::to_vec(&body)?);
    if !target.api_key.is_empty() {
        req = req.bearer_auth(&target.api_key);
    }
    let mut res = req.send().await.map_err(|e| cannot_reach(&target.base_url, &e))?;

    let status = res.status();
    if !status.is_success() {
        let after = res
            .headers()
            .get("retry-after")
            .and_then(|h| h.to_str().ok())
            .filter(|h| !h.is_empty())
            .map(str::to_owned);
        let raw = res
            .bytes()
            .await
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default();
        let after = after.map_or_else(String::new, |a| format!(" (retry-after: {a})"));
        let message = format!(
            "HTTP {} {}: {}{after}",
            status.as_u16(),
            status.canonical_reason().unwrap_or(""),
            js::head(&error_message(&raw), 2000)
        );
        return Err(Failure {
            message,
            status: Some(status.as_u16()),
        });
    }

    let mut reply = Reply::default();
    let streams = res
        .headers()
        .get("content-type")
        .and_then(|h| h.to_str().ok())
        .is_some_and(|t| t.contains("text/event-stream"));
    let stream_error = |e: reqwest::Error| {
        Failure::from(format!(
            "stream error: {}",
            e.source().map_or_else(|| e.to_string(), ToString::to_string)
        ))
    };
    if streams {
        let mut buf: Vec<u8> = Vec::new();
        while let Some(chunk) = res.chunk().await.map_err(stream_error)? {
            buf.extend_from_slice(&chunk);
            // shortcut: a last line with no newline after it is dropped, as the TypeScript drops it; read it if a provider needs that.
            while let Some(end) = buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = buf.drain(..=end).collect();
                let line = String::from_utf8_lossy(&line[..end]);
                let Some(data) = js::trim(&line).strip_prefix("data:") else {
                    continue;
                };
                let data = js::trim(data);
                if !data.is_empty() && data != "[DONE]" {
                    reply.take(&serde_json::from_str(data)?, emit)?;
                }
            }
        }
    } else {
        let whole = res.bytes().await.map_err(stream_error)?;
        reply.take(&serde_json::from_slice(&whole)?, emit)?;
    }
    if let Some(usage) = &reply.usage {
        let n = |v: Option<&Value>| {
            v.and_then(|v| v.as_u64().or_else(|| v.as_f64().map(|f| f as u64)))
                .unwrap_or(0)
        };
        emit(Event::Usage(Usage {
            input: n(usage.get("prompt_tokens")),
            cached: n(usage.pointer("/prompt_tokens_details/cached_tokens")),
            output: n(usage.get("completion_tokens")),
        }));
    }
    Ok(reply)
}

fn save(data: &Path, id: &str, messages: &[Message]) -> Result<(), String> {
    save_api_session(data, id, messages).map_err(|e| e.to_string())
}

/// Runs one turn and ends it with a `done` event: its text, and the error when it failed.
pub async fn run_turn(
    turn: &ApiTurn,
    cwd: &Path,
    target: Result<ApiTarget, String>,
    data: &Path,
    emit: &mut dyn FnMut(Event),
) {
    // Some providers repeat a refused key in their error, which goes to the log. A short one is no key but a placeholder.
    let key = target.as_ref().map_or(String::new(), |t| t.api_key.clone());
    let mut last = String::new();
    if let Err(error) = turn_rounds(turn, cwd, target, data, emit, &mut last).await {
        emit(Event::Done {
            text: last,
            error: Some(if key.len() < 8 {
                error
            } else {
                error.replace(&key, "[key]")
            }),
        });
    }
}

/// The rounds of a turn: `Ok` when it ended in a `done` event of its own, the error when it did not.
async fn turn_rounds(
    turn: &ApiTurn,
    cwd: &Path,
    target: Result<ApiTarget, String>,
    data: &Path,
    emit: &mut dyn FnMut(Event),
    last: &mut String,
) -> Result<(), String> {
    let target = target?;
    let id = turn
        .resume_id
        .clone()
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let resume = turn.resume_id.as_deref().filter(|r| !r.is_empty());
    if let Some(resume) = resume
        && !api_session_file(data, &id).exists()
    {
        return Err(format!("conversation {resume} not found"));
    }
    let mut messages = match resume {
        Some(_) => load_api_session(data, &id).map_err(|e| e.to_string())?,
        None => Vec::new(),
    };
    close_open_calls(&mut messages);
    emit(Event::Session { id: id.clone() });
    emit(Event::Model { id: target.id.clone() });
    messages.push(Message::User {
        content: Content::Text(turn.prompt.clone()),
    });
    save(data, &id, &messages)?;
    let tools = Toolbox::new(cwd, turn.permission, &turn.allow)?;
    let system = Message::System {
        content: Content::Text(system_prompt(cwd, &tools.tools)),
    };
    let client = reqwest::Client::builder().build().map_err(|e| e.to_string())?;
    let mut blind = false;
    for round in 0..MAX_ROUNDS {
        let first = complete(&client, &target, &system, &messages, &tools, emit).await;
        let reply = match first {
            Err(err) if has_images(&messages) && refuses_images(&err) => {
                // Asked again once without images: a model that cannot see them gets notes in their place.
                blind = true;
                drop_images(&mut messages);
                save(data, &id, &messages)?;
                complete(&client, &target, &system, &messages, &tools, emit).await
            }
            other => other,
        }
        .map_err(|e| e.message)?;
        let Reply { content, calls, .. } = reply;
        if !content.is_empty() {
            emit(Event::Text { text: "\n\n".into() });
        }
        last.clone_from(&content);
        let mut calls: Vec<Call> = calls.into_values().collect();
        for (i, call) in calls.iter_mut().enumerate() {
            if call.id.is_empty() {
                call.id = format!("call_{round}_{i}");
            }
        }
        messages.push(Message::Assistant {
            content: (!content.is_empty())
                .then_some(content.clone())
                .or_else(|| calls.is_empty().then(String::new)),
            tool_calls: (!calls.is_empty()).then(|| calls.clone()),
        });
        save(data, &id, &messages)?;
        if calls.is_empty() {
            emit(Event::Done {
                text: content,
                error: None,
            });
            return Ok(());
        }
        let mut images: Vec<Part> = Vec::new();
        for call in &calls {
            let result = run_call(&tools, call, blind, &mut images, emit)
                .await
                .unwrap_or_else(|e| format!("error: {e}"));
            messages.push(Message::Tool {
                tool_call_id: call.id.clone(),
                content: result,
            });
        }
        // Tool results carry text only, so images follow as one user message.
        if !images.is_empty() {
            messages.push(Message::User {
                content: Content::Parts(images),
            });
        }
        save(data, &id, &messages)?;
    }
    emit(Event::Done {
        text: last.clone(),
        error: Some(format!("stopped after {MAX_ROUNDS} rounds of tool calls")),
    });
    Ok(())
}

/// Runs one call the model asked for. The error is what the model reads back, after `error: `.
async fn run_call(
    tools: &Toolbox,
    call: &Call,
    blind: bool,
    images: &mut Vec<Part>,
    emit: &mut dyn FnMut(Event),
) -> Result<String, String> {
    let name = call.function.name.as_str();
    if !tools.tools.iter().any(|t| t.name == name) {
        let names: Vec<&str> = tools.tools.iter().map(|t| t.name).collect();
        return Err(format!("no tool named {name}: use one of {}", names.join(", ")));
    }
    let raw = if call.function.arguments.is_empty() {
        "{}"
    } else {
        call.function.arguments.as_str()
    };
    let args = match serde_json::from_str::<Value>(raw) {
        Ok(Value::Null) => json!({}),
        Ok(args) => args,
        Err(_) => return Err("the arguments are not valid JSON".into()),
    };
    emit(Event::Tool {
        text: js::head(&tools.describe(name, &args), 200),
    });
    Ok(match tools.run(name, &args).await? {
        Output::Text(text) => text,
        Output::Image { text, .. } if blind => {
            format!("{} {NO_IMAGES}", text.strip_suffix(", shown below").unwrap_or(&text))
        }
        Output::Image { text, url } => {
            images.push(Part::Text { text: text.clone() });
            images.push(Part::ImageUrl {
                image_url: ImageUrl { url },
            });
            text
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::standin::{Step, serve};

    fn tmp() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn only_a_client_error_other_than_auth_rate_or_a_missing_model_may_be_about_the_images() {
        let status = |s: Option<u16>| {
            refuses_images(&Failure {
                message: String::new(),
                status: s,
            })
        };
        for s in [400, 413, 415, 422] {
            assert!(status(Some(s)), "{s}");
        }
        for s in [401, 403, 404, 408, 409, 429, 500, 503] {
            assert!(!status(Some(s)), "{s}");
        }
        assert!(!status(None));
    }

    /// What `runAgent` is called with in the TypeScript test: a target at the stand-in, and one prompt.
    async fn run(turn: Value, cwd: &Path, data: &Path, base_url: &str, params: Value) -> Vec<Event> {
        let target = ApiTarget {
            id: "p/m".into(),
            base_url: base_url.into(),
            api_key: "k".into(),
            model: "m".into(),
            params: params.as_object().unwrap().clone(),
        };
        let mut full = json!({ "model": "p/m", "effort": "", "permission": "edit", "allow": [], "prompt": "go" });
        full.as_object_mut().unwrap().extend(turn.as_object().unwrap().clone());
        let turn: ApiTurn = serde_json::from_value(full).unwrap();
        let mut events = Vec::new();
        run_turn(&turn, cwd, Ok(target), data, &mut |e| events.push(e)).await;
        events
    }

    fn call(args: &str, head: Value, name: Option<&str>) -> Value {
        let mut tc = json!({ "index": 0, "function": { "arguments": args } });
        tc.as_object_mut().unwrap().extend(head.as_object().unwrap().clone());
        if let Some(name) = name {
            tc["function"]["name"] = name.into();
        }
        json!({ "choices": [{ "delta": { "tool_calls": [tc] } }] })
    }

    fn event_lines(events: &[Event]) -> Vec<Value> {
        events.iter().map(|e| serde_json::to_value(e).unwrap()).collect()
    }

    #[tokio::test]
    async fn the_agent_runs_a_streamed_tool_call_sends_its_result_back_and_ends_on_the_reply() {
        let (cwd, data) = (tmp(), tmp());
        let p = serve(vec![
            Step::Sse(vec![
                call("{\"path\":\"out.txt\",", json!({ "id": "c1", "type": "function" }), Some("write")),
                call("\"content\":\"hi\"}", json!({}), None),
            ]),
            Step::Sse(vec![
                json!({ "choices": [{ "delta": { "reasoning_content": "thinking" } }] }),
                json!({ "choices": [{ "delta": { "content": "do" } }] }),
                json!({ "choices": [{ "delta": { "content": "ne" } }] }),
                json!({ "choices": [], "usage": { "prompt_tokens": 10, "completion_tokens": 2, "prompt_tokens_details": { "cached_tokens": 4 } } }),
            ]),
            Step::Sse(vec![json!({ "choices": [{ "delta": { "content": "again" } }] })]),
        ])
        .await;
        let params = json!({ "reasoning_effort": "high", "stream_options": null });
        let events = run(json!({}), cwd.path(), data.path(), &p.base_url, params).await;
        assert_eq!(std::fs::read_to_string(cwd.path().join("out.txt")).unwrap(), "hi");
        let Event::Session { id } = events[0].clone() else {
            panic!("{events:?}")
        };
        assert_eq!(
            event_lines(&events[1..]),
            [
                json!({ "type": "model", "id": "p/m" }),
                json!({ "type": "tool", "text": "write out.txt" }),
                json!({ "type": "thinking", "text": "thinking" }),
                json!({ "type": "text", "text": "do" }),
                json!({ "type": "text", "text": "ne" }),
                json!({ "type": "usage", "input": 10, "cached": 4, "output": 2 }),
                json!({ "type": "text", "text": "\n\n" }),
                json!({ "type": "done", "text": "done" }),
            ]
        );
        let requests = p.requests();
        let (first, second) = (&requests[0], &requests[1]);
        assert_eq!(first.auth.as_deref(), Some("Bearer k"));
        assert_eq!(first.body["model"], "m");
        assert_eq!(first.body["reasoning_effort"], "high");
        assert_eq!(first.body["stream"], true);
        assert!(first.body.get("stream_options").is_none());
        assert_eq!(first.body["messages"][0]["role"], "system");
        assert_eq!(
            first.body["messages"].as_array().unwrap()[1..],
            [json!({ "role": "user", "content": "go" })]
        );
        let last = second.body["messages"].as_array().unwrap().last().unwrap();
        assert_eq!(
            *last,
            json!({ "role": "tool", "tool_call_id": "c1", "content": "wrote 2 bytes to out.txt" })
        );

        // Resuming sends the earlier conversation first.
        let more = json!({ "resumeId": id, "prompt": "more" });
        run(more, cwd.path(), data.path(), &p.base_url, json!({})).await;
        let resumed = p.requests()[2].body["messages"].clone();
        let roles: Vec<&str> = resumed
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["role"].as_str().unwrap())
            .collect();
        assert_eq!(roles, ["system", "user", "assistant", "tool", "assistant", "user"]);
    }

    #[tokio::test]
    async fn a_provider_error_ends_the_turn_with_its_status_so_the_retry_rules_can_read_it() {
        let p = serve(vec![Step::Status {
            code: 429,
            body: json!({ "error": { "message": "Rate limit reached" } }),
            headers: vec![("retry-after", "7")],
        }])
        .await;
        let events = run(json!({}), tmp().path(), tmp().path(), &p.base_url, json!({})).await;
        assert_eq!(
            event_lines(&events).last().unwrap(),
            &json!({ "type": "done", "text": "", "error": "HTTP 429 Too Many Requests: Rate limit reached (retry-after: 7)" })
        );
        let missing = run(
            json!({ "resumeId": "nope" }),
            tmp().path(),
            tmp().path(),
            "http://127.0.0.1:9",
            json!({}),
        )
        .await;
        assert_eq!(
            event_lines(&missing),
            [json!({ "type": "done", "text": "", "error": "conversation nope not found" })]
        );
    }

    #[tokio::test]
    async fn a_provider_that_repeats_the_key_in_its_error_does_not_put_it_in_the_log() {
        let p = serve(vec![Step::Status {
            code: 401,
            body: json!({ "error": { "message": "Incorrect API key provided: sk-0123456789" } }),
            headers: vec![],
        }])
        .await;
        let target = ApiTarget {
            id: "p/m".into(),
            base_url: p.base_url.clone(),
            api_key: "sk-0123456789".into(),
            model: "m".into(),
            params: Map::new(),
        };
        let turn = json!({ "model": "p/m", "effort": "", "permission": "edit", "allow": [], "prompt": "go" });
        let mut events = Vec::new();
        let (cwd, data, turn) = (tmp(), tmp(), serde_json::from_value(turn).unwrap());
        run_turn(&turn, cwd.path(), Ok(target), data.path(), &mut |e| events.push(e)).await;
        assert_eq!(
            event_lines(&events).last().unwrap()["error"],
            "HTTP 401 Unauthorized: Incorrect API key provided: [key]"
        );
    }

    #[tokio::test]
    async fn a_provider_that_cannot_be_reached_reads_as_one_the_retry_rules_call_transient() {
        let events = run(
            json!({}),
            tmp().path(),
            tmp().path(),
            "http://127.0.0.1:9/v1",
            json!({}),
        )
        .await;
        let Some(Event::Done { error: Some(error), .. }) = events.last() else {
            panic!("{events:?}")
        };
        assert!(
            error.starts_with("could not reach http://127.0.0.1:9/v1: ECONNREFUSED: "),
            "{error}"
        );
    }

    #[tokio::test]
    async fn read_shows_an_image_to_the_model_and_a_model_that_refuses_images_gets_notes_instead() {
        let (cwd, data) = (tmp(), tmp());
        let png = [
            0x89, b'P', b'N', b'G', 13, 10, 26, 10, 0, 0, 0, 13, b'I', b'H', b'D', b'R',
        ];
        std::fs::write(cwd.path().join("a.png"), png).unwrap();
        let read = |id: &str| {
            Step::Sse(vec![call(
                "{\"path\":\"a.png\"}",
                json!({ "id": id, "type": "function" }),
                Some("read"),
            )])
        };
        let p = serve(vec![
            read("c1"),
            Step::Status {
                code: 400,
                body: json!({ "error": { "message": "image input is not supported" } }),
                headers: vec![],
            },
            read("c2"),
            Step::Sse(vec![json!({ "choices": [{ "delta": { "content": "seen" } }] })]),
        ])
        .await;
        let events = run(json!({}), cwd.path(), data.path(), &p.base_url, json!({})).await;
        assert_eq!(
            event_lines(&events).last().unwrap(),
            &json!({ "type": "done", "text": "seen" })
        );
        let requests = p.requests();
        let messages = |n: usize| requests[n].body["messages"].as_array().unwrap().clone();
        let url = format!("data:image/png;base64,{}", base64_of(&png));
        assert_eq!(
            *messages(1).last().unwrap(),
            json!({ "role": "user", "content": [
                { "type": "text", "text": "a.png: image, 1 KB, shown below" },
                { "type": "image_url", "image_url": { "url": url } },
            ] })
        );
        let retried = messages(2);
        assert!(retried.iter().all(|m| !m["content"].is_array()));
        assert_eq!(
            retried.last().unwrap()["content"],
            "a.png: image, 1 KB, shown below\n(image left out: this model does not take images)"
        );
        assert_eq!(
            *messages(3).last().unwrap(),
            json!({ "role": "tool", "tool_call_id": "c2", "content": "a.png: image, 1 KB (image left out: this model does not take images)" })
        );
    }

    fn base64_of(bytes: &[u8]) -> String {
        use base64::{Engine, engine::general_purpose::STANDARD};
        STANDARD.encode(bytes)
    }

    #[tokio::test]
    async fn a_reply_that_is_not_streamed_a_missing_tool_and_bad_arguments_are_handled() {
        let (cwd, data) = (tmp(), tmp());
        let whole = |message: Value| {
            Step::Json(json!({ "choices": [{ "message": message }], "usage": { "prompt_tokens": 3 } }))
        };
        let calls = json!([
            { "id": "a", "type": "function", "function": { "name": "nope", "arguments": "{}" } },
            { "id": "", "type": "function", "function": { "name": "ls", "arguments": "{oops" } },
            { "index": 5, "type": "function", "function": { "name": "ls", "arguments": { "path": "." } } },
        ]);
        let p = serve(vec![
            whole(json!({ "content": null, "tool_calls": calls })),
            whole(json!({ "content": "ok" })),
        ])
        .await;
        let events = run(
            json!({ "permission": "read" }),
            cwd.path(),
            data.path(),
            &p.base_url,
            json!({}),
        )
        .await;
        assert_eq!(
            event_lines(&events).last().unwrap(),
            &json!({ "type": "done", "text": "ok" })
        );
        let second = &p.requests()[1].body["messages"];
        let tool = |i: usize| second[3 + i].clone();
        assert_eq!(
            tool(0),
            json!({ "role": "tool", "tool_call_id": "a", "content": "error: no tool named nope: use one of read, grep, find, ls" })
        );
        assert_eq!(
            tool(1),
            json!({ "role": "tool", "tool_call_id": "call_0_1", "content": "error: the arguments are not valid JSON" })
        );
        assert_eq!(tool(2)["content"], "(empty directory)");
        assert_eq!(second[2]["content"], Value::Null);
        assert_eq!(second[2]["tool_calls"][2]["function"]["arguments"], "{\"path\":\".\"}");
    }

    #[tokio::test]
    async fn a_stopped_turn_leaves_its_open_calls_answered_on_resume() {
        let (cwd, data) = (tmp(), tmp());
        let open = vec![
            Message::User {
                content: Content::Text("go".into()),
            },
            Message::Assistant {
                content: None,
                tool_calls: Some(vec![Call {
                    id: "c9".into(),
                    kind: CallKind::Function,
                    function: CallFunction {
                        name: "ls".into(),
                        arguments: "{}".into(),
                    },
                }]),
            },
        ];
        save_api_session(data.path(), "old", &open).unwrap();
        let p = serve(vec![Step::Sse(vec![
            json!({ "choices": [{ "delta": { "content": "hi" } }] }),
        ])])
        .await;
        run(
            json!({ "resumeId": "old" }),
            cwd.path(),
            data.path(),
            &p.base_url,
            json!({}),
        )
        .await;
        let sent = p.requests()[0].body["messages"].clone();
        assert_eq!(
            sent[3],
            json!({ "role": "tool", "tool_call_id": "c9", "content": "not run: the turn was stopped" })
        );
        assert_eq!(sent[4], json!({ "role": "user", "content": "go" }));
    }

    #[tokio::test]
    async fn a_turn_that_keeps_asking_for_tools_ends_after_300_rounds() {
        let (cwd, data) = (tmp(), tmp());
        let ask = || Step::Sse(vec![call("{}", json!({ "id": "c", "type": "function" }), Some("ls"))]);
        let p = serve((0..MAX_ROUNDS).map(|_| ask()).collect()).await;
        let events = run(
            json!({ "permission": "read" }),
            cwd.path(),
            data.path(),
            &p.base_url,
            json!({}),
        )
        .await;
        let done = json!({ "type": "done", "text": "", "error": "stopped after 300 rounds of tool calls" });
        assert_eq!(event_lines(&events).last().unwrap(), &done);
        assert_eq!(p.requests().len(), MAX_ROUNDS);
    }

    #[tokio::test]
    async fn an_unresolved_target_ends_the_turn_with_its_reason() {
        let mut out = Vec::new();
        let turn: ApiTurn = serde_json::from_value(
            json!({ "model": "", "effort": "", "permission": "read", "allow": [], "resumeId": null, "prompt": "go" }),
        )
        .unwrap();
        run_turn(
            &turn,
            tmp().path(),
            Err("unknown model: add an API provider in Settings".into()),
            tmp().path(),
            &mut |e| out.push(e),
        )
        .await;
        assert_eq!(
            event_lines(&out),
            [json!({ "type": "done", "text": "", "error": "unknown model: add an API provider in Settings" })]
        );
    }
}

//! A stand-in for an OpenAI-compatible provider, bound to 127.0.0.1 on a free port: it answers each request with the
//! next step of its script and keeps what it was sent.

use serde_json::Value;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

pub enum Step {
    /// A streamed reply: one `data:` event for each chunk, then `[DONE]`.
    Sse(Vec<Value>),
    /// A whole reply as JSON, for a provider that does not stream.
    Json(Value),
    /// An error status with a JSON body.
    Status {
        code: u16,
        body: Value,
        headers: Vec<(&'static str, &'static str)>,
    },
}

#[derive(Clone)]
pub struct Request {
    pub body: Value,
    pub auth: Option<String>,
}

pub struct StandIn {
    pub base_url: String,
    seen: Arc<Mutex<Vec<Request>>>,
}

impl StandIn {
    pub fn requests(&self) -> Vec<Request> {
        self.seen.lock().unwrap().clone()
    }
}

/// Reads one request: its headers, then as many body bytes as `content-length` says.
async fn read_request(sock: &mut TcpStream) -> Option<Request> {
    let mut buf = Vec::new();
    let head_end = loop {
        if let Some(at) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
        let mut chunk = [0u8; 4096];
        let n = sock.read(&mut chunk).await.ok().filter(|&n| n > 0)?;
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let header = |name: &str| {
        head.lines().find_map(|l| {
            let (key, value) = l.split_once(':')?;
            key.eq_ignore_ascii_case(name).then(|| value.trim().to_owned())
        })
    };
    let length: usize = header("content-length")?.parse().ok()?;
    while buf.len() < head_end + length {
        let mut chunk = [0u8; 4096];
        let n = sock.read(&mut chunk).await.ok().filter(|&n| n > 0)?;
        buf.extend_from_slice(&chunk[..n]);
    }
    Some(Request {
        body: serde_json::from_slice(&buf[head_end..head_end + length]).ok()?,
        auth: header("authorization"),
    })
}

async fn answer(sock: &mut TcpStream, step: Option<&Step>) {
    let status_line = |code: u16| {
        let reason = reqwest::StatusCode::from_u16(code)
            .ok()
            .and_then(|s| s.canonical_reason())
            .unwrap_or("");
        format!("HTTP/1.1 {code} {reason}\r\nconnection: close\r\n")
    };
    let reply = match step {
        Some(Step::Sse(chunks)) => {
            let events: String = chunks.iter().map(|c| format!("data: {c}\n\n")).collect();
            format!(
                "{}content-type: text/event-stream\r\n\r\n{events}data: [DONE]\n\n",
                status_line(200)
            )
        }
        Some(Step::Json(body)) => {
            format!(
                "{}content-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
                status_line(200),
                body.to_string().len()
            )
        }
        Some(Step::Status { code, body, headers }) => {
            let extra: String = headers.iter().map(|(k, v)| format!("{k}: {v}\r\n")).collect();
            let len = body.to_string().len();
            format!(
                "{}content-type: application/json\r\ncontent-length: {len}\r\n{extra}\r\n{body}",
                status_line(*code)
            )
        }
        None => {
            let body = r#"{"error":{"message":"the stand-in's script ran out"}}"#;
            format!("{}content-length: {}\r\n\r\n{body}", status_line(500), body.len())
        }
    };
    let _ = sock.write_all(reply.as_bytes()).await;
    let _ = sock.shutdown().await;
}

/// Starts serving `script`; the task ends with the test's runtime.
pub async fn serve(script: Vec<Step>) -> StandIn {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let Some(request) = read_request(&mut sock).await else {
                continue;
            };
            let n = {
                let mut seen = log.lock().unwrap();
                seen.push(request);
                seen.len() - 1
            };
            answer(&mut sock, script.get(n)).await;
        }
    });
    StandIn { base_url, seen }
}

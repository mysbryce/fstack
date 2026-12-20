//! A release server on 127.0.0.1 for the tests, and the files it serves.

use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{Cursor, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Routes {
    answers: HashMap<String, (u16, Vec<u8>)>,
    hits: HashMap<String, usize>,
}

/// Answers each path with the status and body it was given (404 for any other), and counts the requests.
pub struct Server {
    pub url: String,
    routes: Arc<Mutex<Routes>>,
}

impl Server {
    pub fn start() -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
        let url = format!("http://{}", listener.local_addr().expect("an address"));
        let routes = Arc::new(Mutex::new(Routes::default()));
        let shared = routes.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let shared = shared.clone();
                std::thread::spawn(move || answer(stream, &shared));
            }
        });
        Server { url, routes }
    }

    pub fn serve(&self, path: &str, status: u16, body: Value) {
        self.serve_bytes(path, status, body.to_string().into_bytes());
    }

    pub fn serve_bytes(&self, path: &str, status: u16, body: Vec<u8>) {
        self.routes.lock().unwrap().answers.insert(path.into(), (status, body));
    }

    pub fn hits(&self, path: &str) -> usize {
        self.routes.lock().unwrap().hits.get(path).copied().unwrap_or(0)
    }
}

fn answer(mut stream: TcpStream, routes: &Mutex<Routes>) {
    let (mut head, mut buf) = (Vec::new(), [0; 1024]);
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => head.extend_from_slice(&buf[..n]),
        }
    }
    let path = String::from_utf8_lossy(&head)
        .split_whitespace()
        .nth(1)
        .unwrap_or("")
        .to_owned();
    let (status, body) = {
        let mut routes = routes.lock().unwrap();
        *routes.hits.entry(path.clone()).or_default() += 1;
        routes.answers.get(&path).cloned().unwrap_or((404, vec![]))
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(&body);
}

/// GitHub's answer for release `tag`, with `assets` downloadable from `base`.
pub fn release(tag: &str, base: &str, assets: &[&str]) -> Value {
    let assets: Vec<Value> = assets
        .iter()
        .map(|name| json!({ "name": name, "browser_download_url": format!("{base}/dl/{name}") }))
        .collect();
    json!({
        "tag_name": tag,
        "body": format!("Notes for {tag}"),
        "html_url": format!("https://github.com/mysbryce/fstack/releases/tag/{tag}"),
        "assets": assets,
    })
}

/// A zip of `files` (name and text), deflated as the release script's is.
pub fn zip_of(files: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, text) in files {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .expect("an entry");
        zip.write_all(text.as_bytes()).expect("its text");
    }
    zip.finish().expect("a zip").into_inner()
}

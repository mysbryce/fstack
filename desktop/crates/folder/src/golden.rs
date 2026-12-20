//! The Rust functions against `fixtures/folder`, which `desktop/tools/folder.ts` writes from the TypeScript in
//! server/folder. Each result is written as JSON and must be the same text the TypeScript's gave, byte for byte.
//! Where a fixture needs a folder, it holds the files or the steps that make it, and the test makes it the same way.

use crate::changes::{Attribution, current, file_diff, inside, list_changes, take_baseline, track};
use crate::collate::{compare, compare_base_numeric, compare_numeric};
use crate::exec::chunks;
use crate::files::{list_dir, list_folders, read_view, real, within};
use crate::git::{GitError, overview, parse_op, show};
use crate::graph::{anchor, find_nodes, load_graph, make_span};
use crate::lsp::{plain, read_messages, to_suggestions};
use crate::testing::{git as plain_git, link_dir, quiet};
use fstack_core::{Baseline, GraphNode, GraphSpan, Owners};
use serde_json::{Map, Value, json};
use std::cmp::Ordering;
use std::fs;
use std::path::Path;

fn fixture(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/folder")
        .join(name);
    serde_json::from_slice(&fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))).unwrap()
}

/// Text of `v` around byte `at`, for a message that shows where two results part.
fn around(v: &str, at: usize) -> String {
    let (from, to) = (at.saturating_sub(70), (at + 110).min(v.len()));
    String::from_utf8_lossy(&v.as_bytes()[from..to]).into_owned()
}

fn same(got: &Value, want: &Value, what: &str) {
    let (g, w) = (
        serde_json::to_string(got).unwrap(),
        serde_json::to_string(want).unwrap(),
    );
    if g != w {
        let at = g.bytes().zip(w.bytes()).take_while(|(a, b)| a == b).count();
        panic!(
            "{what}: the results part at byte {at}\n  rust: ...{}\n  ts  : ...{}",
            around(&g, at),
            around(&w, at)
        );
    }
}

/// `want` cut to the keys the case's result is made of.
fn result_of(want: &Value) -> Value {
    let keep = ["out", "error"];
    Value::Object(
        want.as_object()
            .unwrap()
            .iter()
            .filter(|(k, _)| keep.contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    )
}

fn git_error(e: &GitError) -> Value {
    json!({ "error": { "key": e.key, "params": e.params } })
}

#[test]
fn paths_are_split_to_the_same_groups() {
    for case in fixture("chunks.json").as_array().unwrap() {
        let paths: Vec<String> = serde_json::from_value(case["paths"].clone()).unwrap();
        let got: Vec<&[String]> = chunks(&paths, case["max"].as_u64().unwrap() as usize);
        same(&json!(got), &case["out"], &case["paths"].to_string());
    }
}

#[test]
fn request_bodies_are_read_to_the_same_operations_and_complaints() {
    for case in fixture("parse-op.json").as_array().unwrap() {
        let got = match parse_op(&case["body"]) {
            Ok(op) => json!({ "out": op }),
            Err(e) => git_error(&e),
        };
        same(&got, &result_of(case), &case["body"].to_string());
    }
}

#[test]
fn strings_sort_the_way_localecompare_sorts_them() {
    let c = fixture("collation.json");
    let names: Vec<String> = serde_json::from_value(c["names"].clone()).unwrap();
    let sorted = |cmp: fn(&str, &str) -> Ordering| {
        let mut v = names.clone();
        v.sort_by(|a, b| cmp(a, b));
        json!(v)
    };
    same(&sorted(compare), &c["plain"], "plain");
    same(&sorted(compare_numeric), &c["numeric"], "numeric");
    same(&sorted(compare_base_numeric), &c["baseNumeric"], "base, numeric");
    let pairs = |cmp: fn(&str, &str) -> Ordering| {
        let sign = |o: Ordering| match o {
            Ordering::Less => '<',
            Ordering::Equal => '=',
            Ordering::Greater => '>',
        };
        json!(
            names
                .iter()
                .map(|a| names.iter().map(|b| sign(cmp(a, b))).collect::<String>())
                .collect::<Vec<_>>()
        )
    };
    same(&pairs(compare), &c["pairs"], "pairs");
    same(&pairs(compare_numeric), &c["pairsNumeric"], "numeric pairs");
}

#[test]
fn spans_anchors_and_finds_are_the_same() {
    let g = fixture("graph.json");
    for case in g["spans"].as_array().unwrap() {
        let lines: Vec<String> = serde_json::from_value(case["lines"].clone()).unwrap();
        let (from, to) = (case["from"].as_f64().unwrap(), case["to"].as_f64().unwrap());
        let got = match make_span(case["file"].as_str().unwrap(), &lines, from, to) {
            Ok(span) => json!({ "out": span }),
            Err(message) => json!({ "error": { "message": message } }),
        };
        same(&got, &result_of(case), &format!("lines {from}-{to}"));
    }
    for case in g["anchors"].as_array().unwrap() {
        let span: GraphSpan = serde_json::from_value(case["span"].clone()).unwrap();
        let lines: Option<Vec<String>> = serde_json::from_value(case["lines"].clone()).unwrap();
        same(
            &json!(anchor(&span, lines.as_deref())),
            &case["out"],
            &case["span"].to_string(),
        );
    }
    let nodes: Vec<GraphNode> = serde_json::from_value(g["nodes"].clone()).unwrap();
    for case in g["finds"].as_array().unwrap() {
        let got: Vec<&str> = find_nodes(&nodes, case["query"].as_str().unwrap())
            .iter()
            .map(|n| n.name.as_str())
            .collect();
        same(&json!(got), &case["out"], case["query"].as_str().unwrap());
    }
}

#[test]
fn a_graph_folder_loads_and_saves_the_same_nodes() {
    let loader = &fixture("graph.json")["loader"];
    let dir = tempfile::tempdir().unwrap();
    for (name, text) in loader["tree"].as_object().unwrap() {
        let path = dir.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text.as_str().unwrap()).unwrap();
    }
    same(
        &json!(load_graph(dir.path(), false).unwrap()),
        &loader["loaded"],
        "loaded",
    );
    load_graph(dir.path(), true).unwrap();
    let mut saved = Map::new();
    let mut names: Vec<_> = fs::read_dir(dir.path().join(".fstack/graph"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    for name in names {
        saved.insert(
            name.clone(),
            fs::read_to_string(dir.path().join(".fstack/graph").join(name))
                .unwrap()
                .into(),
        );
    }
    same(&Value::Object(saved), &loader["saved"], "saved");
}

#[test]
fn snippets_suggestions_and_messages_are_the_same() {
    let l = fixture("lsp.json");
    for case in l["plain"].as_array().unwrap() {
        same(
            &json!(plain(case["in"].as_str().unwrap())),
            &case["out"],
            &case["in"].to_string(),
        );
    }
    for case in l["suggestions"].as_array().unwrap() {
        let got = to_suggestions(
            &case["result"],
            case["line"].as_str().unwrap(),
            case["character"].as_u64().unwrap() as usize,
        );
        same(&json!(got), &case["out"], &case["line"].to_string());
    }
    for case in l["messages"].as_array().unwrap() {
        let mut buf = case["input"].as_str().unwrap().as_bytes().to_vec();
        let messages = read_messages(&mut buf);
        same(&json!(messages), &case["messages"], &case["input"].to_string());
        same(&json!(String::from_utf8(buf).unwrap()), &case["rest"], "what is left");
    }
}

/// A path as the fixture writes it: from the folder that holds the workspace and the folder outside it.
fn relative_to(top: &Path, p: Option<&Path>) -> Value {
    match p {
        None => Value::Null,
        Some(p) => json!(
            p.strip_prefix(top)
                .unwrap()
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/")
        ),
    }
}

#[tokio::test]
async fn paths_are_let_in_or_refused_the_same_and_folders_list_the_same() {
    let p = fixture("paths.json");
    let top = tempfile::tempdir().unwrap();
    let (ws, out) = (top.path().join("ws"), top.path().join("out"));
    for (name, text) in p["tree"]["files"].as_object().unwrap() {
        fs::create_dir_all(ws.join(name).parent().unwrap()).unwrap();
        fs::write(ws.join(name), text.as_str().unwrap()).unwrap();
    }
    fs::create_dir(&out).unwrap();
    for (name, text) in p["tree"]["outside"].as_object().unwrap() {
        fs::write(out.join(name), text.as_str().unwrap()).unwrap();
    }
    for (name, to) in p["tree"]["links"].as_object().unwrap() {
        link_dir(&ws.join(name), &crate::js::resolve(&ws, to.as_str().unwrap()));
    }
    plain_git(&ws, &["init", "-q"]);
    let base = real(top.path()).unwrap();
    let sub = |s: &str| {
        s.replace("<ws>", ws.to_str().unwrap())
            .replace("<out>", out.to_str().unwrap())
    };

    for case in p["within"].as_array().unwrap() {
        let rel = case["rel"].as_str().unwrap();
        same(
            &relative_to(&base, within(&ws, &sub(rel)).as_deref()),
            &case["out"],
            &format!("within {rel}"),
        );
    }
    for case in p["inside"].as_array().unwrap() {
        let rel = case["rel"].as_str().unwrap();
        same(&json!(inside(&ws, &sub(rel))), &case["out"], &format!("inside {rel}"));
    }
    for case in p["listDir"].as_array().unwrap() {
        let rel = case["rel"].as_str().unwrap();
        same(
            &json!(list_dir(&ws, rel).await),
            &case["out"],
            &format!("listDir {rel}"),
        );
    }
    for case in p["readView"].as_array().unwrap() {
        let rel = case["rel"].as_str().unwrap();
        let mut got = json!(read_view(&ws, rel));
        // The time a file changed is of the moment: a whole number here, as the fixture has it.
        if let Some(m) = got.get_mut("mtime") {
            *m = json!(0);
        }
        same(&got, &case["out"], &format!("readView {rel}"));
    }
    let folders = list_folders(ws.to_str().unwrap()).unwrap();
    same(
        &json!({ "dirs": folders.dirs, "truncated": folders.truncated }),
        &p["listFolders"],
        "listFolders",
    );
}

/// Runs git for a step of a repository fixture: as one person, on dates the fixture names.
fn step_git(dir: &Path, args: &[&str], date: &str, tolerate: bool) {
    let out = quiet("git")
        .args(["-c", "core.autocrlf=false"])
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "Test User")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test User")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .env("GIT_AUTHOR_DATE", date)
        .env("GIT_COMMITTER_DATE", date)
        .output()
        .unwrap();
    assert!(
        tolerate || out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| a.iter().map(|s| s.as_str().unwrap().to_owned()).collect())
        .unwrap_or_default()
}

#[tokio::test]
async fn a_repository_reads_the_same_in_every_state_the_steps_take_it_through() {
    let repo = fixture("repo.json");
    let top = tempfile::tempdir().unwrap();
    let dir = top.path().join("ws");
    fs::create_dir(&dir).unwrap();
    let mut date = "2024-01-01T00:00:00Z".to_owned();
    let mut baseline: Option<Baseline> = None;
    let mut owners = Owners::new();
    let mut snaps = repo["snaps"].as_array().unwrap().iter();
    for step in repo["steps"].as_array().unwrap() {
        let step = step.as_array().unwrap();
        let rest: Vec<&str> = step[1..].iter().filter_map(Value::as_str).collect();
        match step[0].as_str().unwrap() {
            "git" => step_git(&dir, &rest, &date, false),
            "try" => step_git(&dir, &rest, &date, true),
            "write" => {
                fs::create_dir_all(dir.join(rest[0]).parent().unwrap()).unwrap();
                fs::write(dir.join(rest[0]), rest[1]).unwrap();
            }
            "delete" => fs::remove_file(dir.join(rest[0])).unwrap(),
            "date" => date = rest[0].to_owned(),
            "baseline" => baseline = Some(take_baseline(&dir).await.unwrap()),
            "track" => {
                let active = strings(&step[1]);
                owners = track(&dir, baseline.as_ref().unwrap(), &owners, || active)
                    .await
                    .unwrap();
            }
            "snap" => {
                let want = snaps.next().unwrap();
                let (label, opts) = (step[1].as_str().unwrap(), step.get(2));
                let o = overview(&dir).await;
                let mut refs: Vec<String> = o
                    .log
                    .iter()
                    .take(2)
                    .map(|c| c.sha.clone())
                    .chain(o.stashes.iter().map(|s| s.r#ref.clone()))
                    .collect();
                refs.extend(["--output=x", "stash@{9}", "abc1234567"].map(str::to_owned));
                let mut shows = Map::new();
                for r in &refs {
                    shows.insert(
                        r.clone(),
                        match show(&dir, r).await {
                            Ok(s) => json!({ "out": { "text": s.text, "truncated": s.truncated } }),
                            Err(e) => git_error(&e),
                        },
                    );
                }
                let mut diffs = Map::new();
                for p in strings(&opts.map_or(Value::Null, |o| o["diff"].clone())) {
                    diffs.insert(p.clone(), json!(file_diff(&dir, &p).await.unwrap()));
                }
                let running = strings(&opts.map_or(Value::Null, |o| o["running"].clone()));
                let cur = current(&dir).await.unwrap();
                let (b, ow) = (baseline.clone(), owners.clone());
                let listed = list_changes("golden", &dir, move || Attribution {
                    baseline: b,
                    owners: ow,
                    running,
                })
                .await
                .unwrap();
                let got = json!({
                    "label": label,
                    "overview": o,
                    "current": { "state": cur.state, "files": cur.files },
                    "changes": { "state": listed.state, "files": listed.files, "baselined": listed.baselined },
                    "baseline": baseline,
                    "owners": owners,
                    "diffs": diffs,
                    "shows": shows,
                });
                same(&got, want, label);
            }
            other => panic!("a step the fixture has and this test does not: {other}"),
        }
    }
    assert!(snaps.next().is_none());
    let plain_dir = top.path().join("plain");
    fs::create_dir(&plain_dir).unwrap();
    let cur = current(&plain_dir).await.unwrap();
    let got = json!({ "overview": overview(&plain_dir).await, "current": { "state": cur.state, "files": cur.files } });
    same(&got, &repo["norepo"], "a folder with no repository");
}

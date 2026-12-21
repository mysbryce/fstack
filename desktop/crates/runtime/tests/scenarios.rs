//! The scenarios of desktop/fixtures/runtime, run through this runtime. With `RUNTIME_DIFF_OUT` set, what each one leaves
//! behind (every event of its stream, and the workspace file) is written there, for desktop/tools/runtime-diff.ts to
//! compare with what the Bun runtime leaves behind on the same scenario.

mod common;

use common::{Lab, block_on};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn run(scenario: &Value, out: Option<(&Path, &str)>) {
    let mut lab = Lab::new(scenario["script"].clone());
    lab.start();
    let ws = lab.create(scenario["config"].clone());
    let mut events = lab.rt().subscribe(&ws.id).unwrap();
    for step in scenario["steps"].as_array().unwrap() {
        if let Some([to, text]) = step["send"].as_array().map(Vec::as_slice) {
            lab.rt()
                .send(&ws.id, to.as_str().unwrap(), text.as_str().unwrap(), None, false)
                .unwrap();
        } else if step["settle"] == true {
            lab.settle(&ws.id);
        } else if step["waitReview"] == true {
            lab.wait(&ws.id, "a batch held for review", |s| s.review.is_some());
        } else if step["waitPaused"] == true {
            lab.wait(&ws.id, "the workspace to pause", |s| {
                s.paused
                    && s.sessions
                        .iter()
                        .all(|x| x.status != fstack_core::SessionStatus::Running)
            });
        } else if step["resume"] == true {
            lab.rt().resume(&ws.id).unwrap();
        } else if let Some(approve) = step["review"].as_bool() {
            let id = lab.state(&ws.id).review.expect("a batch is held").id;
            assert!(block_on(lab.rt().review(&ws.id, id, approve, "")).unwrap());
        } else if let Some(n) = step["waitStarted"].as_u64() {
            let file = lab.bin.join(format!("standin-{n}.used"));
            let start = std::time::Instant::now();
            while !file.exists() {
                assert!(start.elapsed().as_secs() < 10, "stand-in rule {n} never ran");
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        } else if step.get("stop").is_some() {
            lab.rt().stop(&ws.id, step["stop"].as_str()).unwrap();
        } else {
            panic!("a step the runner does not know: {step}");
        }
    }
    // Saves wait a moment: what the Bun side is read after.
    std::thread::sleep(std::time::Duration::from_millis(600));
    let mut seen: Vec<Value> = vec![];
    while let Ok(e) = events.try_recv() {
        seen.push(serde_json::to_value(&e).unwrap());
    }
    lab.stop();
    if let Some((dir, name)) = out {
        let file = lab.data.join("workspaces").join(format!("{}.json", ws.id));
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(
            dir.join(format!("{name}.json")),
            json!({ "events": seen, "file": saved, "work": lab.work }).to_string(),
        )
        .unwrap();
    }
}

#[test]
fn every_scenario_settles() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/runtime");
    let out = std::env::var_os("RUNTIME_DIFF_OUT").map(PathBuf::from);
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    assert!(!files.is_empty());
    for file in files {
        let scenario: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        let name = file.file_stem().unwrap().to_string_lossy().into_owned();
        run(&scenario, out.as_deref().map(|d| (d, name.as_str())));
    }
}

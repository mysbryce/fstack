//! The scenarios of desktop/fixtures/runtime, run through the runtime from the first message to the last turn.

mod common;

use common::{Lab, block_on};
use serde_json::Value;
use std::path::PathBuf;

fn run(scenario: &Value) {
    let mut lab = Lab::new(scenario["script"].clone());
    lab.start();
    let ws = lab.create(scenario["config"].clone());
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
    lab.stop();
}

#[test]
fn every_scenario_settles() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/runtime");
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
        run(&scenario);
    }
}

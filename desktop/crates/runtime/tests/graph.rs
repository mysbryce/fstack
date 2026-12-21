//! The code graph follows lines that moved: after a turn and after a save from the editor.

mod common;

use common::{Lab, block_on};
use fstack_core::GraphNode;
use fstack_folder::graph::{make_span, save_node};
use serde_json::json;
use std::path::Path;
use std::time::{Duration, Instant};

const BEFORE: &str = "function total() {\n  return 1;\n}\n";
const AFTER: &str = "// one\n// two\nfunction total() {\n  return 1;\n}\n";

/// A node that names `total`, with its span on the three lines of BEFORE.
fn node_on_total(work: &Path) {
    std::fs::write(work.join("f.ts"), BEFORE).unwrap();
    let lines: Vec<String> = BEFORE.lines().map(str::to_owned).collect();
    let span = make_span("f.ts", &lines, 1.0, 3.0).unwrap();
    let node = GraphNode {
        name: "total".into(),
        knowledge: vec!["Adds things up.".into()],
        spans: vec![span],
        links: vec![],
    };
    save_node(work, &node).unwrap();
}

fn span_of_total(lab: &Lab, id: &str) -> (u32, u32, Option<bool>) {
    let nodes = block_on(lab.rt().graph(id)).unwrap();
    let s = &nodes.iter().find(|n| n.name == "total").unwrap().spans[0];
    (s.from, s.to, s.stale)
}

#[test]
fn a_save_from_the_editor_moves_the_graphs_lines_with_the_code() {
    let mut lab = Lab::new(json!([]));
    lab.start();
    let ws = lab.create(json!({}));
    node_on_total(&lab.work);
    assert_eq!(span_of_total(&lab, &ws.id), (1, 3, None));
    lab.rt().save_file(&ws.id, "f.ts", AFTER, None).unwrap();
    // The saved node file moved too, not only what the page was shown.
    let file = std::fs::read_to_string(lab.work.join(".fstack/graph/total.json")).unwrap();
    assert!(file.contains("\"from\": 3") && file.contains("\"to\": 5"), "{file}");
    assert_eq!(span_of_total(&lab, &ws.id), (3, 5, None));
    lab.stop();
}

#[test]
fn a_turn_that_moved_the_lines_moves_the_graph_file_after_it() {
    let mut lab = Lab::new(json!([
        { "for": "claude", "match": ["[from user]\nedit"], "reply": "Edited.", "delay_ms": 700 },
    ]));
    lab.start();
    let ws = lab.create(json!({}));
    node_on_total(&lab.work);
    let node_file = lab.work.join(".fstack/graph/total.json");
    assert!(std::fs::read_to_string(&node_file).unwrap().contains("\"from\": 1"));

    lab.rt().send(&ws.id, "orchestrator", "edit", None, false).unwrap();
    // The turn is the one that edits: the stand-in is still answering while the file changes.
    lab.wait(&ws.id, "the CLI to start", |_| !lab.calls_of("claude").is_empty());
    std::fs::write(lab.work.join("f.ts"), AFTER).unwrap();
    lab.settle(&ws.id);
    // Read from the file itself: asking the runtime for the graph follows the lines in memory on its own.
    wait_for(
        || std::fs::read_to_string(&node_file).unwrap().contains("\"from\": 3"),
        "the graph file to follow the turn",
    );
    lab.stop();
}

fn wait_for(until: impl Fn() -> bool, what: &str) {
    let start = Instant::now();
    while !until() {
        assert!(start.elapsed() < Duration::from_secs(10), "waited 10 s for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

//! The code graph: one JSON file per node in the workspace folder, so it can be committed with the code.

use crate::changes::inside;
use crate::collate::compare;
use crate::files::within;
use crate::js::{is_space, trim};
use fstack_core::{GraphNode, GraphSpan};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::{cmp::Reverse, fs};

pub const GRAPH_DIR: &str = ".fstack/graph";
/// What .fstack keeps out of git: attachments, not the graph.
pub const FSTACK_IGNORE: &str = "attachments/\n.gitignore\n";

/// `^[a-z0-9][a-z0-9._-]{0,79}$`.
pub fn is_node_name(s: &str) -> bool {
    let ok =
        |c: char, more: bool| c.is_ascii_digit() || c.is_ascii_lowercase() || (more && matches!(c, '.' | '_' | '-'));
    s.len() <= 80 && s.chars().enumerate().all(|(i, c)| ok(c, i > 0)) && !s.is_empty()
}

fn other(msg: String) -> io::Error {
    io::Error::other(msg)
}

/// A text file's lines, or None when it is missing, not a file, or outside the folder.
pub fn read_lines(cwd: &Path, file: &str) -> Option<Vec<String>> {
    let text = fs::read(within(cwd, file)?).ok()?;
    let mut lines: Vec<String> = String::from_utf8_lossy(&text).split('\n').map(str::to_owned).collect();
    if lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    Some(lines)
}

/// A span over lines `from`-`to`, without blank lines at either end. The numbers come from a command line, so they
/// may be anything a user typed.
pub fn make_span(file: &str, lines: &[String], from: f64, to: f64) -> Result<GraphSpan, String> {
    let whole = |n: f64| n.fract() == 0.0;
    if !(whole(from) && whole(to) && from >= 1.0 && to >= from && to <= lines.len() as f64) {
        return Err(format!(
            "lines {from}-{to} are not in {file}, which has {} lines",
            lines.len()
        ));
    }
    let (mut from, mut to) = (from as usize, to as usize);
    while from < to && trim(&lines[from - 1]).is_empty() {
        from += 1;
    }
    while to > from && trim(&lines[to - 1]).is_empty() {
        to -= 1;
    }
    let (head, tail) = (trim(&lines[from - 1]).to_owned(), trim(&lines[to - 1]).to_owned());
    Ok(GraphSpan {
        file: file.to_owned(),
        from: from as u32,
        to: to as u32,
        head,
        tail,
        stale: None,
    })
}

/// The index of the line whose text is `text`, nearest to `near` and not before `min`.
fn nearest(lines: &[String], text: &str, near: i64, min: i64) -> Option<i64> {
    let at = |i: i64| {
        usize::try_from(i)
            .ok()
            .filter(|i| *i < lines.len())
            .filter(|_| i >= min)
    };
    let is = |i: i64| at(i).is_some_and(|i| trim(&lines[i]) == text);
    (0..)
        .take_while(|d| near - d >= min || near + d < lines.len() as i64)
        .find_map(|d| {
            if is(near - d) {
                Some(near - d)
            } else if d != 0 && is(near + d) {
                Some(near + d)
            } else {
                None
            }
        })
}

/// The span where its lines are now: its first line nearest to where it was, its last line after that.
pub fn anchor(span: &GraphSpan, lines: Option<&[String]>) -> GraphSpan {
    let s = GraphSpan {
        stale: None,
        ..span.clone()
    };
    let Some((lines, from)) = lines.and_then(|l| Some((l, nearest(l, &s.head, i64::from(s.from) - 1, 0)?))) else {
        return GraphSpan { stale: Some(true), ..s };
    };
    let length = i64::from(s.to) - i64::from(s.from);
    let to =
        nearest(lines, &s.tail, from + length, from).unwrap_or_else(|| (from + length).min(lines.len() as i64 - 1));
    GraphSpan {
        from: (from + 1) as u32,
        to: (to + 1) as u32,
        ..s
    }
}

/// A whole number that fits a line number, as JSON may spell it (`3` or `3.0`).
fn line_no(v: Option<&Value>) -> Option<u32> {
    let n = v?.as_f64().filter(|n| n.fract() == 0.0)?;
    // shortcut: a line number past u32 is dropped with its span, when a file has 4 billion lines.
    u32::try_from(n as i64).ok()
}

fn parse_node(name: &str, text: &str) -> Option<GraphNode> {
    // A hand-edited file that is not JSON is left out, not lost.
    let o: Value = serde_json::from_str(text).ok().filter(|o: &Value| !o.is_null())?;
    let strs = |v: Option<&Value>| -> Vec<String> {
        v.and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str().map(str::to_owned))
            .collect()
    };
    let spans = o
        .get("spans")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|s| {
            let (from, to) = (line_no(s.get("from")).filter(|f| *f >= 1)?, line_no(s.get("to"))?);
            Some(GraphSpan {
                file: s.get("file")?.as_str()?.to_owned(),
                from,
                to: Some(to).filter(|t| *t >= from)?,
                head: s.get("head")?.as_str()?.to_owned(),
                tail: s.get("tail")?.as_str()?.to_owned(),
                stale: None,
            })
        })
        .collect();
    let links = strs(o.get("links")).into_iter().filter(|l| is_node_name(l)).collect();
    Some(GraphNode {
        name: name.to_owned(),
        knowledge: strs(o.get("knowledge")),
        spans,
        links,
    })
}

/// Every node, its spans moved to where their lines are now. `save`: also write back the spans that moved.
pub fn load_graph(cwd: &Path, save: bool) -> io::Result<Vec<GraphNode>> {
    let Some(dir) = within(cwd, GRAPH_DIR) else {
        return Ok(vec![]);
    };
    let mut files: HashMap<String, Option<Vec<String>>> = HashMap::new();
    let mut nodes = Vec::new();
    for f in fs::read_dir(dir)? {
        let f = f?.file_name().to_string_lossy().into_owned();
        let Some(name) = f.strip_suffix(".json").filter(|n| is_node_name(n)) else {
            continue;
        };
        let Some(full) = within(cwd, &format!("{GRAPH_DIR}/{f}")) else {
            continue;
        };
        let Some(node) = parse_node(name, &String::from_utf8_lossy(&fs::read(full)?)) else {
            continue;
        };
        let spans: Vec<GraphSpan> = node
            .spans
            .iter()
            .map(|s| {
                anchor(
                    s,
                    files
                        .entry(s.file.clone())
                        .or_insert_with(|| read_lines(cwd, &s.file))
                        .as_deref(),
                )
            })
            .collect();
        let moved = spans
            .iter()
            .zip(&node.spans)
            .any(|(s, old)| s.stale.is_none() && (s.from != old.from || s.to != old.to));
        let node = GraphNode { spans, ..node };
        if save && moved {
            save_node(cwd, &node)?;
        }
        nodes.push(node);
    }
    nodes.sort_by(|a, b| compare(&a.name, &b.name));
    Ok(nodes)
}

/// A node's file, its folders made when missing. Nothing on the way may be a link that leads outside the folder.
fn node_file(cwd: &Path, name: &str) -> io::Result<PathBuf> {
    if !is_node_name(name) {
        return Err(other(format!(
            "{name} is not a node name: use lowercase letters, digits, . _ -"
        )));
    }
    let rel = format!("{GRAPH_DIR}/{name}.json");
    let outside = |what: &str| other(format!("{what} leads outside {}", cwd.display()));
    // Each folder is checked before anything is made in it.
    for dir in [".fstack", GRAPH_DIR] {
        if !inside(cwd, dir) {
            return Err(outside(dir));
        }
        fs::create_dir_all(cwd.join(dir))?;
    }
    let link = fs::symlink_metadata(cwd.join(&rel)).is_ok_and(|m| m.is_symlink());
    if !inside(cwd, &rel) || (link && within(cwd, &rel).is_none()) {
        return Err(outside(&rel));
    }
    // fstack once kept all of .fstack out of git; the graph is meant to be committed.
    if let Some(ignore) = within(cwd, ".fstack/.gitignore")
        && fs::read_to_string(&ignore).is_ok_and(|t| t == "*\n")
    {
        fs::write(ignore, FSTACK_IGNORE)?;
    }
    Ok(cwd.join(rel))
}

pub fn save_node(cwd: &Path, node: &GraphNode) -> io::Result<()> {
    #[derive(Serialize)]
    struct File<'a> {
        knowledge: &'a [String],
        spans: Vec<GraphSpan>,
        links: &'a [String],
    }
    let spans = node
        .spans
        .iter()
        .map(|s| GraphSpan {
            stale: None,
            ..s.clone()
        })
        .collect();
    let file = File {
        knowledge: &node.knowledge,
        spans,
        links: &node.links,
    };
    let text = serde_json::to_string_pretty(&file).map_err(io::Error::other)?;
    fs::write(node_file(cwd, &node.name)?, format!("{text}\n"))
}

pub fn remove_node(cwd: &Path, name: &str) -> io::Result<()> {
    match fs::remove_file(node_file(cwd, name)?) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Nodes that match the words in their name, files or knowledge: more words matched first, then name over file over
/// knowledge.
pub fn find_nodes<'a>(nodes: &'a [GraphNode], query: &str) -> Vec<&'a GraphNode> {
    let query = query.to_lowercase();
    let words: Vec<&str> = query.split(is_space).filter(|w| !w.is_empty()).collect();
    if words.is_empty() {
        return nodes.iter().collect();
    }
    let mut scored: Vec<(u32, &GraphNode)> = nodes
        .iter()
        .map(|n| {
            let files = n
                .spans
                .iter()
                .map(|s| s.file.to_lowercase())
                .collect::<Vec<_>>()
                .join(" ");
            let know = n.knowledge.join(" ").to_lowercase();
            let score = words
                .iter()
                .map(|w| {
                    let s = u32::from(n.name.contains(w)) * 4
                        + u32::from(files.contains(w)) * 2
                        + u32::from(know.contains(w));
                    if s > 0 { 10 + s } else { 0 }
                })
                .sum();
            (score, n)
        })
        .filter(|(score, _)| *score > 0)
        .collect();
    scored.sort_by(|(a, an), (b, bn)| Reverse(a).cmp(&Reverse(b)).then_with(|| compare(&an.name, &bn.name)));
    scored.into_iter().map(|(_, n)| n).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(s: &str) -> Vec<String> {
        s.split('\n').map(str::to_owned).collect()
    }

    #[test]
    fn a_span_skips_blank_edge_lines_and_refuses_lines_the_file_does_not_have() {
        let file = lines("a\n\nfunction total() {\n  return 1;\n}\n\nb");
        let span = make_span("x.ts", &file, 2.0, 6.0).unwrap();
        assert_eq!(
            span,
            GraphSpan {
                file: "x.ts".into(),
                from: 3,
                to: 5,
                head: "function total() {".into(),
                tail: "}".into(),
                stale: None
            }
        );
        assert!(
            make_span("x.ts", &file, 5.0, 9.0)
                .unwrap_err()
                .contains("x.ts, which has 7 lines")
        );
        assert!(make_span("x.ts", &file, 0.0, 2.0).is_err() && make_span("x.ts", &file, 1.5, 2.0).is_err());
        assert!(
            make_span("x.ts", &file, f64::NAN, 2.0)
                .unwrap_err()
                .starts_with("lines NaN-2 are not")
        );
    }

    #[test]
    fn a_span_follows_its_lines_when_they_move_and_goes_stale_when_its_first_line_is_gone() {
        let span = make_span("x.ts", &lines("function total() {\n  return 1;\n}"), 1.0, 3.0).unwrap();
        // Two lines above it, and one more line inside it.
        let moved = lines("// a\n// b\nfunction total() {\n  const n = 1;\n  return n;\n}");
        assert_eq!(
            anchor(&span, Some(&moved)),
            GraphSpan {
                from: 3,
                to: 6,
                ..span.clone()
            }
        );
        // The nearest of two copies of its first line wins.
        let twice = lines("function total() {\n}\nx\nx\nx\nfunction total() {\n}");
        assert_eq!(
            anchor(
                &GraphSpan {
                    from: 5,
                    to: 6,
                    ..span.clone()
                },
                Some(&twice)
            )
            .from,
            6
        );
        assert_eq!(anchor(&span, Some(&lines("function sum() {\n}"))).stale, Some(true));
        assert_eq!(anchor(&span, None).stale, Some(true));
        // Found again, it is no longer stale.
        let back = anchor(
            &GraphSpan {
                stale: Some(true),
                ..span
            },
            Some(&lines("function total() {\n}")),
        );
        assert_eq!(back.stale, None);
    }

    #[test]
    fn find_ranks_more_matched_words_first_then_name_over_file_over_knowledge() {
        let node = |name: &str, file: &str, know: &str| GraphNode {
            name: name.into(),
            knowledge: vec![know.into()],
            spans: vec![GraphSpan {
                file: file.into(),
                from: 1,
                to: 1,
                head: String::new(),
                tail: String::new(),
                stale: None,
            }],
            links: vec![],
        };
        let nodes = [
            node("checkout", "src/pay.ts", "charges the cart"),
            node("cart-total", "src/cart.ts", "sums the cart with discounts"),
            node("discount", "src/cart.ts", "percent off"),
        ];
        let names = |q: &str| find_nodes(&nodes, q).iter().map(|n| n.name.clone()).collect::<Vec<_>>();
        assert_eq!(names("cart"), ["cart-total", "discount", "checkout"]);
        assert_eq!(names("cart discounts"), ["cart-total", "discount", "checkout"]);
        assert!(names("nothing").is_empty());
        assert_eq!(names("").len(), 3);
    }

    #[test]
    fn node_names_are_lowercase_words() {
        assert!(is_node_name("a") && is_node_name("cart-total.v2_x") && is_node_name(&"a".repeat(80)));
        assert!(!is_node_name("") && !is_node_name("-a") && !is_node_name("A") && !is_node_name(&"a".repeat(81)));
        assert!(!is_node_name("a b") && !is_node_name("é"));
    }
}

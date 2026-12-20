//! `fgraph`: the command sessions run to read and keep the code graph (`fstack fgraph ...`). Its output, its exit
//! codes and its complaints are those of the Bun script it replaces, down to the words of its argument errors.

use crate::graph::{GRAPH_DIR, find_nodes, is_node_name, load_graph, make_span, read_lines, remove_node, save_node};
use crate::js::{number, relative, resolve, trim};
use fstack_core::{GraphNode, GraphSpan};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "fgraph: the code graph of this folder, in .fstack/graph

  fgraph find [WORDS...]        nodes that match by name, file or knowledge, best first; no words: every node
  fgraph show NODE              one node: what is known, its lines, and its links both ways
  fgraph file PATH [LINE]       the nodes that cover a file, or one line of it
  fgraph add NODE [--file PATH --lines FROM-TO]... [--know TEXT]... [--link NODE]...
                                make a node or add to it; a span replaces the node's span in that file
  fgraph rm NODE [--file PATH]... [--know NUMBER]... [--link NODE]...
                                take those off a node; with no flags, remove the node and links to it
  fgraph check                  save spans whose lines moved; list the nodes whose lines are gone

NODE: lowercase letters, digits, . _ -. Paths are relative to the current folder.";

#[derive(Debug, PartialEq)]
pub struct Out {
    pub out: String,
    pub code: i32,
}

fn ok(out: impl Into<String>) -> Result<Out, String> {
    Ok(Out {
        out: out.into(),
        code: 0,
    })
}

/// The workspace folder: fstack names it; outside fstack, the nearest folder up that has a graph.
fn root() -> PathBuf {
    if let Some(dir) = std::env::var_os("FSTACK_CWD").filter(|d| !d.is_empty()) {
        return dir.into();
    }
    let start = std::env::current_dir().unwrap_or_default();
    start
        .ancestors()
        .find(|d| d.join(GRAPH_DIR).exists())
        .unwrap_or(&start)
        .to_path_buf()
}

fn at(s: &GraphSpan) -> String {
    let to = if s.to > s.from {
        format!("-{}", s.to)
    } else {
        String::new()
    };
    format!(
        "{}:{}{to}{}",
        s.file,
        s.from,
        if s.stale == Some(true) {
            " (stale: its lines are gone)"
        } else {
            ""
        }
    )
}

fn show(node: &GraphNode, nodes: &[GraphNode]) -> String {
    let from: Vec<&str> = nodes
        .iter()
        .filter(|n| n.links.contains(&node.name))
        .map(|n| n.name.as_str())
        .collect();
    let mut out = vec![node.name.clone()];
    out.extend(node.spans.iter().map(|s| format!("  at {}", at(s))));
    out.extend(
        node.knowledge
            .iter()
            .enumerate()
            .map(|(i, k)| format!("  {}. {k}", i + 1)),
    );
    if !node.links.is_empty() {
        let links: Vec<String> = node
            .links
            .iter()
            .map(|l| {
                if nodes.iter().any(|n| &n.name == l) {
                    l.clone()
                } else {
                    format!("{l} (no node)")
                }
            })
            .collect();
        out.push(format!("  links to: {}", links.join(", ")));
    }
    if !from.is_empty() {
        out.push(format!("  linked from: {}", from.join(", ")));
    }
    out.join("\n")
}

fn brief(node: &GraphNode) -> String {
    let mut out = vec![format!(
        "{}  {}",
        node.name,
        node.spans.iter().map(at).collect::<Vec<_>>().join("  ")
    )];
    if let Some(first) = node.knowledge.first().filter(|f| !f.is_empty()) {
        let first = if first.chars().count() > 160 {
            format!("{}…", first.chars().take(159).collect::<String>())
        } else {
            first.clone()
        };
        let more = if node.knowledge.len() > 1 {
            format!(" (+{})", node.knowledge.len() - 1)
        } else {
            String::new()
        };
        out.push(format!("  {first}{more}"));
    }
    if !node.links.is_empty() {
        out.push(format!("  links: {}", node.links.join(", ")));
    }
    out.join("\n")
}

#[derive(Debug, Default)]
struct Args {
    file: Vec<String>,
    lines: Vec<String>,
    know: Vec<String>,
    link: Vec<String>,
    help: bool,
    positionals: Vec<String>,
}

fn unknown(name: &str) -> String {
    format!(
        "Unknown option '{name}'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"{name}\""
    )
}

/// What `util.parseArgs` makes of the arguments, with its messages as Bun words them.
fn parse_args(argv: &[String]) -> Result<Args, String> {
    let mut a = Args::default();
    let mut rest = argv.iter();
    while let Some(arg) = rest.next() {
        if arg == "--" {
            a.positionals.extend(rest.by_ref().cloned());
        } else if let Some(long) = arg.strip_prefix("--") {
            let (name, inline) = long.split_once('=').map_or((long, None), |(n, v)| (n, Some(v)));
            let list = match name {
                "help" if inline.is_some() => return Err("Option '-h, --help' does not take an argument".into()),
                "help" => {
                    a.help = true;
                    continue;
                }
                "file" => &mut a.file,
                "lines" => &mut a.lines,
                "know" => &mut a.know,
                "link" => &mut a.link,
                _ => return Err(unknown(&format!("--{name}"))),
            };
            let value = match inline {
                Some(v) => v.to_owned(),
                // A value may start with a dash only after "=": the bare dash is a value too.
                None => match rest.next() {
                    Some(v) if v == "-" || !v.starts_with('-') => v.clone(),
                    Some(_) => {
                        return Err(format!(
                            "Option '--{name}' argument is ambiguous.\nDid you forget to specify the option argument for '--{name}'?\nTo specify an option argument starting with a dash use '--{name}=-XYZ'."
                        ));
                    }
                    None => return Err(format!("Option '--{name} <value>' argument missing")),
                },
            };
            list.push(value);
        } else if arg.starts_with('-') && arg != "-" {
            for c in arg.chars().skip(1) {
                match c {
                    'h' => a.help = true,
                    // A lone `-x` is named with its dash, one in a group without.
                    _ if arg.chars().count() == 2 => return Err(unknown(arg)),
                    _ => return Err(unknown(&c.to_string())),
                }
            }
        } else {
            a.positionals.push(arg.clone());
        }
    }
    Ok(a)
}

/// Runs one command in the workspace folder `cwd`. The text is what it prints; an error is what `fgraph:` complains of.
pub fn run_in(cwd: &Path, argv: &[String]) -> Result<Out, String> {
    let args = parse_args(argv)?;
    let mut pos = args.positionals.iter().map(String::as_str);
    let (cmd, name, rest) = (pos.next(), pos.next(), pos.collect::<Vec<_>>());
    let Some(cmd) = cmd.filter(|_| !args.help) else {
        return ok(USAGE);
    };
    // A path as the session wrote it, relative to where it runs, becomes one relative to the workspace folder.
    let rel = |p: &str| {
        let r = relative(cwd, &resolve(Path::new(""), p));
        if r.is_empty() || r == ".." || r.starts_with("../") || Path::new(&r).is_absolute() {
            return Err(format!("{p} is not inside {}", cwd.display()));
        }
        Ok(r)
    };
    let nodes = load_graph(cwd, cmd == "check").map_err(|e| e.to_string())?;
    let node_named = |n: Option<&str>| match n.filter(|n| is_node_name(n)) {
        Some(n) => Ok(nodes.iter().find(|x| x.name == n)),
        None => Err(format!("give a node name: lowercase letters, digits, . _ -\n\n{USAGE}")),
    };
    let saved = |r: std::io::Result<()>| r.map_err(|e| e.to_string());

    match cmd {
        "find" => {
            if nodes.is_empty() {
                return ok(format!(
                    "No code graph yet in {}. Add nodes with fgraph add.",
                    cwd.display()
                ));
            }
            let words: Vec<&str> = name.into_iter().chain(rest).filter(|w| !w.is_empty()).collect();
            let found = find_nodes(&nodes, &words.join(" "));
            ok(if found.is_empty() {
                "No node matches.".to_owned()
            } else {
                found.iter().take(20).map(|n| brief(n)).collect::<Vec<_>>().join("\n")
            })
        }
        "show" => {
            let node =
                node_named(name)?.ok_or_else(|| format!("no node {}: fgraph find lists them", name.unwrap_or("")))?;
            ok(show(node, &nodes))
        }
        "file" => {
            let Some(name) = name.filter(|n| !n.is_empty()) else {
                return Err(format!("give a path\n\n{USAGE}"));
            };
            let file = rel(name)?;
            let line = rest.first().filter(|l| !l.is_empty()).map(|l| number(l));
            let hits: Vec<String> = nodes
                .iter()
                .filter(|n| {
                    n.spans
                        .iter()
                        .any(|s| s.file == file && line.is_none_or(|l| f64::from(s.from) <= l && l <= f64::from(s.to)))
                })
                .map(brief)
                .collect();
            let shown = line
                .filter(|l| *l != 0.0 && !l.is_nan())
                .map_or(String::new(), |l| format!(":{l}"));
            ok(if hits.is_empty() {
                format!("No node covers {file}{shown}.")
            } else {
                hits.join("\n")
            })
        }
        "add" => {
            let mut node = match node_named(name)? {
                Some(n) => n.clone(),
                None => GraphNode {
                    name: name.unwrap_or("").to_owned(),
                    knowledge: vec![],
                    spans: vec![],
                    links: vec![],
                },
            };
            if args.file.len() != args.lines.len() {
                return Err("give one --lines FROM-TO for each --file".into());
            }
            if args.file.is_empty() && args.know.is_empty() && args.link.is_empty() {
                return Err("add needs --file and --lines, --know or --link".into());
            }
            for (f, range) in args.file.iter().zip(&args.lines) {
                let file = rel(f)?;
                let lines =
                    read_lines(cwd, &file).ok_or_else(|| format!("{file} is not a text file in {}", cwd.display()))?;
                let mut ends = range.split('-').map(number);
                let from = ends.next().unwrap_or(f64::NAN);
                let span = make_span(&file, &lines, from, ends.next().unwrap_or(from))?;
                node.spans.retain(|s| s.file != file);
                node.spans.push(span);
            }
            for k in args.know.iter().map(|k| trim(k)).filter(|k| !k.is_empty()) {
                if !node.knowledge.iter().any(|x| x == k) {
                    node.knowledge.push(k.to_owned());
                }
            }
            for l in &args.link {
                if !is_node_name(l) || *l == node.name {
                    return Err(format!("--link {l}: give another node's name"));
                }
                if !node.links.contains(l) {
                    node.links.push(l.clone());
                }
            }
            saved(save_node(cwd, &node))?;
            let all: Vec<GraphNode> = nodes
                .iter()
                .filter(|n| n.name != node.name)
                .cloned()
                .chain([node.clone()])
                .collect();
            let missing: Vec<&str> = node
                .links
                .iter()
                .filter(|l| !all.iter().any(|n| &n.name == *l))
                .map(String::as_str)
                .collect();
            let note = if missing.is_empty() {
                String::new()
            } else {
                format!("\nnote: no node yet for {}", missing.join(", "))
            };
            ok(format!("{}{note}", show(&node, &all)))
        }
        "rm" => {
            let node =
                node_named(name)?.ok_or_else(|| format!("no node {}: fgraph find lists them", name.unwrap_or("")))?;
            if args.file.is_empty() && args.know.is_empty() && args.link.is_empty() {
                saved(remove_node(cwd, &node.name))?;
                // Links to it would lead nowhere.
                for n in nodes.iter().filter(|x| x.links.contains(&node.name)) {
                    let links = n.links.iter().filter(|l| **l != node.name).cloned().collect();
                    saved(save_node(cwd, &GraphNode { links, ..n.clone() }))?;
                }
                return ok(format!("removed {}", node.name));
            }
            let files: Vec<String> = args.file.iter().map(|f| rel(f)).collect::<Result<_, _>>()?;
            let drop: Vec<f64> = args.know.iter().map(|k| number(k)).collect();
            for n in &drop {
                if !(*n >= 1.0 && *n <= node.knowledge.len() as f64) {
                    return Err(format!("--know {n}: {} has {}", node.name, node.knowledge.len()));
                }
            }
            let next = GraphNode {
                name: node.name.clone(),
                spans: node
                    .spans
                    .iter()
                    .filter(|s| !files.contains(&s.file))
                    .cloned()
                    .collect(),
                knowledge: node
                    .knowledge
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| !drop.contains(&((i + 1) as f64)))
                    .map(|(_, k)| k.clone())
                    .collect(),
                links: node.links.iter().filter(|l| !args.link.contains(l)).cloned().collect(),
            };
            saved(save_node(cwd, &next))?;
            ok(show(&next, &nodes))
        }
        "check" => {
            let stale: Vec<&GraphNode> = nodes
                .iter()
                .filter(|n| n.spans.iter().any(|s| s.stale == Some(true)))
                .collect();
            if stale.is_empty() {
                return ok(format!("All {} nodes match their lines.", nodes.len()));
            }
            let head = "These nodes cover lines that are gone. Fix each: fgraph add NODE --file PATH --lines FROM-TO for where it is now, fgraph rm NODE --file PATH, or fgraph rm NODE.";
            let out = std::iter::once(head.to_owned())
                .chain(stale.iter().map(|n| show(n, &nodes)))
                .collect::<Vec<_>>()
                .join("\n");
            Ok(Out { out, code: 1 })
        }
        _ => Err(format!("unknown command {cmd}\n\n{USAGE}")),
    }
}

/// `fstack fgraph ARGS`: the output on stdout, a complaint on stderr and exit code 2.
pub fn main(args: &[String]) -> ExitCode {
    use std::io::Write;
    match run_in(&root(), args) {
        Ok(Out { out, code }) => {
            let _ = writeln!(std::io::stdout(), "{out}");
            ExitCode::from(code as u8)
        }
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "fgraph: {e}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn fg(cwd: &Path, args: &[&str]) -> Result<Out, String> {
        run_in(cwd, &args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>())
    }

    fn out(cwd: &Path, args: &[&str]) -> String {
        fg(cwd, args).unwrap().out
    }

    #[test]
    fn adds_shows_finds_follows_moved_lines_and_removes_nodes_with_the_links_to_them() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path();
        // Relative paths are taken from where the command runs, so give it the real one, as a session would.
        let cwd = &crate::files::real(cwd).unwrap();
        fs::create_dir(cwd.join("src")).unwrap();
        let file = cwd.join("src").join("cart.ts");
        fs::write(&file, "export function total() {\n  return 1;\n}\n").unwrap();
        // An older fstack ignored all of .fstack.
        fs::create_dir(cwd.join(".fstack")).unwrap();
        fs::write(cwd.join(".fstack/.gitignore"), "*\n").unwrap();
        let f = file.to_str().unwrap();
        assert!(out(cwd, &["find"]).contains("No code graph yet"));
        let added = out(
            cwd,
            &[
                "add",
                "cart-total",
                "--file",
                f,
                "--lines",
                "1-3",
                "--know",
                "Sums the cart",
                "--link",
                "pay",
            ],
        );
        assert!(added.contains("at src/cart.ts:1-3") && added.contains("no node yet for pay"));
        assert_eq!(
            fs::read_to_string(cwd.join(".fstack/.gitignore")).unwrap(),
            "attachments/\n.gitignore\n"
        );
        out(cwd, &["add", "pay", "--know", "Charges the card"]);
        out(
            cwd,
            &["add", "cart-total", "--know", "Sums the cart", "--know", "Rounds down"],
        );
        assert!(out(cwd, &["show", "cart-total"]).contains("1. Sums the cart\n  2. Rounds down"));
        assert!(out(cwd, &["show", "pay"]).contains("linked from: cart-total"));
        assert!(out(cwd, &["find", "sums"]).starts_with("cart-total  src/cart.ts:1-3"));
        assert!(out(cwd, &["file", f, "2"]).contains("cart-total"));
        assert!(out(cwd, &["file", f, "9"]).contains("No node covers"));

        fs::write(&file, "// note\n\nexport function total() {\n  return 1;\n}\n").unwrap();
        assert_eq!(
            fg(cwd, &["check"]),
            Ok(Out {
                out: "All 2 nodes match their lines.".into(),
                code: 0
            })
        );
        let saved: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(cwd.join(".fstack/graph/cart-total.json")).unwrap()).unwrap();
        assert_eq!(
            (saved["spans"][0]["from"].as_u64(), saved["spans"][0]["to"].as_u64()),
            (Some(3), Some(5))
        );

        fs::write(&file, "export const total = 1;\n").unwrap();
        let stale = fg(cwd, &["check"]).unwrap();
        assert_eq!(stale.code, 1);
        assert!(stale.out.contains("src/cart.ts:3-5 (stale"));
        assert_eq!(
            load_graph(cwd, false)
                .unwrap()
                .iter()
                .find(|n| n.name == "cart-total")
                .unwrap()
                .spans[0]
                .stale,
            Some(true)
        );

        assert!(out(cwd, &["rm", "cart-total", "--know", "1"]).contains("1. Rounds down"));
        assert!(
            fg(cwd, &["rm", "cart-total", "--know", "5"])
                .unwrap_err()
                .contains("has 1")
        );
        out(cwd, &["rm", "pay"]);
        let left: Vec<_> = load_graph(cwd, false)
            .unwrap()
            .into_iter()
            .map(|n| (n.name, n.links))
            .collect();
        assert_eq!(left, [("cart-total".to_owned(), vec![])]);
        assert!(
            fg(cwd, &["add", "Bad Name", "--know", "x"])
                .unwrap_err()
                .contains("node name")
        );
        let elsewhere = std::env::temp_dir().join("elsewhere.ts");
        assert!(
            fg(
                cwd,
                &["add", "x", "--file", elsewhere.to_str().unwrap(), "--lines", "1"]
            )
            .unwrap_err()
            .contains("not inside")
        );
    }

    #[test]
    fn arguments_are_read_and_refused_as_util_parseargs_does() {
        let args = |a: &[&str]| parse_args(&a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>());
        let p = args(&["add", "n", "--file=a", "--file", "-", "-h", "--", "--file"]).unwrap();
        assert_eq!(
            (p.file, p.help, p.positionals),
            (
                vec!["a".into(), "-".into()],
                true,
                vec!["add".into(), "n".into(), "--file".into()]
            )
        );
        assert!(
            args(&["--foo"])
                .unwrap_err()
                .starts_with("Unknown option '--foo'. To specify a positional argument")
        );
        assert!(args(&["-hx"]).unwrap_err().starts_with("Unknown option 'x'."));
        assert!(args(&["-x"]).unwrap_err().starts_with("Unknown option '-x'."));
        assert!(
            args(&["--file", "-b"])
                .unwrap_err()
                .starts_with("Option '--file' argument is ambiguous.\n")
        );
        assert_eq!(
            args(&["--know"]).unwrap_err(),
            "Option '--know <value>' argument missing"
        );
        assert_eq!(
            args(&["--help=1"]).unwrap_err(),
            "Option '-h, --help' does not take an argument"
        );
        assert_eq!(
            fg(Path::new("."), &[]),
            Ok(Out {
                out: USAGE.into(),
                code: 0
            })
        );
    }
}

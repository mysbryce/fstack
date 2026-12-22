//! The symbols of a workspace's code: every function, type and other definition, with what it calls and uses. The files
//! are parsed here each time (tree-sitter, with the queries each grammar brings), so nothing of it is saved or goes stale.

use crate::files::list_files;
use fstack_core::{GraphNode, GraphSpan};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::Path;
use tree_sitter::{Language, Node, Parser, Query, QueryCursor, StreamingIterator as _};

/// Larger files are generated or data.
const MAX_FILE: u64 = 1_000_000;
const MAX_TEXT: usize = 240;

/// One definition, or a whole file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Symbol {
    pub name: String,
    /// The type or module it is defined in, if any.
    pub owner: String,
    /// `function`, `method`, `class`, `interface`, `type`, `module`, `macro`, `constant`, `field` or `file`.
    pub kind: String,
    pub file: String,
    pub from: u32,
    pub to: u32,
    /// Its first line as the code has it, up to its body.
    pub sig: String,
    /// The first paragraph of the comment above it.
    pub doc: String,
    /// The symbol around it: a method's type, or the file.
    pub parent: Option<usize>,
    /// What it calls and what types it uses.
    pub calls: Vec<Link>,
    pub uses: Vec<Link>,
    /// Code that tests the rest, by where it is.
    pub test: bool,
}

/// Another symbol, by index, and the line that names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Link {
    pub to: usize,
    pub line: u32,
}

impl Symbol {
    /// `Type.method`, or the name alone.
    pub fn full(&self) -> String {
        if self.owner.is_empty() {
            self.name.clone()
        } else {
            format!("{}.{}", self.owner, self.name)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CodeMap {
    pub symbols: Vec<Symbol>,
    /// Calls that could be to more than one definition of that name, which are on no symbol.
    pub unsure: HashMap<String, u32>,
}

impl CodeMap {
    /// What calls or uses each symbol: `to` is the one that does, and `line` is in its file.
    pub fn used_by(&self) -> Vec<Vec<Link>> {
        let mut by = vec![Vec::new(); self.symbols.len()];
        for (i, s) in self.symbols.iter().enumerate() {
            for l in s.calls.iter().chain(&s.uses) {
                by[l.to].push(Link { to: i, line: l.line });
            }
        }
        by
    }

    /// Symbols that hold the words in their name, file, signature or comment: code before its tests, more words first, then
    /// name over file over the rest, then the most used. `every`: only those that hold all the words.
    pub fn find(&self, query: &str, every: bool) -> Vec<usize> {
        let query = query.to_lowercase().replace("::", ".");
        let words: Vec<&str> = query.split_whitespace().collect();
        let used = self.used_by();
        let mut scored: Vec<(u32, usize)> = self
            .symbols
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                let (name, full, file) = (s.name.to_lowercase(), s.full().to_lowercase(), s.file.to_lowercase());
                let rest = format!("{} {}", s.sig, s.doc).to_lowercase();
                let scores = words
                    .iter()
                    .map(|w| match () {
                        _ if name == *w || full == *w => 18,
                        _ if name.starts_with(w) => 15,
                        _ if full.contains(w) => 14,
                        _ if file.contains(w) => 12,
                        _ if rest.contains(w) => 11,
                        _ => 0,
                    })
                    .collect::<Vec<u32>>();
                let held = if every {
                    scores.iter().all(|s| *s > 0)
                } else {
                    scores.iter().any(|s| *s > 0)
                };
                held.then_some((scores.iter().sum::<u32>(), i))
            })
            .collect();
        scored.sort_by_key(|&(score, i)| {
            (
                self.symbols[i].test,
                std::cmp::Reverse(score),
                std::cmp::Reverse(used[i].len()),
                i,
            )
        });
        scored.into_iter().map(|(_, i)| i).collect()
    }

    /// The innermost symbol over a line of a file.
    pub fn at(&self, file: &str, line: u32) -> Option<usize> {
        let over = |s: &Symbol| s.file == file && s.from <= line && line <= s.to;
        (0..self.symbols.len())
            .filter(|&i| over(&self.symbols[i]))
            .min_by_key(|&i| (self.symbols[i].to - self.symbols[i].from, std::cmp::Reverse(i)))
    }

    /// The symbols a node's lines hold, but not those inside another of them.
    pub fn covered(&self, node: &GraphNode) -> Vec<usize> {
        let inside = |i: usize| {
            let s = &self.symbols[i];
            let holds = |x: &GraphSpan| x.file == s.file && x.from <= s.from && s.to <= x.to;
            s.kind != "file" && node.spans.iter().any(holds)
        };
        (0..self.symbols.len())
            .filter(|&i| inside(i) && !self.symbols[i].parent.is_some_and(inside))
            .collect()
    }

    /// The symbols of that name, alone or with its type before it.
    pub fn named(&self, name: &str) -> Vec<usize> {
        let name = name.trim_end_matches("()").replace("::", ".");
        (0..self.symbols.len())
            .filter(|&i| self.symbols[i].name == name || self.symbols[i].full() == name)
            .collect()
    }
}

struct Lang {
    /// A call reaches only definitions of its own family.
    family: &'static str,
    exts: &'static [&'static str],
    language: fn() -> Language,
    tags: &'static [&'static str],
}

const RUST: &str = "
(call_expression function: (scoped_identifier name: (identifier) @name)) @reference.call
(call_expression function: (generic_function function: (identifier) @name)) @reference.call
(call_expression function: (generic_function function: (scoped_identifier name: (identifier) @name))) @reference.call
(token_tree (identifier) @name . (token_tree)) @reference.call
(const_item name: (identifier) @name) @definition.constant
(static_item name: (identifier) @name) @definition.constant
(function_signature_item name: (identifier) @name) @definition.method
(type_identifier) @name @reference.type";
const JSX: &str = "
(jsx_opening_element name: (identifier) @name) @reference.class
(jsx_self_closing_element name: (identifier) @name) @reference.class";
const TS: &str = "
(type_alias_declaration name: (type_identifier) @name) @definition.type
(enum_declaration name: (identifier) @name) @definition.class
(type_identifier) @name @reference.type";
const JAVA: &str = "
(enum_declaration name: (identifier) @name) @definition.class
(record_declaration name: (identifier) @name) @definition.class
(constructor_declaration name: (identifier) @name) @definition.method
(type_identifier) @name @reference.type";
const C: &str = "
(call_expression function: (identifier) @name) @reference.call
(call_expression function: (field_expression field: (field_identifier) @name)) @reference.call
(type_identifier) @name @reference.type";
const CPP: &str = "
(call_expression function: (qualified_identifier name: (identifier) @name)) @reference.call";
const CSHARP: &str = "
(struct_declaration name: (identifier) @name) @definition.class
(enum_declaration name: (identifier) @name) @definition.class
(record_declaration name: (identifier) @name) @definition.class
(constructor_declaration name: (identifier) @name) @definition.method
(invocation_expression function: (identifier) @name) @reference.call";
const PHP: &str = "
(enum_declaration name: (name) @name) @definition.class
(function_call_expression function: (name) @name) @reference.call
(object_creation_expression (name) @name) @reference.class";
const LUAU: &str = "
(type_definition name: (identifier) @name) @definition.type";

const LANGS: &[Lang] = &[
    Lang {
        family: "rust",
        exts: &["rs"],
        language: || tree_sitter_rust::LANGUAGE.into(),
        tags: &[tree_sitter_rust::TAGS_QUERY, RUST],
    },
    Lang {
        family: "js",
        exts: &["js", "jsx", "mjs", "cjs"],
        language: || tree_sitter_javascript::LANGUAGE.into(),
        tags: &[tree_sitter_javascript::TAGS_QUERY, JSX],
    },
    Lang {
        family: "js",
        exts: &["ts", "mts", "cts"],
        language: || tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        tags: &[
            tree_sitter_javascript::TAGS_QUERY,
            tree_sitter_typescript::TAGS_QUERY,
            TS,
        ],
    },
    Lang {
        family: "js",
        exts: &["tsx"],
        language: || tree_sitter_typescript::LANGUAGE_TSX.into(),
        tags: &[
            tree_sitter_javascript::TAGS_QUERY,
            tree_sitter_typescript::TAGS_QUERY,
            TS,
            JSX,
        ],
    },
    Lang {
        family: "python",
        exts: &["py", "pyi"],
        language: || tree_sitter_python::LANGUAGE.into(),
        tags: &[tree_sitter_python::TAGS_QUERY],
    },
    Lang {
        family: "go",
        exts: &["go"],
        language: || tree_sitter_go::LANGUAGE.into(),
        tags: &[tree_sitter_go::TAGS_QUERY],
    },
    Lang {
        family: "java",
        exts: &["java"],
        language: || tree_sitter_java::LANGUAGE.into(),
        tags: &[tree_sitter_java::TAGS_QUERY, JAVA],
    },
    Lang {
        family: "c",
        exts: &["c", "h"],
        language: || tree_sitter_c::LANGUAGE.into(),
        tags: &[tree_sitter_c::TAGS_QUERY, C],
    },
    Lang {
        family: "c",
        exts: &["cc", "cpp", "cxx", "hh", "hpp", "hxx"],
        language: || tree_sitter_cpp::LANGUAGE.into(),
        tags: &[tree_sitter_cpp::TAGS_QUERY, C, CPP],
    },
    Lang {
        family: "csharp",
        exts: &["cs"],
        language: || tree_sitter_c_sharp::LANGUAGE.into(),
        tags: &[tree_sitter_c_sharp::TAGS_QUERY, CSHARP],
    },
    Lang {
        family: "php",
        exts: &["php"],
        language: || tree_sitter_php::LANGUAGE_PHP.into(),
        tags: &[tree_sitter_php::TAGS_QUERY, PHP],
    },
    Lang {
        family: "ruby",
        exts: &["rb"],
        language: || tree_sitter_ruby::LANGUAGE.into(),
        tags: &[tree_sitter_ruby::TAGS_QUERY],
    },
    Lang {
        family: "lua",
        exts: &["lua"],
        language: || tree_sitter_lua::LANGUAGE.into(),
        tags: &[tree_sitter_lua::TAGS_QUERY],
    },
    Lang {
        family: "lua",
        exts: &["luau"],
        language: || tree_sitter_luau::LANGUAGE.into(),
        // Luau's grammar grew out of Lua's and brings no query of its own.
        tags: &[tree_sitter_lua::TAGS_QUERY, LUAU],
    },
];

fn lang_of(file: &str) -> Option<usize> {
    let ext = Path::new(file).extension()?.to_str()?;
    LANGS.iter().position(|l| l.exts.contains(&ext))
}

/// A name used in a file, and where.
struct Ref {
    name: String,
    of: Before,
    call: bool,
    line: u32,
    /// The definition it is in, by its place in the file's list, or the type an `impl` is for.
    within: Result<usize, String>,
}

/// What stands before a name.
enum Before {
    Nothing,
    /// `A::b`: a type or a module.
    Path(String),
    /// `a.b`: how the value was reached, from the name back, or nothing for one that says nothing of its type.
    Value(Vec<Step>),
}

enum Step {
    /// A variable or a field.
    Name(String),
    /// A call of that function, of the type before it if one is written.
    Call(String, String),
}

/// What one file gives, before names are matched across files.
struct Parsed {
    defs: Vec<Symbol>,
    refs: Vec<Ref>,
    /// The types a variable, parameter or field of that name is given in the file.
    typed: HashMap<String, HashSet<String>>,
    /// The other words of the import that brings each name in: they say which file it is from.
    imports: HashMap<String, HashSet<String>>,
    /// Every word of the file: a file that never names a type does not call its methods.
    words: HashSet<String>,
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `B` of `a::B<T>` and of `*B`; nothing for `b()` or `b[0]`.
fn last_word(text: &str) -> &str {
    let mut text = text.trim_end();
    if text.ends_with('>') {
        let mut open = 0;
        let start = text.char_indices().rev().find(|(_, c)| {
            open += i32::from(*c == '>') - i32::from(*c == '<');
            open == 0
        });
        text = start.map_or("", |(i, _)| text[..i].trim_end().trim_end_matches("::"));
    }
    let start = text
        .rfind(|c| !is_word(c))
        .map_or(0, |i| i + text[i..].chars().next().map_or(1, char::len_utf8));
    &text[start..]
}

/// The word before a name, joined to it by colons (true) or by a dot.
fn qualifier<'a>(src: &'a str, name: &Node, lua: bool) -> Option<(&'a str, bool)> {
    let before = &src[..name.start_byte()];
    if let Some(of) = before.strip_suffix("::") {
        return Some((last_word(of), true));
    }
    let of = before
        .strip_suffix("->")
        .or_else(|| before.strip_suffix("?."))
        .or_else(|| before.strip_suffix('.').filter(|b| !b.ends_with('.')))
        .or_else(|| before.strip_suffix(':').filter(|_| lua))?;
    Some((last_word(of), false))
}

fn is_call(n: &Node) -> bool {
    n.kind().contains("call") || n.kind().contains("invocation")
}

/// How the value before a dot was reached, from the dot back: `rt()` then `lab` for `lab.rt().send()`.
fn steps(src: &str, name: &Node, lua: bool) -> Vec<Step> {
    let mut steps = Vec::new();
    let mut at = name
        .parent()
        .and_then(|p| p.named_child(0))
        .filter(|n| n.id() != name.id());
    while let Some(n) = at.filter(|_| steps.len() < 12) {
        let last = n.named_child(n.named_child_count().saturating_sub(1) as u32);
        at = if n.named_child_count() == 0 {
            steps.push(Step::Name(src[n.byte_range()].to_owned()));
            None
        } else if is_call(&n) {
            let called = n
                .child_by_field_name("name")
                .or_else(|| n.child_by_field_name("method"));
            let what = called.or_else(|| n.named_child(0)).unwrap_or(n);
            // `a.b::<T>` ends in its type arguments.
            let what = what.child_by_field_name("function").unwrap_or(what);
            let f = match what.named_child(what.named_child_count().saturating_sub(1) as u32) {
                Some(last) => last,
                None => what,
            };
            let of = qualifier(src, &f, lua)
                .filter(|(_, path)| *path)
                .map_or("", |(of, _)| of);
            steps.push(Step::Call(of.to_owned(), src[f.byte_range()].to_owned()));
            let more = if called.is_some() {
                n.named_child(0)
            } else {
                what.named_child(0)
            };
            more.filter(|m| m.id() != f.id() && of.is_empty())
        } else if let Some(field) = last.filter(|l| l.kind().contains("identifier") && n.named_child_count() == 2) {
            steps.push(Step::Name(src[field.byte_range()].to_owned()));
            n.named_child(0)
        } else {
            // `(a)`, `a?`, `await a`, `&a`.
            n.named_child(0).filter(|_| n.named_child_count() == 1)
        };
    }
    steps
}

fn types_in(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c| !is_word(c))
        .filter(|w| w.starts_with(char::is_uppercase))
}

/// `x: T`, `x = T::new()`, `x = new T()` and `x := T{}` give `x` the type.
fn typed(src: &str) -> HashMap<String, HashSet<String>> {
    let mut typed: HashMap<String, HashSet<String>> = HashMap::new();
    for (i, sep) in src.match_indices([':', '=']) {
        let (before, after) = (src[..i].trim_end_matches([' ', '?', '!', ':']), &src[i + sep.len()..]);
        if after.starts_with([':', '=', '>']) || src[..i].ends_with([':', '=', '<', '>', '!']) && sep == ":" {
            continue;
        }
        let name = last_word(before);
        if name.is_empty() {
            continue;
        }
        let end = after.find([',', ')', ';', '{', '\n', '|', '=']).unwrap_or(after.len());
        let after = &after[..end];
        let found: Vec<&str> = if sep == ":" {
            types_in(after).collect()
        } else {
            // Of a value only what it starts with: `T::new(U)` is a T.
            let value = after
                .trim_start()
                .trim_start_matches(['&', '*'])
                .trim_start_matches("new ");
            let start = value.find(|c: char| !is_word(c) && c != ':').unwrap_or(value.len());
            types_in(&value[..start]).take(1).collect()
        };
        if !found.is_empty() {
            typed
                .entry(name.to_owned())
                .or_default()
                .extend(found.into_iter().map(str::to_owned));
        }
    }
    typed
}

fn short(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() > MAX_TEXT {
        format!("{}…", text.chars().take(MAX_TEXT - 1).collect::<String>())
    } else {
        text
    }
}

fn signature(src: &str, def: &Node) -> String {
    let text = match def.child_by_field_name("body") {
        Some(body) => &src[def.start_byte()..body.start_byte()],
        None => src[def.byte_range()].lines().next().unwrap_or(""),
    };
    // A signature over several lines reads as one.
    short(text.trim_end().trim_end_matches(['{', ':', '=']))
        .replace("( ", "(")
        .replace(", )", ")")
}

/// The first paragraph of the comment right above a definition, or of a Python docstring.
fn doc(src: &str, def: &Node) -> String {
    let mut lines: Vec<&str> = Vec::new();
    // `export function ...`: the comment is above the export.
    let mut below = match def.parent() {
        Some(p) if p.kind().contains("export") || p.kind() == "decorated_definition" => p,
        _ => *def,
    };
    while let Some(n) = below.prev_sibling() {
        let near = below.start_position().row.saturating_sub(n.end_position().row) <= 1;
        if n.kind().contains("comment") && near {
            lines.extend(src[n.byte_range()].lines().rev());
        } else if !n.kind().contains("attribute") {
            break;
        }
        below = n;
    }
    lines.reverse();
    if lines.is_empty()
        && let Some(first) = def.child_by_field_name("body").and_then(|b| b.named_child(0))
        && first.kind() == "expression_statement"
        && let Some(text) = first.named_child(0).filter(|t| t.kind() == "string")
    {
        lines = src[text.byte_range()].trim_matches(['"', '\'']).lines().collect();
    }
    let words = lines
        .into_iter()
        .map(|l| {
            l.trim()
                .trim_start_matches(['/', '*', '!', '#', '-'])
                .trim_end_matches("*/")
                .trim()
        })
        .skip_while(|l| l.is_empty())
        .take_while(|l| !l.is_empty() && !l.starts_with('@'))
        .collect::<Vec<_>>();
    short(&words.join(" "))
}

/// The type or module a definition is in, by the code around it or by its own name (`M.f`, Go's receiver).
fn owner(src: &str, def: &Node, name: &Node, lua: bool) -> String {
    if let Some((of, _)) = qualifier(src, name, lua).filter(|(of, _)| !of.is_empty()) {
        return of.to_owned();
    }
    if let Some(receiver) = def.child_by_field_name("receiver") {
        return last_word(src[receiver.byte_range()].trim_end_matches([')', ' '])).to_owned();
    }
    around(src, def).unwrap_or_default().to_owned()
}

fn around<'a>(src: &'a str, node: &Node) -> Option<&'a str> {
    let mut up = node.parent();
    while let Some(p) = up {
        let field = match p.kind() {
            "impl_item" => "type",
            k if [
                "class",
                "struct",
                "trait",
                "interface",
                "mod",
                "namespace",
                "enum",
                "record",
            ]
            .iter()
            .any(|w| k.contains(w)) =>
            {
                "name"
            }
            _ => "",
        };
        if let Some(name) = Some(field)
            .filter(|f| !f.is_empty())
            .and_then(|f| p.child_by_field_name(f))
        {
            return Some(last_word(&src[name.byte_range()]));
        }
        up = p.parent();
    }
    None
}

/// Rust's query calls everything in braces a method, also what a `mod` holds.
fn in_module(node: &Node) -> bool {
    node.parent()
        .and_then(|p| p.parent())
        .is_some_and(|p| p.kind() == "mod_item")
}

/// Where languages keep their tests: `tests/`, `cart.test.ts`, `cart_test.go`, `test_cart.py`, `CartTest.java`.
fn is_test_file(file: &str) -> bool {
    let mut parts = file.rsplit('/');
    let name = parts.next().unwrap_or("");
    let stem = name.split_once('.').map_or(name, |(s, _)| s);
    parts.any(|p| matches!(p, "test" | "tests" | "__tests__" | "spec"))
        || name.contains(".test.")
        || name.contains(".spec.")
        || matches!(stem, "test" | "tests")
        || stem.starts_with("test_")
        || ["_test", "_spec", "Test", "Tests"].iter().any(|e| stem.ends_with(e))
}

fn parse(file: &str, src: &str, lang: &Lang, query: &Query) -> Option<Parsed> {
    let mut parser = Parser::new();
    parser.set_language(&(lang.language)()).ok()?;
    let tree = parser.parse(src, None)?;
    let lua = lang.family == "lua";
    let names = query.capture_names();
    let mut defs: Vec<(Range<usize>, Symbol)> = Vec::new();
    let mut found = HashSet::new();
    let mut uses = Vec::new();
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(query, tree.root_node(), src.as_bytes());
    while let Some(m) = matches.next() {
        let Some(name) = m.captures().iter().find(|c| names[c.index as usize] == "name") else {
            continue;
        };
        let name = name.node;
        let text = &src[name.byte_range()];
        let Some((tag, mut node)) = m.captures().iter().find_map(|c| {
            let tag = names[c.index as usize];
            (tag.starts_with("definition.") || tag.starts_with("reference.")).then_some((tag, c.node))
        }) else {
            continue;
        };
        if let Some(kind) = tag.strip_prefix("definition.") {
            // C names the declarator: the function is what is around it, and a prototype is none.
            if node.kind() == "function_declarator" {
                let mut up = Some(node);
                while let Some(n) = up.filter(|n| n.kind() != "function_definition") {
                    up = n.parent();
                }
                let Some(whole) = up else { continue };
                node = whole;
            }
            if !found.insert(name.start_byte()) {
                continue;
            }
            let end = node.end_position();
            let free = kind == "method" && in_module(&node);
            let symbol = Symbol {
                name: text.to_owned(),
                owner: owner(src, &node, &name, lua),
                kind: if free { "function" } else { kind }.to_owned(),
                file: file.to_owned(),
                from: node.start_position().row as u32 + 1,
                to: (end.row as u32 + 1 - u32::from(end.column == 0)).max(node.start_position().row as u32 + 1),
                sig: signature(src, &node),
                doc: doc(src, &node),
                ..Symbol::default()
            };
            defs.push((node.byte_range(), symbol));
        } else {
            let call = tag == "reference.call" || tag == "reference.send";
            uses.push((name, call));
        }
    }
    defs.sort_by_key(|(at, _)| (at.start, std::cmp::Reverse(at.end)));
    let refs = uses
        .into_iter()
        // A definition's own name is no use of it.
        .filter(|(name, _)| !found.contains(&name.start_byte()))
        .map(|(name, call)| {
            let at = name.start_byte();
            let of = match qualifier(src, &name, lua) {
                None => Before::Nothing,
                Some((of, true)) => Before::Path(of.to_owned()),
                // A macro's arguments are bare tokens, with no tree to follow.
                Some((of, false)) if name.parent().is_some_and(|p| p.kind() == "token_tree") => {
                    let known = (!of.is_empty()).then(|| Step::Name(of.to_owned()));
                    Before::Value(known.into_iter().collect())
                }
                Some((_, false)) => Before::Value(steps(src, &name, lua)),
            };
            let within = defs
                .iter()
                .enumerate()
                .take_while(|(_, (range, _))| range.start <= at)
                .filter(|(_, (range, _))| at < range.end)
                .map(|(i, _)| i)
                .last();
            Ref {
                name: last_word(&src[name.byte_range()]).to_owned(),
                of,
                call,
                line: name.start_position().row as u32 + 1,
                within: within.ok_or_else(|| around(src, &name).unwrap_or_default().to_owned()),
            }
        })
        .collect();
    // The definition around each one; `Err` leaves the file.
    let parents: Vec<Option<usize>> = (0..defs.len())
        .map(|i| (0..i).rev().find(|&j| defs[j].0.end >= defs[i].0.end))
        .collect();
    let mut symbols = vec![Symbol {
        name: file.rsplit('/').next().unwrap_or(file).to_owned(),
        kind: "file".into(),
        file: file.to_owned(),
        from: 1,
        to: src.lines().count().max(1) as u32,
        test: is_test_file(file),
        ..Symbol::default()
    }];
    for ((_, s), parent) in defs.into_iter().zip(parents) {
        let parent = parent.map_or(0, |p| p + 1);
        let test = symbols[parent].test || (s.kind == "module" && matches!(s.name.as_str(), "test" | "tests"));
        symbols.push(Symbol {
            parent: Some(parent),
            test,
            ..s
        });
    }
    let mut imports: HashMap<String, HashSet<String>> = HashMap::new();
    let mut walk = tree.root_node().walk();
    let mut open: Vec<Node> = tree.root_node().named_children(&mut walk).collect();
    while let Some(n) = open.pop() {
        if ["use_declaration", "import", "using", "require"]
            .iter()
            .any(|k| n.kind().starts_with(k))
        {
            let words = || {
                src[n.byte_range()]
                    .split(|c| !is_word(c) && c != '*')
                    .filter(|w| !w.is_empty())
            };
            for w in words() {
                imports
                    .entry(w.to_owned())
                    .or_default()
                    .extend(words().map(str::to_owned));
            }
        } else if n.kind() == "mod_item" || n.kind() == "declaration_list" {
            open.extend(n.named_children(&mut walk));
        }
    }
    Some(Parsed {
        defs: symbols,
        refs,
        typed: typed(src),
        imports,
        words: src
            .split(|c| !is_word(c))
            .filter(|w| !w.is_empty())
            .map(str::to_owned)
            .collect(),
    })
}

/// Methods that the lists, maps, strings and files of every language have.
const COMMON: &[&str] = &[
    "add",
    "all",
    "any",
    "append",
    "as_ref",
    "as_str",
    "clear",
    "clone",
    "close",
    "collect",
    "contains",
    "count",
    "entry",
    "extend",
    "filter",
    "find",
    "first",
    "flush",
    "forEach",
    "format",
    "get",
    "has",
    "insert",
    "into",
    "is_empty",
    "items",
    "iter",
    "join",
    "keys",
    "last",
    "len",
    "length",
    "lines",
    "lock",
    "map",
    "max",
    "min",
    "next",
    "parse",
    "pop",
    "position",
    "push",
    "read",
    "remove",
    "replace",
    "retain",
    "reverse",
    "send",
    "set",
    "size",
    "slice",
    "sort",
    "split",
    "start",
    "stop",
    "take",
    "text",
    "then",
    "toString",
    "to_string",
    "trim",
    "update",
    "values",
    "wait",
    "write",
];

fn is_own(of: &str) -> bool {
    matches!(
        of,
        "self" | "this" | "Self" | "cls" | "static" | "super" | "parent" | "base"
    )
}

fn own_or<'a>(of: &'a str, own: &'a str) -> &'a str {
    if is_own(of) { own } else { of }
}

/// A value is often named after its type: `graph_view` and `GraphView`.
fn alike(value: &str, name: &str) -> bool {
    let plain = |s: &str| {
        s.chars()
            .filter(|c| *c != '_')
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    !name.is_empty() && plain(value) == plain(name)
}

fn is_function(kind: &str) -> bool {
    matches!(kind, "function" | "method" | "macro")
}

fn is_type(kind: &str) -> bool {
    matches!(kind, "class" | "interface" | "type" | "module")
}

fn dir(file: &str) -> &str {
    file.rsplit_once('/').map_or("", |(d, _)| d)
}

/// The name a file goes by in the code of others: its own, or its folder's for `mod.rs`, `index.ts` and the like.
fn module_name(file: &str) -> &str {
    let mut parts = file.rsplit('/');
    let stem = parts.next().and_then(|f| f.split('.').next()).unwrap_or("");
    if !matches!(stem, "mod" | "lib" | "main" | "index" | "init" | "__init__") {
        return stem;
    }
    parts.find(|p| *p != "src").unwrap_or(stem)
}

/// Every symbol of the folder's code, each with what it calls and uses.
// shortcut: all files are parsed on each read, 8 s for 85 MB of code; keep parsed files by path and mtime when that hurts.
pub fn read(cwd: &Path) -> CodeMap {
    let files: Vec<(String, usize)> = list_files(cwd)
        .into_iter()
        .filter_map(|f| lang_of(&f).map(|l| (f, l)))
        .collect();
    let used: HashSet<usize> = files.iter().map(|(_, l)| *l).collect();
    let queries: HashMap<usize, Query> = used
        .into_iter()
        .filter_map(|l| Some((l, Query::new(&(LANGS[l].language)(), &LANGS[l].tags.concat()).ok()?)))
        .collect();
    // Half the processor: the CLIs may be at work beside it.
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut parsed: Vec<(usize, Parsed)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads.min(files.len()))
            .map(|_| {
                scope.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some((file, lang)) = files.get(i) else { break };
                        let path = cwd.join(file);
                        if std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= MAX_FILE)
                            && let Ok(src) = std::fs::read_to_string(&path)
                            // Minified code has no lines to speak of.
                            && src.len() / src.lines().count().max(1) < 400
                            && let Some(query) = queries.get(lang)
                            && let Some(p) = parse(file, &src, &LANGS[*lang], query)
                        {
                            done.push((i, p));
                        }
                    }
                    done
                })
            })
            .collect();
        workers.into_iter().flat_map(|w| w.join().unwrap_or_default()).collect()
    });
    parsed.sort_by_key(|(i, _)| *i);
    link(parsed.into_iter().map(|(i, p)| (LANGS[files[i].1].family, p)).collect())
}

/// Matches the names used in each file with their definitions.
fn link(files: Vec<(&'static str, Parsed)>) -> CodeMap {
    let mut symbols: Vec<Symbol> = Vec::new();
    let mut starts = Vec::new();
    for (_, p) in &files {
        let start = symbols.len();
        starts.push(start);
        symbols.extend(p.defs.iter().cloned().map(|mut s| {
            s.parent = s.parent.map(|p| p + start);
            s
        }));
    }
    let family: Vec<&str> = files
        .iter()
        .flat_map(|(f, p)| std::iter::repeat_n(*f, p.defs.len()))
        .collect();
    let of_file: Vec<&Parsed> = files
        .iter()
        .flat_map(|(_, p)| std::iter::repeat_n(p, p.defs.len()))
        .collect();
    let mut named: HashMap<(&str, &str), Vec<usize>> = HashMap::new();
    for (i, s) in symbols.iter().enumerate().filter(|(_, s)| s.kind != "file") {
        named.entry((family[i], &s.name)).or_default().push(i);
    }
    let nothing = HashSet::new();
    // The type of that name nearest to a file.
    let type_near = |family: &str, name: &str, p: &Parsed| -> Option<usize> {
        let all = named.get(&(family, name))?;
        let types: Vec<usize> = all.iter().copied().filter(|&i| is_type(&symbols[i].kind)).collect();
        nearest(
            &symbols,
            &types,
            &p.defs[0].file,
            p.imports.get(name).unwrap_or(&nothing),
        )
    };
    let traits: HashSet<(&str, &str)> = (0..symbols.len())
        .filter(|&i| symbols[i].kind == "interface")
        .map(|i| (family[i], symbols[i].name.as_str()))
        .collect();
    // The types the signatures of the functions of that name give back; None when there is none, or none that says.
    let returns = |family: &str, name: &str, of: &dyn Fn(&Symbol) -> bool| -> Option<HashSet<String>> {
        let all = named.get(&(family, name))?.iter().map(|&i| &symbols[i]);
        let mine: Vec<&Symbol> = all.filter(|s| is_function(&s.kind) && of(s)).collect();
        let types: HashSet<String> = mine
            .iter()
            .flat_map(|s| {
                let open = s.sig.find('(').unwrap_or(s.sig.len());
                // `-> Result<(), T>`: the parameters end where the arrow is.
                let arrow = s.sig.rfind("->").or_else(|| s.sig.rfind(')'));
                let after = &s.sig[arrow.unwrap_or(open).max(open)..];
                types_in(&s.sig[..open])
                    .chain(types_in(after))
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .collect();
        (!mine.is_empty() && (!types.is_empty() || family == "rust")).then_some(types)
    };
    // The types a value may have, from where it starts to the dot; none for one from elsewhere, None when nothing says.
    let types_of = |family: &str, p: &Parsed, own: &str, steps: &[Step]| -> Option<HashSet<String>> {
        let one = |t: &str| HashSet::from([t.to_owned()]);
        let mut types: Option<HashSet<String>> = None;
        for (i, step) in steps.iter().rev().enumerate() {
            types = match step {
                Step::Name(x) if i == 0 && is_own(x) => (!own.is_empty()).then(|| one(own)),
                Step::Name(x) => p.typed.get(x).cloned(),
                Step::Call(of, f) if of.starts_with(char::is_uppercase) => {
                    let of = own_or(of, own);
                    let back = returns(family, f, &|s| s.owner == of).unwrap_or_default();
                    Some(if back.is_empty() || back.contains("Self") {
                        one(of)
                    } else {
                        back
                    })
                }
                Step::Call(_, f) if i == 0 => {
                    let known = named.contains_key(&(family, f.as_str()));
                    if known {
                        returns(family, f, &|s| s.kind == "function")
                    } else {
                        Some(HashSet::new())
                    }
                }
                Step::Call(_, f) => {
                    let on = |s: &Symbol| match &types {
                        Some(t) => t.contains(&s.owner) || traits.contains(&(family, s.owner.as_str())),
                        None => s.kind == "method",
                    };
                    match returns(family, f, &on) {
                        Some(back) if !back.contains("Self") => Some(back),
                        // A method that gives back what it was called on, or one from elsewhere: `unwrap`, `read`.
                        _ => types,
                    }
                }
            };
        }
        types
    };

    let mut parents: Vec<Option<usize>> = symbols.iter().map(|s| s.parent).collect();
    for (i, s) in symbols.iter().enumerate() {
        // A method hangs from its type also where the code keeps it apart, as Rust and Go do.
        if !s.owner.is_empty()
            && s.parent.is_some_and(|p| symbols[p].name != s.owner)
            && let Some(t) = type_near(family[i], &s.owner, of_file[i]).filter(|t| *t != i)
        {
            parents[i] = Some(t);
        }
    }

    let mut unsure: HashMap<String, u32> = HashMap::new();
    let mut calls: Vec<Vec<Link>> = vec![Vec::new(); symbols.len()];
    let mut uses = calls.clone();
    for ((family, p), start) in files.iter().zip(starts) {
        let file = &p.defs[0].file;
        for r in &p.refs {
            let Some(all) = named.get(&(*family, r.name.as_str())) else {
                continue;
            };
            let from = match &r.within {
                Ok(i) => start + i + 1,
                Err(of) => type_near(family, of, p).unwrap_or(start),
            };
            let own = if is_type(&symbols[from].kind) {
                &symbols[from].name
            } else {
                &symbols[from].owner
            };
            // Where names are imported, one that is not is from the file itself, or from a file imported whole.
            let strict = matches!(*family, "rust" | "js" | "python") && !p.imports.contains_key(&r.name);
            let whole = p.imports.get("*");
            let in_reach = |i: &usize| {
                let s = &symbols[*i];
                let by_whole = |w: &HashSet<String>| {
                    w.contains(module_name(&s.file))
                        || w.contains("super") && module_name(&s.file) == module_name(dir(file))
                };
                !strict || s.file == *file || whole.is_some_and(by_whole)
            };
            let all = all.iter().copied();
            let could: Vec<usize> = if !r.call {
                all.filter(|&i| is_type(&symbols[i].kind) && symbols[i].kind != "module")
                    .filter(in_reach)
                    .collect()
            } else {
                match &r.of {
                    Before::Nothing => all
                        .filter(|&i| match symbols[i].kind.as_str() {
                            "method" => symbols[i].owner == *own && *family != "rust",
                            kind => is_function(kind) || is_type(kind),
                        })
                        .filter(in_reach)
                        .collect(),
                    Before::Path(of) if matches!(of.as_str(), "crate" | "super" | "self") => {
                        all.filter(|&i| symbols[i].kind == "function").collect()
                    }
                    Before::Path(of) => all
                        .filter(|&i| {
                            let s = &symbols[i];
                            s.owner == *own_or(of, own) || (s.kind == "function" && module_name(&s.file) == of)
                        })
                        .collect(),
                    Before::Value(steps) => {
                        let methods: Vec<usize> = all.clone().filter(|&i| symbols[i].kind == "method").collect();
                        let pick = |f: &dyn Fn(&str) -> bool| -> Vec<usize> {
                            methods.iter().copied().filter(|&i| f(&symbols[i].owner)).collect()
                        };
                        let of = steps.first().map_or("", |s| match s {
                            Step::Name(x) => x.as_str(),
                            Step::Call(..) => "",
                        });
                        // A trait's methods are there only where the trait is named.
                        let a_trait = |o: &str| traits.contains(&(*family, o)) && p.words.contains(o);
                        let types = types_of(family, p, own, steps);
                        let sure = types
                            .as_ref()
                            .map_or_else(|| pick(&|o| alike(of, o)), |t| pick(&|o| t.contains(o)));
                        // `module.function()`, which Rust writes with colons.
                        let of_module = |i: &usize| {
                            let s = &symbols[*i];
                            s.kind == "function" && *family != "rust" && !of.is_empty() && {
                                let module = module_name(&s.file);
                                module == of || p.imports.get(of).is_some_and(|w| w.contains(module))
                            }
                        };
                        if !sure.is_empty() {
                            sure
                        } else if types.is_some() || COMMON.contains(&r.name.as_str()) {
                            pick(&a_trait)
                        } else {
                            let mut known = pick(&a_trait);
                            // Rust says its types nearly everywhere: what is left there is a guess, and is counted as one.
                            if known.is_empty() && !pick(&|o| p.words.contains(o)).is_empty() {
                                if *family == "rust" {
                                    *unsure.entry(r.name.clone()).or_default() += 1;
                                } else {
                                    known = pick(&|o| p.words.contains(o));
                                }
                            }
                            if known.is_empty() {
                                all.filter(of_module).collect()
                            } else {
                                known
                            }
                        }
                    }
                }
            };
            // The import that names it, or the type before it, says which file.
            let hint = match &r.of {
                Before::Path(of) => p.imports.get(of),
                _ => p.imports.get(&r.name),
            };
            match nearest(&symbols, &could, file, hint.unwrap_or(&nothing)) {
                Some(to) if to == from => {}
                Some(to) if r.call => calls[from].push(Link { to, line: r.line }),
                Some(to) => uses[from].push(Link { to, line: r.line }),
                None if r.call && !could.is_empty() => *unsure.entry(r.name.clone()).or_default() += 1,
                None => {}
            }
        }
    }
    for (i, s) in symbols.iter_mut().enumerate() {
        for list in [&mut calls[i], &mut uses[i]] {
            list.sort_unstable();
            list.dedup_by_key(|l| l.to);
        }
        uses[i].retain(|l| Some(l.to) != parents[i] && !calls[i].iter().any(|c| c.to == l.to));
        s.parent = parents[i];
        s.calls = std::mem::take(&mut calls[i]);
        s.uses = std::mem::take(&mut uses[i]);
    }
    CodeMap { symbols, unsure }
}

/// The one of `could` the code means: in the file itself, else in a file its import names, else in the folder nearest to
/// it. None when that leaves a choice.
fn nearest(symbols: &[Symbol], could: &[usize], file: &str, import: &HashSet<String>) -> Option<usize> {
    if could.len() < 2 {
        return could.first().copied();
    }
    let near = |i: usize| {
        let other = &symbols[i].file;
        let shared = file
            .split('/')
            .zip(other.split('/'))
            .take_while(|(a, b)| a == b)
            .count();
        let named = other.split(['/', '.']).filter(|w| import.contains(*w)).count();
        (other == file, named, shared)
    };
    let best = could.iter().map(|&i| near(i)).max()?;
    let mut of_best = could.iter().copied().filter(|&i| near(i) == best);
    of_best.next().filter(|_| of_best.next().is_none())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn folder(files: &[(&str, &str)]) -> (tempfile::TempDir, CodeMap) {
        let dir = tempfile::tempdir().unwrap();
        for (file, text) in files {
            let path = dir.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let map = read(dir.path());
        (dir, map)
    }

    fn one<'a>(map: &'a CodeMap, name: &str) -> &'a Symbol {
        let found = map.named(name);
        assert_eq!(found.len(), 1, "{name}: {:?}", map.symbols);
        &map.symbols[found[0]]
    }

    fn names(map: &CodeMap, links: &[Link]) -> Vec<String> {
        links.iter().map(|l| map.symbols[l.to].full()).collect()
    }

    #[test]
    fn every_language_gives_its_symbols_and_the_calls_between_them() {
        for (file, text) in [
            (
                "a.rs",
                "struct Cart;\nimpl Cart {\n    fn total(&self) { sum() }\n}\nfn sum() {}\n",
            ),
            (
                "a.js",
                "class Cart {\n  total() { return sum(); }\n}\nfunction sum() {}\n",
            ),
            (
                "a.jsx",
                "class Cart {\n  total() { return <b>{sum()}</b>; }\n}\nconst sum = () => 1;\n",
            ),
            (
                "a.ts",
                "class Cart {\n  total(): number { return sum(); }\n}\nfunction sum(): number { return 1; }\n",
            ),
            (
                "a.tsx",
                "class Cart {\n  total() { return <b>{sum()}</b>; }\n}\nconst sum = (): number => 1;\n",
            ),
            (
                "a.py",
                "class Cart:\n    def total(self):\n        return sum()\n\ndef sum():\n    return 1\n",
            ),
            (
                "a.go",
                "package a\ntype Cart struct{}\nfunc (c *Cart) total() int { return sum() }\nfunc sum() int { return 1 }\n",
            ),
            (
                "a.java",
                "class Cart {\n  int total() { return sum(); }\n  int sum() { return 1; }\n}\n",
            ),
            (
                "a.cpp",
                "class Cart { int total(); };\nint sum() { return 1; }\nint Cart::total() { return sum(); }\n",
            ),
            (
                "a.cs",
                "class Cart {\n  int total() { return sum(); }\n  int sum() { return 1; }\n}\n",
            ),
            (
                "a.php",
                "<?php\nclass Cart {\n  function total() { return sum(); }\n}\nfunction sum() { return 1; }\n",
            ),
            (
                "a.rb",
                "class Cart\n  def total\n    sum()\n  end\n  def sum\n    1\n  end\nend\n",
            ),
            (
                "a.lua",
                "local Cart = {}\nfunction Cart:total() return sum() end\nfunction sum() return 1 end\n",
            ),
            (
                "a.luau",
                "local Cart = {}\nfunction Cart:total(): number return sum() end\nfunction sum() return 1 end\n",
            ),
        ] {
            let (_dir, map) = folder(&[(file, text)]);
            let total = one(&map, "Cart.total");
            let called: Vec<&str> = total.calls.iter().map(|l| map.symbols[l.to].name.as_str()).collect();
            assert_eq!(called, ["sum"], "{file}");
            assert!(
                total.sig.contains("total") && !total.sig.contains("return"),
                "{file}: {}",
                total.sig
            );
        }
        let c = "int sum(void);\nint sum(void) { return 1; }\nint total(void) { return sum(); }\n";
        let (_dir, map) = folder(&[("a.c", c)]);
        assert_eq!(
            (one(&map, "sum").from, names(&map, &one(&map, "total").calls)),
            (2, vec!["sum".into()])
        );
    }

    #[test]
    fn a_call_goes_to_the_type_the_code_says_and_to_no_other_of_that_name() {
        let (_dir, map) = folder(&[
            (
                "src/cart.rs",
                "/// What the user buys.\n///\n/// More.\npub struct Cart;\nimpl Cart {\n    pub fn new() -> Self { Cart }\n    pub fn settle(&self) {}\n    pub fn push(&self) {}\n}\n",
            ),
            (
                "src/shop.rs",
                "pub struct Shop;\nimpl Shop {\n    pub fn settle(&self) {}\n    pub fn cart(&self) -> &Cart { todo!() }\n}\n",
            ),
            (
                "src/main.rs",
                "use cart::Cart;\nuse shop::Shop;\nfn direct(shop: &Shop) { shop.settle() }\nfn made() { let c = Cart::new(); c.settle() }\nfn through(shop: &Shop) { shop.cart().settle() }\nfn list(v: &Vec<u8>) { v.push(1) }\nfn guess() { it.settle() }\n#[cfg(test)]\nmod tests {\n    fn direct_works() { super::direct() }\n}\n",
            ),
        ]);
        let calls = |name: &str| names(&map, &one(&map, name).calls);
        assert_eq!(calls("direct"), ["Shop.settle"]);
        assert_eq!(calls("made"), ["Cart.new", "Cart.settle"]);
        assert_eq!(calls("through"), ["Cart.settle", "Shop.cart"]);
        assert!(calls("list").is_empty() && calls("guess").is_empty());
        assert_eq!(map.unsure.get("settle"), Some(&1));

        let cart = one(&map, "Cart");
        assert_eq!(
            (cart.doc.as_str(), cart.sig.as_str(), cart.from),
            ("What the user buys.", "pub struct Cart;", 4)
        );
        let direct = map.named("direct")[0];
        let by: Vec<_> = map.used_by()[direct]
            .iter()
            .map(|l| (map.symbols[l.to].test, l.line))
            .collect();
        assert_eq!(by, [(true, 10)]);
        assert_eq!(
            map.at("src/main.rs", 10).map(|i| map.symbols[i].full()),
            Some("tests.direct_works".into())
        );
        // The name first, then what only mentions it.
        let found: Vec<String> = map.find("cart", false).iter().map(|&i| map.symbols[i].full()).collect();
        assert!(found[..2].contains(&"Cart".into()), "{found:?}");
        assert!(found.contains(&"Shop.cart".into()) && !found.contains(&"list".into()));
        assert!(map.find("cart nowhere", true).is_empty() && !map.find("cart nowhere", false).is_empty());
    }

    #[test]
    fn an_import_says_which_of_two_functions_of_a_name_is_called() {
        let (_dir, map) = folder(&[
            ("a/one.ts", "export function load() {}\n"),
            ("b/two.ts", "export function load() {}\n"),
            (
                "app.ts",
                "import { load } from \"./b/two\";\nfunction start() { load(); }\n",
            ),
            ("other.ts", "function idle() { load(); }\n"),
            ("big.min.js", &format!("function load(){{{}}}", "a();".repeat(400))),
        ]);
        let start = one(&map, "start");
        assert_eq!(
            start
                .calls
                .iter()
                .map(|l| map.symbols[l.to].file.as_str())
                .collect::<Vec<_>>(),
            ["b/two.ts"]
        );
        assert!(one(&map, "idle").calls.is_empty());
        assert!(map.symbols.iter().all(|s| s.file != "big.min.js"));
    }

    #[test]
    fn a_signature_over_several_lines_reads_as_one() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("a.rs"),
            "fn long(\n    a: u8,\n    b: u8,\n) -> u8 {\n    a\n}\n",
        )
        .unwrap();
        let map = read(dir.path());
        assert_eq!(map.symbols[map.named("long")[0]].sig, "fn long(a: u8, b: u8) -> u8");
    }
}

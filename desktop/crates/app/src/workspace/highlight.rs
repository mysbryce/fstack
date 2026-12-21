//! The page's code colors (`--code-*` of `index.css`) and the token classes of highlight.js that carry them.
//!
//! `highlight` cuts a code block into `(byte range, Class)` spans; what it leaves out is plain text. A `Class` is the group
//! of highlight.js classes that `index.css` paints one color.

use gpui_kit::*;
use std::ops::Range;

/// The `--code-*` colors and the `--ok` / `--bad` of diffs, for one theme.
#[derive(Clone, Copy)]
pub struct Palette {
    pub text: Hsla,
    pub keyword: Hsla,
    pub title: Hsla,
    string: Hsla,
    pub number: Hsla,
    pub type_: Hsla,
    tag: Hsla,
    pub comment: Hsla,
    ok: Hsla,
    bad: Hsla,
}

impl Palette {
    /// The `:root` values, or the `.dark` ones.
    pub fn new(dark: bool) -> Self {
        let c = |hex: u32| Hsla::from(rgb(hex));
        if dark {
            Palette {
                text: c(0xe6edf3),
                keyword: c(0xff7b72),
                title: c(0xd2a8ff),
                string: c(0xa5d6ff),
                number: c(0x79c0ff),
                type_: c(0xffa657),
                tag: c(0x7ee787),
                comment: c(0x8b949e),
                ok: c(0x3fb950),
                bad: c(0xf85149),
            }
        } else {
            Palette {
                text: c(0x1f2328),
                keyword: c(0xcf222e),
                title: c(0x8250df),
                string: c(0x0a3069),
                number: c(0x0550ae),
                type_: c(0x953800),
                tag: c(0x116329),
                comment: c(0x6e7781),
                ok: c(0x1a7f37),
                bad: c(0xcf222e),
            }
        }
    }
}

/// The highlight.js classes `index.css` colors, grouped by the color they get.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Class {
    /// keyword, selector-tag, literal, doctag
    Keyword,
    /// title, title.function_, title.class_, section, selector-id, selector-class
    Title,
    /// string, regexp, char.escape_, template-tag, link
    String,
    /// number, symbol, bullet, attr, attribute, property, variable.constant_, meta
    Number,
    /// type, built_in, params, variable, template-variable
    Type,
    /// name, tag, selector-pseudo
    Tag,
    /// comment, quote: italic
    Comment,
    /// a `+` line of a diff: tinted across the line
    Addition,
    /// a `-` line of a diff
    Deletion,
}

impl Class {
    pub fn color(self, p: &Palette) -> Hsla {
        match self {
            Class::Keyword => p.keyword,
            Class::Title => p.title,
            Class::String => p.string,
            Class::Number => p.number,
            Class::Type => p.type_,
            Class::Tag => p.tag,
            Class::Comment => p.comment,
            Class::Addition => p.ok,
            Class::Deletion => p.bad,
        }
    }

    pub fn italic(self) -> bool {
        self == Class::Comment
    }

    /// `color-mix(in srgb, var(--ok) 15%, transparent)` behind a diff line.
    pub fn tint(self, p: &Palette) -> Option<Hsla> {
        matches!(self, Class::Addition | Class::Deletion).then(|| self.color(p).opacity(0.15))
    }
}

/// Sorted, apart from each other, and on char boundaries.
pub type Spans = Vec<(Range<usize>, Class)>;

/// The spans of `code` in the language `name` as a fence names it, or `None` for a language highlight.js has no grammar
/// for here: the page highlights only named languages (`detect: false`), so those show as plain text.
// shortcut: one scanner reads each family by its keywords, strings, numbers and comments; highlight.js parses what
// surrounds an identifier too (a function's name after `fn`, a class after `class`, its parameters, the types in
// `let x: T`), and this does only the first two and the calls of JavaScript. Move to a grammar per language when a
// block's colors are missed.
pub fn highlight(name: &str, code: &str) -> Option<Spans> {
    let name = name.to_ascii_lowercase();
    let spans = match name.as_str() {
        "json" | "jsonc" | "json5" => scan(code, &JSON),
        "diff" | "patch" => diff(code),
        "yaml" | "yml" => yaml(code),
        "toml" | "ini" => toml(code),
        "css" | "scss" | "less" => css(code),
        "html" | "xml" | "svg" | "xhtml" | "vue" | "plist" => markup(code),
        _ => scan(code, syntax(&name)?),
    };
    Some(spans)
}

// What a family's scanner reads.
struct Syntax {
    line: &'static [&'static str],
    block: &'static [(&'static str, &'static str)],
    quotes: &'static [u8],
    keywords: &'static [&'static str],
    literals: &'static [&'static str],
    types: &'static [&'static str],
    /// An identifier after one of these is a `Title`: the name a `fn` or a `class` declares.
    defs: &'static [&'static str],
    flags: u8,
}

const CALLS: u8 = 1; // `name(` is a `Title`, as in JavaScript
const TEMPLATE: u8 = 2; // `${..}` inside a backtick string is code
const RUST: u8 = 4; // lifetimes, `#[..]`, `name!`
const PYTHON: u8 = 8; // `@decorator`, string prefixes, triple quotes
const SHELL: u8 = 16; // `$VAR`
const KEYS: u8 = 32; // a string before `:` is an attribute
const FOLD: u8 = 64; // keywords in any case
const PREPROCESSOR: u8 = 128; // `#include <x>`

fn syntax(name: &str) -> Option<&'static Syntax> {
    Some(match name {
        "ts" | "tsx" | "typescript" | "mts" | "cts" => &TS,
        "js" | "jsx" | "javascript" | "mjs" | "cjs" | "node" => &JS,
        "rust" | "rs" => &RUST_SYNTAX,
        "python" | "py" | "python3" => &PYTHON_SYNTAX,
        "bash" | "sh" | "shell" | "zsh" | "console" | "shellsession" => &BASH,
        "sql" | "postgres" | "postgresql" | "mysql" | "sqlite" | "pgsql" => &SQL,
        "go" | "golang" => &GO,
        "c" | "h" => &C,
        "cpp" | "c++" | "cc" | "cxx" | "hpp" | "hh" => &CPP,
        "java" => &JAVA,
        "csharp" | "cs" | "c#" => &CSHARP,
        _ => return None,
    })
}

const C_COMMENTS: (&[&str], &[(&str, &str)]) = (&["//"], &[("/*", "*/")]);

static JSON: Syntax = Syntax {
    line: &[],
    block: &[],
    quotes: b"\"",
    keywords: &[],
    literals: &["true", "false", "null"],
    types: &[],
    defs: &[],
    flags: KEYS,
};

const JS_KEYWORDS: &[&str] = &[
    "as",
    "async",
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "export",
    "extends",
    "finally",
    "for",
    "from",
    "function",
    "get",
    "if",
    "import",
    "in",
    "instanceof",
    "let",
    "new",
    "of",
    "return",
    "set",
    "static",
    "super",
    "switch",
    "throw",
    "try",
    "typeof",
    "var",
    "void",
    "while",
    "with",
    "yield",
];

static JS: Syntax = Syntax {
    line: C_COMMENTS.0,
    block: C_COMMENTS.1,
    quotes: b"\"'`",
    keywords: JS_KEYWORDS,
    literals: &["true", "false", "null", "undefined", "NaN", "Infinity"],
    types: &[
        "this", "Array", "Object", "Map", "Set", "Date", "Error", "JSON", "Math", "Number", "String", "Boolean",
        "RegExp", "Symbol", "BigInt", "console", "window", "document", "process", "require", "module", "exports",
    ],
    defs: &["function", "class"],
    flags: CALLS | TEMPLATE,
};

static TS: Syntax = Syntax {
    keywords: &[
        "as",
        "async",
        "await",
        "break",
        "case",
        "catch",
        "class",
        "const",
        "continue",
        "debugger",
        "declare",
        "default",
        "delete",
        "do",
        "else",
        "enum",
        "export",
        "extends",
        "finally",
        "for",
        "from",
        "function",
        "get",
        "if",
        "implements",
        "import",
        "in",
        "infer",
        "instanceof",
        "interface",
        "is",
        "keyof",
        "let",
        "module",
        "namespace",
        "new",
        "of",
        "override",
        "private",
        "protected",
        "public",
        "readonly",
        "return",
        "satisfies",
        "set",
        "static",
        "super",
        "switch",
        "throw",
        "try",
        "type",
        "typeof",
        "var",
        "void",
        "while",
        "with",
        "yield",
    ],
    types: &[
        "this", "string", "number", "boolean", "any", "never", "unknown", "object", "symbol", "bigint", "Array",
        "Object", "Map", "Set", "Date", "Error", "JSON", "Math", "Record", "Partial", "Required", "Readonly", "Pick",
        "Omit", "Promise", "console", "window", "document", "process", "require",
    ],
    defs: &["function", "class"],
    ..JS
};

static RUST_SYNTAX: Syntax = Syntax {
    line: C_COMMENTS.0,
    block: C_COMMENTS.1,
    quotes: b"\"'",
    keywords: &[
        "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "fn", "for",
        "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "Self", "self",
        "static", "struct", "super", "trait", "type", "union", "unsafe", "use", "where", "while",
    ],
    literals: &["true", "false", "None"],
    types: &[
        "bool", "char", "str", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
        "f32", "f64", "String", "Vec", "Option", "Result", "Box", "Rc", "Arc", "Some", "Ok", "Err",
    ],
    defs: &["fn", "struct", "enum", "trait", "mod"],
    flags: RUST,
};

static PYTHON_SYNTAX: Syntax = Syntax {
    line: &["#"],
    block: &[],
    quotes: b"\"'",
    keywords: &[
        "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif", "else", "except",
        "finally", "for", "from", "global", "if", "import", "in", "is", "lambda", "nonlocal", "not", "or", "pass",
        "raise", "return", "try", "while", "with", "yield", "match", "case",
    ],
    literals: &["True", "False", "None"],
    types: &[
        "print",
        "len",
        "range",
        "str",
        "int",
        "float",
        "bool",
        "list",
        "dict",
        "set",
        "tuple",
        "type",
        "open",
        "isinstance",
        "super",
        "enumerate",
        "zip",
        "map",
        "filter",
        "sorted",
        "min",
        "max",
        "sum",
        "any",
        "all",
        "self",
        "cls",
    ],
    defs: &["def", "class"],
    flags: PYTHON,
};

static BASH: Syntax = Syntax {
    line: &["#"],
    block: &[],
    quotes: b"\"'",
    keywords: &[
        "if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done", "case", "esac", "in", "function",
        "select", "time",
    ],
    literals: &[],
    types: &[
        "echo", "cd", "ls", "pwd", "export", "set", "unset", "source", "alias", "exit", "return", "read", "printf",
        "test", "eval", "exec", "trap", "shift", "local", "declare", "typeset", "readonly", "mkdir", "rm", "cp", "mv",
        "cat", "touch", "chmod", "chown", "sudo", "kill", "wait", "true", "false",
    ],
    defs: &[],
    flags: SHELL,
};

static SQL: Syntax = Syntax {
    line: &["--"],
    block: &[("/*", "*/")],
    quotes: b"'\"",
    keywords: &[
        "select",
        "from",
        "where",
        "and",
        "or",
        "not",
        "in",
        "is",
        "as",
        "join",
        "inner",
        "left",
        "right",
        "full",
        "outer",
        "cross",
        "on",
        "using",
        "group",
        "by",
        "order",
        "having",
        "limit",
        "offset",
        "union",
        "all",
        "distinct",
        "insert",
        "into",
        "values",
        "update",
        "set",
        "delete",
        "create",
        "table",
        "alter",
        "drop",
        "index",
        "view",
        "database",
        "schema",
        "primary",
        "key",
        "foreign",
        "references",
        "default",
        "check",
        "unique",
        "constraint",
        "begin",
        "commit",
        "rollback",
        "transaction",
        "case",
        "when",
        "then",
        "else",
        "end",
        "like",
        "between",
        "exists",
        "asc",
        "desc",
        "with",
        "returning",
        "if",
        "cascade",
        "add",
        "column",
        "to",
        "grant",
        "revoke",
    ],
    literals: &["true", "false", "null"],
    types: &[
        "int",
        "integer",
        "bigint",
        "smallint",
        "serial",
        "text",
        "varchar",
        "char",
        "boolean",
        "bool",
        "date",
        "time",
        "timestamp",
        "timestamptz",
        "numeric",
        "decimal",
        "float",
        "double",
        "real",
        "json",
        "jsonb",
        "uuid",
        "blob",
        "count",
        "sum",
        "avg",
        "min",
        "max",
        "coalesce",
        "now",
        "lower",
        "upper",
        "length",
    ],
    defs: &[],
    flags: FOLD,
};

static GO: Syntax = Syntax {
    line: C_COMMENTS.0,
    block: C_COMMENTS.1,
    quotes: b"\"'`",
    keywords: &[
        "break",
        "case",
        "chan",
        "const",
        "continue",
        "default",
        "defer",
        "else",
        "fallthrough",
        "for",
        "func",
        "go",
        "goto",
        "if",
        "import",
        "interface",
        "map",
        "package",
        "range",
        "return",
        "select",
        "struct",
        "switch",
        "type",
        "var",
    ],
    literals: &["true", "false", "nil", "iota"],
    types: &[
        "bool",
        "byte",
        "complex64",
        "complex128",
        "error",
        "float32",
        "float64",
        "int",
        "int8",
        "int16",
        "int32",
        "int64",
        "rune",
        "string",
        "uint",
        "uint8",
        "uint16",
        "uint32",
        "uint64",
        "uintptr",
        "any",
        "make",
        "new",
        "len",
        "cap",
        "append",
        "copy",
        "delete",
        "close",
        "panic",
        "recover",
        "print",
        "println",
    ],
    defs: &[],
    flags: 0,
};

const C_KEYWORDS: &[&str] = &[
    "auto", "break", "case", "const", "continue", "default", "do", "else", "enum", "extern", "for", "goto", "if",
    "inline", "register", "restrict", "return", "sizeof", "static", "struct", "switch", "typedef", "union", "volatile",
    "while",
];

const C_TYPES: &[&str] = &[
    "int", "char", "float", "double", "void", "long", "short", "signed", "unsigned", "bool", "size_t", "uint8_t",
    "uint16_t", "uint32_t", "uint64_t", "int8_t", "int16_t", "int32_t", "int64_t", "wchar_t",
];

static C: Syntax = Syntax {
    line: C_COMMENTS.0,
    block: C_COMMENTS.1,
    quotes: b"\"'",
    keywords: C_KEYWORDS,
    literals: &["true", "false", "NULL"],
    types: C_TYPES,
    defs: &[],
    flags: PREPROCESSOR,
};

static CPP: Syntax = Syntax {
    keywords: &[
        "alignas",
        "auto",
        "break",
        "case",
        "catch",
        "class",
        "const",
        "constexpr",
        "continue",
        "decltype",
        "default",
        "delete",
        "do",
        "else",
        "enum",
        "explicit",
        "extern",
        "final",
        "for",
        "friend",
        "goto",
        "if",
        "inline",
        "mutable",
        "namespace",
        "new",
        "noexcept",
        "operator",
        "override",
        "private",
        "protected",
        "public",
        "return",
        "sizeof",
        "static",
        "struct",
        "switch",
        "template",
        "this",
        "throw",
        "try",
        "typedef",
        "typename",
        "union",
        "using",
        "virtual",
        "volatile",
        "while",
    ],
    literals: &["true", "false", "nullptr", "NULL"],
    types: &[
        "int",
        "char",
        "float",
        "double",
        "void",
        "long",
        "short",
        "signed",
        "unsigned",
        "bool",
        "size_t",
        "string",
        "vector",
        "map",
        "set",
        "unique_ptr",
        "shared_ptr",
        "uint8_t",
        "uint16_t",
        "uint32_t",
        "uint64_t",
        "int8_t",
        "int16_t",
        "int32_t",
        "int64_t",
        "wchar_t",
    ],
    defs: &["class", "struct", "enum", "namespace"],
    ..C
};

static JAVA: Syntax = Syntax {
    line: C_COMMENTS.0,
    block: C_COMMENTS.1,
    quotes: b"\"'",
    keywords: &[
        "abstract",
        "assert",
        "break",
        "case",
        "catch",
        "class",
        "continue",
        "default",
        "do",
        "else",
        "enum",
        "extends",
        "final",
        "finally",
        "for",
        "if",
        "implements",
        "import",
        "instanceof",
        "interface",
        "native",
        "new",
        "package",
        "private",
        "protected",
        "public",
        "return",
        "static",
        "strictfp",
        "super",
        "switch",
        "synchronized",
        "this",
        "throw",
        "throws",
        "transient",
        "try",
        "volatile",
        "while",
        "var",
        "record",
    ],
    literals: &["true", "false", "null"],
    types: &[
        "int", "char", "float", "double", "void", "long", "short", "byte", "boolean",
    ],
    defs: &["class", "interface", "enum", "record"],
    flags: 0,
};

static CSHARP: Syntax = Syntax {
    line: C_COMMENTS.0,
    block: C_COMMENTS.1,
    quotes: b"\"'",
    keywords: &[
        "abstract",
        "as",
        "async",
        "await",
        "base",
        "break",
        "case",
        "catch",
        "checked",
        "class",
        "const",
        "continue",
        "default",
        "delegate",
        "do",
        "else",
        "enum",
        "event",
        "explicit",
        "extern",
        "finally",
        "fixed",
        "for",
        "foreach",
        "goto",
        "if",
        "implicit",
        "in",
        "interface",
        "internal",
        "is",
        "lock",
        "namespace",
        "new",
        "operator",
        "out",
        "override",
        "params",
        "partial",
        "private",
        "protected",
        "public",
        "readonly",
        "ref",
        "return",
        "sealed",
        "sizeof",
        "stackalloc",
        "static",
        "struct",
        "switch",
        "this",
        "throw",
        "try",
        "typeof",
        "unchecked",
        "unsafe",
        "using",
        "var",
        "virtual",
        "volatile",
        "while",
        "yield",
        "record",
        "init",
        "get",
        "set",
    ],
    literals: &["true", "false", "null"],
    types: &[
        "int", "char", "float", "double", "void", "long", "short", "byte", "bool", "string", "object", "decimal",
        "uint", "ulong", "ushort", "sbyte",
    ],
    defs: &["class", "interface", "enum", "struct", "namespace", "record"],
    flags: 0,
};

fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80
}

fn in_list(list: &[&str], word: &str, fold: bool) -> bool {
    list.iter()
        .any(|w| if fold { w.eq_ignore_ascii_case(word) } else { *w == word })
}

/// Adds a span, joined to the one before when it is next to it with the same class.
fn push(spans: &mut Spans, range: Range<usize>, class: Class) {
    if range.is_empty() {
        return;
    }
    if let Some((last, c)) = spans.last_mut()
        && *c == class
        && last.end == range.start
    {
        last.end = range.end;
        return;
    }
    spans.push((range, class));
}

fn next_non_space(code: &[u8], mut at: usize) -> Option<u8> {
    while let Some(&b) = code.get(at) {
        if b != b' ' && b != b'\t' {
            return Some(b);
        }
        at += 1;
    }
    None
}

/// The end of the string that starts at `at`, which is on its opening quote: after the closing one, or at a newline for
/// a quote that cannot span lines.
fn string_end(code: &[u8], at: usize, multiline: bool) -> usize {
    let quote = code[at];
    let mut i = at + 1;
    while i < code.len() {
        match code[i] {
            b'\\' => i += 2,
            b if b == quote => return i + 1,
            b'\n' if !multiline => return i,
            _ => i += 1,
        }
    }
    code.len()
}

fn number_end(code: &[u8], at: usize) -> usize {
    let mut i = at;
    while let Some(&b) = code.get(i) {
        let dot = b == b'.' && code.get(i + 1).is_some_and(u8::is_ascii_digit);
        let sign = (b == b'-' || b == b'+') && matches!(code[i - 1], b'e' | b'E') && !code[at..i].starts_with(b"0x");
        if b.is_ascii_alphanumeric() || b == b'_' || dot || sign {
            i += 1;
        } else {
            break;
        }
    }
    i
}

fn scan(code: &str, syn: &Syntax) -> Spans {
    let bytes = code.as_bytes();
    let fold = syn.flags & FOLD != 0;
    let mut spans = Spans::new();
    let mut i = 0;
    // The last word, for `fn name`: set after a keyword of `defs`, cleared by the next token.
    let mut def = false;
    'scan: while i < bytes.len() {
        let b = bytes[i];
        let rest = &code[i..];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        for marker in syn.line {
            if rest.starts_with(marker) && (*marker != "#" || i == 0 || !is_ident(bytes[i - 1])) {
                let end = rest.find('\n').map_or(code.len(), |n| i + n);
                if *marker == "#" && i == 0 && rest.starts_with("#!") {
                    push(&mut spans, i..end, Class::Number);
                } else {
                    push(&mut spans, i..end, Class::Comment);
                }
                i = end;
                continue 'scan;
            }
        }
        for (open, close) in syn.block {
            if let Some(after) = rest.strip_prefix(open) {
                let end = after
                    .find(close)
                    .map_or(code.len(), |n| i + open.len() + n + close.len());
                push(&mut spans, i..end, Class::Comment);
                i = end;
                continue 'scan;
            }
        }
        i = token(code, bytes, i, syn, fold, &mut spans, &mut def);
    }
    spans
}

/// Reads the token at `i` that is not whitespace or a comment, and returns where the next one starts.
fn token(code: &str, bytes: &[u8], i: usize, syn: &Syntax, fold: bool, spans: &mut Spans, def: &mut bool) -> usize {
    let b = bytes[i];
    let flags = syn.flags;
    // C preprocessor: `#include <x>` is a meta, its directive a keyword, its argument a string.
    if flags & PREPROCESSOR != 0
        && b == b'#'
        && bytes[..i]
            .iter()
            .rev()
            .take_while(|&&c| c != b'\n')
            .all(|c| c.is_ascii_whitespace())
    {
        let word_end = i + 1 + bytes[i + 1..].iter().take_while(|&&c| c.is_ascii_alphabetic()).count();
        push(spans, i..i + 1, Class::Number);
        push(spans, i + 1..word_end, Class::Keyword);
        let line_end = code[word_end..].find('\n').map_or(code.len(), |n| word_end + n);
        let arg = code[word_end..line_end].trim_start();
        if arg.starts_with('<') {
            let start = line_end - arg.len();
            push(
                spans,
                start..line_end.min(start + arg.find('>').map_or(arg.len(), |n| n + 1)),
                Class::String,
            );
            return line_end;
        }
        return word_end;
    }
    if flags & PYTHON != 0
        && b == b'@'
        && bytes[..i]
            .iter()
            .rev()
            .take_while(|&&c| c != b'\n')
            .all(|c| c.is_ascii_whitespace())
    {
        let end = code[i..].find('\n').map_or(code.len(), |n| i + n);
        push(spans, i..end, Class::Number);
        return end;
    }
    if flags & RUST != 0 {
        if b == b'#' && matches!(bytes.get(i + 1), Some(b'[') | Some(b'!')) {
            let mut depth = 0;
            let mut j = i + 1;
            while j < bytes.len() {
                match bytes[j] {
                    b'[' => depth += 1,
                    b']' => {
                        depth -= 1;
                        if depth == 0 {
                            j += 1;
                            break;
                        }
                    }
                    _ => {}
                }
                j += 1;
            }
            push(spans, i..j.min(bytes.len()), Class::Number);
            return j.min(bytes.len());
        }
        if b == b'\'' {
            let ident = bytes[i + 1..].iter().take_while(|&&c| is_ident(c)).count();
            if ident > 0 && bytes.get(i + 1 + ident) != Some(&b'\'') {
                push(spans, i..i + 1 + ident, Class::Number);
                return i + 1 + ident;
            }
        }
    }
    if flags & SHELL != 0 && b == b'$' {
        let end = shell_variable(bytes, i);
        if end > i + 1 {
            push(spans, i..end, Class::Type);
            return end;
        }
    }
    if syn.quotes.contains(&b) {
        return string(code, bytes, i, syn, spans);
    }
    let signed = flags & KEYS != 0 && b == b'-' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit);
    if signed
        || b.is_ascii_digit()
        || (b == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit) && (i == 0 || !is_ident(bytes[i - 1])))
    {
        let end = number_end(bytes, i + usize::from(signed));
        push(spans, i..end, Class::Number);
        return end;
    }
    if is_ident(b) {
        let end = i + bytes[i..].iter().take_while(|&&c| is_ident(c)).count();
        let word = &code[i..end];
        // A prefix such as Python's `f"` or `rb'` belongs to the string it opens.
        if flags & PYTHON != 0
            && end - i <= 2
            && matches!(bytes.get(end), Some(b'"') | Some(b'\''))
            && word.bytes().all(|c| b"rRbBfFuU".contains(&c))
        {
            let before = spans.len();
            let after = string(code, bytes, end, syn, spans);
            if let Some(span) = spans.get_mut(before) {
                span.0.start = i;
            }
            return after;
        }
        let class = if in_list(syn.keywords, word, fold) || in_list(syn.literals, word, fold) {
            Some(Class::Keyword)
        } else if in_list(syn.types, word, fold) {
            Some(Class::Type)
        } else if *def
            || (flags & CALLS != 0
                && next_non_space(bytes, end) == Some(b'(')
                && !word.starts_with(|c: char| c.is_ascii_digit()))
        {
            Some(Class::Title)
        } else if flags & RUST != 0 && bytes.get(end) == Some(&b'!') && bytes.get(end + 1) != Some(&b'=') {
            push(spans, i..end + 1, Class::Type);
            *def = false;
            return end + 1;
        } else {
            None
        };
        *def = in_list(syn.defs, word, fold);
        if let Some(class) = class {
            push(spans, i..end, class);
        }
        return end;
    }
    *def = false;
    i + code[i..].chars().next().map_or(1, char::len_utf8)
}

fn shell_variable(bytes: &[u8], i: usize) -> usize {
    match bytes.get(i + 1) {
        Some(b'{') => bytes[i..]
            .iter()
            .position(|&c| c == b'}')
            .map_or(bytes.len(), |n| i + n + 1),
        Some(b'(') => i + 1,
        Some(b) if b.is_ascii_alphabetic() || *b == b'_' => {
            i + 1
                + bytes[i + 1..]
                    .iter()
                    .take_while(|&&c| c.is_ascii_alphanumeric() || c == b'_')
                    .count()
        }
        Some(b) if b.is_ascii_digit() || b"?!#@*$-".contains(b) => i + 2,
        _ => i + 1,
    }
}

/// A string from the quote at `at`. A template literal's `${..}` and a shell string's `$VAR` are cut out of it.
fn string(code: &str, bytes: &[u8], at: usize, syn: &Syntax, spans: &mut Spans) -> usize {
    let quote = bytes[at];
    let triple = syn.flags & PYTHON != 0 && bytes[at..].starts_with(&[quote, quote, quote]);
    let multiline = triple || quote == b'`';
    let end = if triple {
        code[at + 3..]
            .find(&code[at..at + 3])
            .map_or(code.len(), |n| at + 3 + n + 3)
    } else {
        string_end(bytes, at, multiline)
    };
    let cut = (syn.flags & TEMPLATE != 0 && quote == b'`') || (syn.flags & SHELL != 0 && quote == b'"');
    let is_key = syn.flags & KEYS != 0 && next_non_space(bytes, end) == Some(b':');
    if is_key {
        push(spans, at..end, Class::Number);
        return end;
    }
    if !cut {
        push(spans, at..end, Class::String);
        return end;
    }
    let mut from = at;
    let mut j = at + 1;
    while j < end {
        if bytes[j] == b'\\' {
            j += 2;
        } else if syn.flags & TEMPLATE != 0 && bytes[j] == b'$' && bytes.get(j + 1) == Some(&b'{') {
            push(spans, from..j, Class::String);
            let mut depth = 0;
            let mut k = j + 1;
            while k < end {
                match bytes[k] {
                    b'{' => depth += 1,
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                k += 1;
            }
            j = (k + 1).min(end);
            from = j;
        } else if syn.flags & SHELL != 0 && bytes[j] == b'$' && shell_variable(bytes, j) > j + 1 {
            push(spans, from..j, Class::String);
            let v = shell_variable(bytes, j).min(end);
            push(spans, j..v, Class::Type);
            j = v;
            from = v;
        } else {
            j += 1;
        }
    }
    push(spans, from..end, Class::String);
    end
}

/// `diff`: a line by its first character, as highlight.js reads one.
fn diff(code: &str) -> Spans {
    let mut spans = Spans::new();
    let mut at = 0;
    for line in code.split_inclusive('\n') {
        let end = at + line.trim_end_matches(['\n', '\r']).len();
        let class = if let Some(after) = line.strip_prefix("@@") {
            let tail = after.find("@@").map_or(end - at, |n| n + 4);
            push(&mut spans, at..at + tail.min(end - at), Class::Number);
            None
        } else if [
            "diff ",
            "index ",
            "--- ",
            "+++ ",
            "new file",
            "deleted file",
            "similarity",
            "rename ",
        ]
        .iter()
        .any(|p| line.starts_with(p))
        {
            Some(Class::Comment)
        } else if line.starts_with('+') {
            Some(Class::Addition)
        } else if line.starts_with('-') {
            Some(Class::Deletion)
        } else {
            None
        };
        if let Some(class) = class {
            push(&mut spans, at..end, class);
        }
        at += line.len();
    }
    spans
}

/// A scalar of YAML or TOML after its key: strings, numbers and the words that mean something.
fn value(code: &str, from: usize, to: usize, spans: &mut Spans) {
    let bytes = code.as_bytes();
    let mut i = from;
    while i < to {
        let b = bytes[i];
        if b == b'#' && (i == from || bytes[i - 1].is_ascii_whitespace()) {
            push(spans, i..to, Class::Comment);
            return;
        }
        if b == b'"' || b == b'\'' {
            let end = string_end(bytes, i, false).min(to);
            push(spans, i..end, Class::String);
            i = end;
        } else if b.is_ascii_digit() && (i == from || !is_ident(bytes[i - 1])) {
            let end = number_end(bytes, i).min(to);
            push(spans, i..end, Class::Number);
            i = end;
        } else if is_ident(b) {
            let end = i + bytes[i..to].iter().take_while(|&&c| is_ident(c) || c == b'-').count();
            if matches!(
                &code[i..end],
                "true" | "false" | "null" | "yes" | "no" | "True" | "False"
            ) {
                push(spans, i..end, Class::Keyword);
            }
            i = end.max(i + 1);
        } else {
            i += 1;
        }
    }
}

fn yaml(code: &str) -> Spans {
    let mut spans = Spans::new();
    let mut at = 0;
    for line in code.split_inclusive('\n') {
        let end = at + line.trim_end_matches(['\n', '\r']).len();
        let body = &code[at..end];
        let indent = body.len() - body.trim_start().len();
        let mut from = at + indent;
        if body[indent..].starts_with("- ") || &body[indent..] == "-" {
            push(&mut spans, from..from + 1, Class::Number);
            from += 1 + body[indent + 1..].len() - body[indent + 1..].trim_start().len();
        }
        let rest = &code[from..end];
        if rest.starts_with('#') {
            push(&mut spans, from..end, Class::Comment);
        } else {
            let key = rest
                .find(": ")
                .or_else(|| rest.strip_suffix(':').map(str::len))
                .filter(|&n| !rest.starts_with(['"', '\'']) || rest[..n].ends_with(['"', '\'']));
            match key {
                Some(n) => {
                    push(&mut spans, from..from + n + 1, Class::Number);
                    plain_or_value(code, from + n + 1, end, &mut spans);
                }
                None => plain_or_value(code, from, end, &mut spans),
            }
        }
        at += line.len();
    }
    spans
}

/// A YAML value: a plain scalar such as `value` or `two words` is a string to highlight.js, other values are read by `value`.
fn plain_or_value(code: &str, from: usize, to: usize, spans: &mut Spans) {
    let text = code[from..to].trim_start();
    let start = to - text.len();
    let plain = text.starts_with(|c: char| !"\"'#[{|>&*!-~0123456789".contains(c))
        && !matches!(
            text.trim_end(),
            "true" | "false" | "null" | "yes" | "no" | "True" | "False"
        );
    if !plain {
        return value(code, from, to, spans);
    }
    let stop = text.find(" #").unwrap_or(text.len());
    push(spans, start..start + text[..stop].trim_end().len(), Class::String);
    if stop < text.len() {
        push(spans, start + stop + 1..to, Class::Comment);
    }
}

fn toml(code: &str) -> Spans {
    let mut spans = Spans::new();
    let mut at = 0;
    for line in code.split_inclusive('\n') {
        let end = at + line.trim_end_matches(['\n', '\r']).len();
        let body = &code[at..end];
        let lead = body.len() - body.trim_start().len();
        let rest = &body[lead..];
        let from = at + lead;
        if rest.starts_with('#') {
            push(&mut spans, from..end, Class::Comment);
        } else if rest.starts_with('[') {
            let close = rest.rfind(']').map_or(rest.len(), |n| n + 1);
            push(&mut spans, from..from + close, Class::Title);
            value(code, from + close, end, &mut spans);
        } else if let Some(eq) = rest.find('=') {
            push(&mut spans, from..from + rest[..eq].trim_end().len(), Class::Number);
            value(code, from + eq + 1, end, &mut spans);
        } else {
            value(code, from, end, &mut spans);
        }
        at += line.len();
    }
    spans
}

fn css(code: &str) -> Spans {
    let bytes = code.as_bytes();
    let mut spans = Spans::new();
    // What each open `{` holds: declarations for a rule, more rules for an at-rule such as `@media`.
    let mut blocks: Vec<bool> = Vec::new();
    let mut at_rule = false;
    let mut nests = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        let declarations = blocks.last().copied().unwrap_or(false);
        if code[i..].starts_with("/*") {
            let end = code[i + 2..].find("*/").map_or(code.len(), |n| i + n + 4);
            push(&mut spans, i..end, Class::Comment);
            i = end;
        } else if b == b'"' || b == b'\'' {
            let end = string_end(bytes, i, false);
            push(&mut spans, i..end, Class::String);
            i = end;
        } else if b == b'{' {
            blocks.push(!nests);
            at_rule = false;
            nests = false;
            i += 1;
        } else if b == b'}' {
            blocks.pop();
            i += 1;
        } else if b == b'@' {
            let end = i + 1 + bytes[i + 1..].iter().take_while(|&&c| is_ident(c) || c == b'-').count();
            push(&mut spans, i..end, Class::Keyword);
            at_rule = true;
            nests = matches!(
                &code[i + 1..end],
                "media" | "supports" | "layer" | "container" | "scope" | "document"
            ) || code[i + 1..end].ends_with("keyframes");
            i = end;
        } else if b == b'!' && code[i + 1..].trim_start().starts_with("important") {
            let end = i + 1 + code[i + 1..].find("important").map_or(0, |n| n + 9);
            push(&mut spans, i..end, Class::Number);
            i = end;
        } else if b == b'#' && !declarations {
            let end = i + 1 + bytes[i + 1..].iter().take_while(|&&c| is_ident(c) || c == b'-').count();
            push(&mut spans, i..end, Class::Title);
            i = end;
        } else if b == b'#' {
            let end = i + 1 + bytes[i + 1..].iter().take_while(|c| c.is_ascii_hexdigit()).count();
            push(&mut spans, i..end, Class::Number);
            i = end;
        } else if b == b'.' && !declarations && bytes.get(i + 1).is_some_and(|&c| is_ident(c)) {
            let end = i + 1 + bytes[i + 1..].iter().take_while(|&&c| is_ident(c) || c == b'-').count();
            push(&mut spans, i..end, Class::Title);
            i = end;
        } else if b == b':' && !declarations && !at_rule {
            let colons = if bytes.get(i + 1) == Some(&b':') { 2 } else { 1 };
            let end = i
                + colons
                + bytes[i + colons..]
                    .iter()
                    .take_while(|&&c| is_ident(c) || c == b'-')
                    .count();
            push(&mut spans, i..end, Class::Tag);
            i = end;
        } else if b.is_ascii_digit() || (b == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            let mut end = i;
            while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b'.') {
                end += 1;
            }
            end += bytes[end..]
                .iter()
                .take_while(|&&c| c.is_ascii_alphabetic() || c == b'%')
                .count();
            push(&mut spans, i..end, Class::Number);
            i = end;
        } else if is_ident(b) || b == b'-' {
            let end = i + bytes[i..]
                .iter()
                .take_while(|&&c| is_ident(c) || c == b'-')
                .count()
                .max(1);
            let word = &code[i..end];
            let next = next_non_space(bytes, end);
            let class = if next == Some(b':') && (declarations || at_rule) {
                Some(Class::Number)
            } else if declarations {
                (next == Some(b'(')).then_some(Class::Type)
            } else if !at_rule && word.starts_with(|c: char| c.is_ascii_alphabetic()) {
                Some(Class::Keyword)
            } else {
                None
            };
            if let Some(class) = class {
                push(&mut spans, i..end, class);
            }
            i = end;
        } else {
            i += 1;
        }
    }
    spans
}

/// HTML and XML: tags and their punctuation, attributes, strings, comments and entities.
fn markup(code: &str) -> Spans {
    let bytes = code.as_bytes();
    let mut spans = Spans::new();
    let mut i = 0;
    while i < bytes.len() {
        let rest = &code[i..];
        if rest.starts_with("<!--") {
            let end = rest.find("-->").map_or(code.len(), |n| i + n + 3);
            push(&mut spans, i..end, Class::Comment);
            i = end;
        } else if rest.starts_with("<!") || rest.starts_with("<?") {
            let end = rest.find('>').map_or(code.len(), |n| i + n + 1);
            push(&mut spans, i..end, Class::Number);
            i = end;
        } else if bytes[i] == b'<' && bytes.get(i + 1).is_some_and(|&c| c == b'/' || c.is_ascii_alphabetic()) {
            let open = if bytes[i + 1] == b'/' { 2 } else { 1 };
            push(&mut spans, i..i + open, Class::Tag);
            let mut j = i + open;
            j += bytes[j..]
                .iter()
                .take_while(|&&c| is_ident(c) || c == b'-' || c == b':' || c == b'.')
                .count();
            push(&mut spans, i + open..j, Class::Tag);
            while j < bytes.len() && bytes[j] != b'>' {
                let c = bytes[j];
                if c == b'"' || c == b'\'' {
                    let end = string_end(bytes, j, true);
                    push(&mut spans, j..end, Class::String);
                    j = end;
                } else if is_ident(c) {
                    let end = j + bytes[j..]
                        .iter()
                        .take_while(|&&c| is_ident(c) || c == b'-' || c == b':' || c == b'.')
                        .count();
                    // An unquoted value is a string, an attribute name before `=` or on its own is an attribute.
                    let after_eq = bytes[..j].iter().rev().find(|c| !c.is_ascii_whitespace()) == Some(&b'=');
                    push(&mut spans, j..end, if after_eq { Class::String } else { Class::Number });
                    j = end;
                } else {
                    j += 1;
                }
            }
            let close = if j < bytes.len() { j + 1 } else { j };
            let from = if j > 0 && bytes[j - 1] == b'/' && j < bytes.len() {
                j - 1
            } else {
                j
            };
            push(&mut spans, from..close, Class::Tag);
            i = close;
        } else if bytes[i] == b'&'
            && rest[1..]
                .find(';')
                .is_some_and(|n| n < 10 && rest[1..=n].bytes().all(|c| c.is_ascii_alphanumeric() || c == b'#'))
        {
            let end = i + rest.find(';').unwrap_or(0) + 1;
            push(&mut spans, i..end, Class::Number);
            i = end;
        } else {
            i += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::{Class, Palette, highlight};
    use gpui_kit::{Hsla, rgb};

    /// The spans as `(text, class)`, to read a case at a glance.
    fn read<'a>(lang: &str, code: &'a str) -> Vec<(&'a str, Class)> {
        highlight(lang, code)
            .expect("a known language")
            .into_iter()
            .map(|(r, c)| (&code[r], c))
            .collect()
    }

    #[test]
    fn typescript_reads_keywords_strings_numbers_and_calls() {
        use Class::*;
        assert_eq!(
            read("ts", "const x: number = foo(1, \"a\"); // c"),
            [
                ("const", Keyword),
                ("number", Type),
                ("foo", Title),
                ("1", Number),
                ("\"a\"", String),
                ("// c", Comment),
            ]
        );
    }

    #[test]
    fn a_declared_name_is_a_title() {
        use Class::*;
        assert_eq!(
            read("tsx", "export function greet(name) {}"),
            [("export", Keyword), ("function", Keyword), ("greet", Title)]
        );
        assert_eq!(read("rs", "pub struct A;")[2], ("A", Title));
    }

    #[test]
    fn a_template_literal_leaves_its_substitution_as_code() {
        use Class::*;
        assert_eq!(read("js", "`a ${b} c`"), [("`a ", String), (" c`", String)]);
    }

    #[test]
    fn rust_reads_lifetimes_attributes_and_macros() {
        use Class::*;
        let got = read(
            "rust",
            "#[derive(Debug)]\nfn f<'a>(x: &'a str) { println!(\"{}\", 1); }",
        );
        assert!(got.contains(&("#[derive(Debug)]", Number)));
        assert!(got.contains(&("'a", Number)));
        assert!(got.contains(&("str", Type)));
        assert!(got.contains(&("println!", Type)));
        assert!(got.contains(&("\"{}\"", String)));
        assert!(got.contains(&("f", Title)));
        // A char literal is a string, not a lifetime.
        assert_eq!(read("rust", "'x'"), [("'x'", String)]);
    }

    #[test]
    fn python_reads_decorators_prefixed_and_triple_strings() {
        use Class::*;
        let got = read(
            "py",
            "@dec\ndef f(a):\n    \"\"\"doc\"\"\"\n    return f\"x{a}\"  # c\n",
        );
        assert_eq!(got[0], ("@dec", Number));
        assert!(got.contains(&("f", Title)));
        assert!(got.contains(&("\"\"\"doc\"\"\"", String)));
        assert!(got.contains(&("f\"x{a}\"", String)));
        assert!(got.contains(&("# c", Comment)));
    }

    #[test]
    fn bash_reads_variables_inside_double_quotes() {
        use Class::*;
        let got = read(
            "bash",
            "#!/bin/bash\nFOO=\"bar $BAR\"\nif [ -f x ]; then echo \"hi\"; fi # c",
        );
        assert_eq!(got[0], ("#!/bin/bash", Number));
        assert!(got.contains(&("\"bar ", String)));
        assert!(got.contains(&("$BAR", Type)));
        assert!(got.contains(&("echo", Type)));
        assert!(got.contains(&("then", Keyword)));
        assert!(got.contains(&("# c", Comment)));
        // `#` inside a word is not a comment.
        assert!(read("sh", "echo a#b").iter().all(|(_, c)| *c != Comment));
    }

    #[test]
    fn json_keys_are_attributes() {
        use Class::*;
        assert_eq!(
            read("json", "{\"a\": [true, null, \"x\", -1.5e3]}"),
            [
                ("\"a\"", Number),
                ("true", Keyword),
                ("null", Keyword),
                ("\"x\"", String),
                ("-1.5e3", Number),
            ]
        );
    }

    #[test]
    fn yaml_reads_keys_values_and_comments() {
        use Class::*;
        let got = read("yaml", "# c\nkey: value\nlist:\n  - a: 1\n  - \"s\"\nflag: true\n");
        assert_eq!(got[0], ("# c", Comment));
        assert!(got.contains(&("key:", Number)));
        assert!(got.contains(&("value", String)));
        assert!(got.contains(&("a:", Number)));
        assert!(got.contains(&("1", Number)));
        assert!(got.contains(&("\"s\"", String)));
        assert!(got.contains(&("true", Keyword)));
    }

    #[test]
    fn toml_reads_sections_and_keys() {
        use Class::*;
        let got = read("toml", "[package]\nname = \"x\" # c\nn = 3\nok = true\n");
        assert_eq!(got[0], ("[package]", Title));
        assert!(got.contains(&("name", Number)));
        assert!(got.contains(&("\"x\"", String)));
        assert!(got.contains(&("# c", Comment)));
        assert!(got.contains(&("3", Number)));
        assert!(got.contains(&("true", Keyword)));
    }

    #[test]
    fn diff_marks_lines_by_their_first_character() {
        use Class::*;
        assert_eq!(
            read("diff", "--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@ fn x\n context\n-old\n+new\n"),
            [
                ("--- a/x", Comment),
                ("+++ b/x", Comment),
                ("@@ -1,2 +1,2 @@", Number),
                ("-old", Deletion),
                ("+new", Addition),
            ]
        );
    }

    #[test]
    fn css_reads_selectors_properties_and_values() {
        use Class::*;
        let got = read(
            "css",
            "@media (min-width: 600px) { .a > b:hover { color: #fff; margin: 0 1.5rem !important; } }",
        );
        assert!(got.contains(&("@media", Keyword)));
        assert!(got.contains(&(".a", Title)));
        assert!(got.contains(&("b", Keyword)));
        assert!(got.contains(&(":hover", Tag)));
        assert!(got.contains(&("color", Number)));
        assert!(got.contains(&("#fff", Number)));
        assert!(got.contains(&("1.5rem", Number)));
        assert!(got.contains(&("!important", Number)));
    }

    #[test]
    fn html_reads_tags_attributes_and_strings() {
        use Class::*;
        let got = read("html", "<div class=\"a\">x &amp; <b>y</b><!-- c --></div>");
        assert!(got.contains(&("<div", Tag)));
        assert!(got.contains(&("class", Number)));
        assert!(got.contains(&("\"a\"", String)));
        assert!(got.contains(&("&amp;", Number)));
        assert!(got.contains(&("</b>", Tag)));
        assert!(got.contains(&("<!-- c -->", Comment)));
    }

    #[test]
    fn sql_keywords_match_in_any_case() {
        use Class::*;
        let got = read("sql", "-- c\nselect a from t where b = 'x' and c > 10;");
        assert_eq!(got[0], ("-- c", Comment));
        assert!(got.contains(&("select", Keyword)));
        assert!(got.contains(&("'x'", String)));
        assert!(got.contains(&("10", Number)));
    }

    #[test]
    fn go_and_the_c_family_read_comments_strings_numbers_and_types() {
        use Class::*;
        let go = read("go", "func f(a int) string { return `raw` + \"s\" } // c");
        assert!(go.contains(&("func", Keyword)));
        assert!(go.contains(&("int", Type)));
        assert!(go.contains(&("`raw`", String)));
        assert!(go.contains(&("// c", Comment)));
        let c = read(
            "c",
            "#include <stdio.h>\nint main() { char c = 'x'; return 0x1F; } /* b */",
        );
        assert!(c.contains(&("#", Number)));
        assert!(c.contains(&("include", Keyword)));
        assert!(c.contains(&("<stdio.h>", String)));
        assert!(c.contains(&("int", Type)));
        assert!(c.contains(&("'x'", String)));
        assert!(c.contains(&("0x1F", Number)));
        assert!(c.contains(&("/* b */", Comment)));
        assert!(read("java", "public class A extends B {}").contains(&("A", Title)));
        assert!(read("cs", "using System; var y = null;").contains(&("null", Keyword)));
        assert!(read("cpp", "template<typename T> class C {};").contains(&("C", Title)));
    }

    #[test]
    fn a_language_without_a_grammar_is_not_highlighted() {
        assert!(highlight("brainfuck", "+++").is_none());
        assert!(highlight("", "x").is_none());
    }

    #[test]
    fn spans_are_sorted_apart_and_on_char_boundaries() {
        for (lang, code) in [
            ("ts", "const s = `สวัสดี ${x} ไทย`; // ภาษา\nlet é = 'ü';"),
            ("py", "x = f'''ไทย''' + \"é\""),
            ("css", ".ไทย { content: \"é\"; }"),
            ("html", "<p title='ไทย'>é &amp; ü</p>"),
            ("yaml", "คีย์: ค่า # หมายเหตุ"),
            ("toml", "ชื่อ = \"ค่า\""),
            ("diff", "+ไทย\n-é"),
            ("bash", "echo \"ไทย $X é\""),
        ] {
            let spans = highlight(lang, code).expect("known");
            let mut end = 0;
            for (range, _) in spans {
                assert!(range.start >= end, "{lang}: overlap at {range:?}");
                assert!(
                    code.is_char_boundary(range.start) && code.is_char_boundary(range.end),
                    "{lang}: {range:?}"
                );
                end = range.end;
            }
        }
    }

    #[test]
    fn the_palette_is_the_pages() {
        let p = Palette::new(false);
        assert_eq!(Class::Keyword.color(&p), Hsla::from(rgb(0xcf222e)));
        assert_eq!(Palette::new(true).text, Hsla::from(rgb(0xe6edf3)));
        assert!(Class::Addition.tint(&p).is_some());
        assert!(Class::Keyword.tint(&p).is_none());
        assert!(Class::Comment.italic());
    }
}

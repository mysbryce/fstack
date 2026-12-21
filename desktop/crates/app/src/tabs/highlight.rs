//! The editor's highlighting: the page's highlight.js classes (`.hljs-*` in `client/src/index.css`) as seven colors, for the
//! kinds of file people open most. highlight.js's own grammars are far larger; this lexer follows what they give on the
//! constructs of `fixtures/code` (a test compares the two), and leaves the rest of a file in the text color.
// shortcut: TypeScript and JavaScript, Rust, JSON, Python, the C family and `#` files only, by regex-free scanning; other
// kinds show plain. Move to tree-sitter (`gpui-kit`'s `tree-sitter-languages`) when more are needed.

use gpui_kit::component::input::{
    EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter, InputHighlighterFactory, Rope,
};
use gpui_kit::{Context, HighlightStyle, SharedString, Window};
use std::ops::Range;

/// The color a token takes: highlight.js's classes, as `index.css` groups them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// keyword, literal.
    Keyword,
    /// title (function and class names).
    Title,
    Str,
    /// number, attr, property, meta, constants.
    Number,
    /// type, built_in, params, variable.
    Type,
    Comment,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Js,
    Rust,
    Json,
    Python,
    /// C, C++, Java, C#, Go, Kotlin, Swift, PHP, Dart.
    CLike,
    /// Shell, YAML, TOML, INI.
    Hash,
    /// Any other file: its text in the code color, as the page shows it.
    Plain,
}

impl Lang {
    /// The kind of a file by its extension, or its whole name.
    pub fn of(file: &str) -> Option<Lang> {
        let name = file.rsplit('/').next().unwrap_or(file).to_lowercase();
        let ext = name.rsplit('.').next().unwrap_or("");
        Some(match ext {
            "ts" | "mts" | "cts" | "tsx" | "js" | "mjs" | "cjs" | "jsx" => Lang::Js,
            "rs" => Lang::Rust,
            "json" | "jsonc" | "json5" => Lang::Json,
            "py" | "pyi" => Lang::Python,
            "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "java" | "cs" | "go" | "kt" | "kts" | "swift" | "php"
            | "dart" => Lang::CLike,
            "sh" | "bash" | "zsh" | "yml" | "yaml" | "toml" | "ini" | "conf" | "cfg" => Lang::Hash,
            _ if matches!(name.as_str(), "makefile" | "dockerfile") => Lang::Hash,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Lang::Js => "javascript",
            Lang::Rust => "rust",
            Lang::Json => "json",
            Lang::Python => "python",
            Lang::CLike => "clike",
            Lang::Hash => "hash",
            Lang::Plain => "plain",
        }
    }

    fn from_name(name: &str) -> Option<Lang> {
        [
            Lang::Js,
            Lang::Rust,
            Lang::Json,
            Lang::Python,
            Lang::CLike,
            Lang::Hash,
            Lang::Plain,
        ]
        .into_iter()
        .find(|l| l.name() == name)
    }

    fn keywords(self) -> &'static [&'static str] {
        match self {
            Lang::Js => &[
                "export",
                "import",
                "from",
                "default",
                "as",
                "const",
                "let",
                "var",
                "function",
                "class",
                "interface",
                "type",
                "extends",
                "implements",
                "new",
                "return",
                "if",
                "else",
                "for",
                "while",
                "do",
                "of",
                "in",
                "switch",
                "case",
                "break",
                "continue",
                "throw",
                "try",
                "catch",
                "finally",
                "async",
                "await",
                "private",
                "public",
                "protected",
                "readonly",
                "static",
                "abstract",
                "enum",
                "declare",
                "namespace",
                "module",
                "typeof",
                "instanceof",
                "delete",
                "yield",
                "get",
                "set",
                "constructor",
                "keyof",
                "satisfies",
                "is",
                "true",
                "false",
                "null",
                "undefined",
                "NaN",
                "Infinity",
            ],
            Lang::Rust => &[
                "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
                "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref",
                "return", "self", "Self", "static", "struct", "super", "trait", "true", "type", "unsafe", "use",
                "where", "while", "Some", "None",
            ],
            Lang::Json => &["true", "false", "null"],
            Lang::Plain => &[],
            Lang::Python => &[
                "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif", "else",
                "except", "finally", "for", "from", "global", "if", "import", "in", "is", "lambda", "nonlocal", "not",
                "or", "pass", "raise", "return", "try", "while", "with", "yield", "True", "False", "None",
            ],
            Lang::CLike => &[
                "if",
                "else",
                "for",
                "while",
                "do",
                "switch",
                "case",
                "default",
                "break",
                "continue",
                "return",
                "func",
                "function",
                "fn",
                "def",
                "class",
                "struct",
                "enum",
                "interface",
                "type",
                "import",
                "package",
                "using",
                "namespace",
                "new",
                "delete",
                "public",
                "private",
                "protected",
                "static",
                "final",
                "const",
                "let",
                "var",
                "val",
                "fun",
                "true",
                "false",
                "null",
                "nil",
                "this",
                "self",
                "super",
                "try",
                "catch",
                "throw",
                "throws",
                "finally",
                "in",
                "is",
                "as",
                "extends",
                "implements",
                "abstract",
                "override",
                "virtual",
                "go",
                "defer",
                "chan",
                "range",
                "select",
                "goto",
                "typedef",
                "sizeof",
                "extern",
                "template",
            ],
            Lang::Hash => &[
                "true", "false", "null", "if", "then", "else", "elif", "fi", "for", "do", "done", "while", "in",
                "case", "esac", "function",
            ],
        }
    }

    /// highlight.js's `type` and `built_in` names, and `this`-like variables: the type color.
    fn types(self) -> &'static [&'static str] {
        match self {
            Lang::Js => &[
                "string",
                "number",
                "boolean",
                "any",
                "unknown",
                "never",
                "void",
                "object",
                "symbol",
                "bigint",
                "this",
                "super",
                "console",
                "window",
                "document",
                "globalThis",
                "module",
                "global",
            ],
            Lang::Rust => &[
                "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize", "f32", "f64",
                "str", "char", "bool", "Box", "Option", "Result", "String", "Vec",
            ],
            Lang::Python => &[
                "print", "len", "range", "int", "str", "list", "dict", "set", "tuple", "bool", "float", "type",
                "super", "self", "cls",
            ],
            Lang::CLike => &[
                "int", "long", "short", "char", "float", "double", "bool", "boolean", "string", "byte", "void", "i32",
                "i64", "u32", "u64", "f64",
            ],
            Lang::Json | Lang::Hash | Lang::Plain => &[],
        }
    }
}

fn ident_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_' || c == b'$'
}

fn ident_part(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'$'
}

/// A name in CamelCase: class-like, as highlight.js's JavaScript marks it.
fn camel(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_uppercase()) && word.chars().any(|c| c.is_ascii_lowercase())
}

fn constant(word: &str) -> bool {
    word.len() > 1
        && word.starts_with(|c: char| c.is_ascii_uppercase())
        && !word.chars().any(|c| c.is_ascii_lowercase())
}

/// Where the string opened at `i` ends: past its closing quote, or at the end of its line (a template or a Python
/// triple-quoted one runs on).
fn string_end(b: &[u8], i: usize, lang: Lang) -> usize {
    let quote = b[i];
    let triple = lang == Lang::Python && b[i..].starts_with(&[quote; 3]);
    let multiline = triple || (quote == b'`' && lang == Lang::Js);
    let mut j = i + if triple { 3 } else { 1 };
    while j < b.len() {
        match b[j] {
            b'\\' => j += 2,
            c if c == quote && (!triple || b[j..].starts_with(&[quote; 3])) => return j + if triple { 3 } else { 1 },
            b'\n' if !multiline => return j,
            _ => j += 1,
        }
    }
    b.len()
}

fn skip_space(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && matches!(b[i], b' ' | b'\t') {
        i += 1;
    }
    i
}

/// What the words around a word say about it.
struct Around<'a> {
    /// The two words before it, when nothing but white space lies between.
    prev: &'a str,
    prev2: &'a str,
    /// Right after a `.`: a member.
    dot: bool,
    /// Followed by `(`, or by `:` or `?:` as an object key and a type's member is.
    called: bool,
    keyed: bool,
}

/// The color highlight.js gives a word, by what it is and where it stands.
fn word_tone(lang: Lang, word: &str, at: &Around) -> Option<Tone> {
    if lang == Lang::Json {
        return lang.keywords().contains(&word).then_some(Tone::Keyword);
    }
    if at.dot {
        // A call is a title; any other member is a property, which Rust leaves plain.
        return if at.called {
            Some(Tone::Title)
        } else {
            (lang == Lang::Js).then_some(Tone::Number)
        };
    }
    if lang == Lang::Rust && at.called && matches!(word, "Some" | "Ok" | "Err") {
        return Some(Tone::Title);
    }
    if lang.keywords().contains(&word) {
        return Some(Tone::Keyword);
    }
    if matches!(at.prev, "function" | "fn" | "def" | "func" | "fun") {
        return Some(Tone::Title);
    }
    if matches!(
        at.prev,
        "class" | "interface" | "type" | "enum" | "new" | "implements" | "struct" | "trait" | "impl" | "mod"
    ) {
        return Some(Tone::Title);
    }
    // `class A extends B`: the parent is inherited, in the type color.
    if at.prev == "extends" {
        return Some(Tone::Type);
    }
    if lang == Lang::Rust && (at.prev == "let" || (at.prev == "mut" && at.prev2 == "let")) {
        return Some(Tone::Type);
    }
    if lang.types().contains(&word) {
        return Some(Tone::Type);
    }
    if at.called {
        return Some(Tone::Title);
    }
    if lang != Lang::Js {
        return None;
    }
    if constant(word) || at.keyed {
        Some(Tone::Number)
    } else if camel(word) {
        Some(Tone::Title)
    } else {
        None
    }
}

/// The tokens of `text` that have a color, in order, without overlap.
pub fn lex(lang: Lang, text: &str) -> Vec<(Range<usize>, Tone)> {
    if lang == Lang::Plain {
        return Vec::new();
    }
    let b = text.as_bytes();
    let mut out: Vec<(Range<usize>, Tone)> = Vec::new();
    let (mut i, mut prev, mut prev2, mut dot) = (0, "", "", false);
    // `function name(` opens a parameter list, which highlight.js colors as a whole: (where it starts, depth).
    let (mut params_next, mut params): (bool, Option<(usize, u32)>) = (false, None);
    while i < b.len() {
        let c = b[i];
        let rest = &b[i..];
        let line_comment = match lang {
            Lang::Js | Lang::CLike | Lang::Rust | Lang::Json => rest.starts_with(b"//"),
            Lang::Python | Lang::Hash => c == b'#',
            Lang::Plain => false,
        };
        if line_comment || (matches!(lang, Lang::Js | Lang::CLike | Lang::Rust | Lang::Json) && rest.starts_with(b"/*"))
        {
            let end = if line_comment {
                memchr(b'\n', b, i)
            } else {
                text[i + 2..].find("*/").map_or(b.len(), |k| i + 2 + k + 2)
            };
            out.push((i..end, Tone::Comment));
            i = end;
            continue;
        }
        if lang == Lang::Rust && (rest.starts_with(b"#[") || rest.starts_with(b"#![")) {
            let end = (memchr(b']', b, i) + 1).min(b.len());
            out.push((i..end, Tone::Number));
            i = end;
            continue;
        }
        if lang == Lang::Rust && c == b'\'' {
            // A lifetime is `'a`; a character has its closing quote right after one character.
            let ident = rest.get(1).copied().is_some_and(ident_start);
            let closed = rest.get(2) == Some(&b'\'') || rest.get(1) == Some(&b'\\');
            let end = if ident && !closed {
                let mut j = i + 1;
                while j < b.len() && ident_part(b[j]) {
                    j += 1;
                }
                out.push((i..j, Tone::Number));
                i = j;
                continue;
            } else {
                string_end(b, i, lang)
            };
            out.push((i..end, Tone::Str));
            i = end;
            continue;
        }
        if c == b'"' || (c == b'\'' && lang != Lang::Rust) || (c == b'`' && lang == Lang::Js) {
            let end = string_end(b, i, lang);
            // A JSON string before a colon is a key: highlight.js's `attr`.
            let key = lang == Lang::Json && b.get(skip_space(b, end)) == Some(&b':');
            out.push((i..end, if key { Tone::Number } else { Tone::Str }));
            i = end;
            (prev, prev2, dot) = ("", "", false);
            continue;
        }
        if c.is_ascii_digit() && !dot {
            let mut j = i + 1;
            while j < b.len()
                && (b[j].is_ascii_alphanumeric()
                    || b[j] == b'_'
                    || (b[j] == b'.' && b.get(j + 1).is_some_and(u8::is_ascii_digit))
                    || (matches!(b[j], b'+' | b'-')
                        && matches!(b[j - 1], b'e' | b'E')
                        && !text[i..j].starts_with("0x")))
            {
                j += 1;
            }
            out.push((i..j, Tone::Number));
            i = j;
            (prev, prev2) = ("", "");
            continue;
        }
        if ident_start(c) {
            let mut j = i + 1;
            while j < b.len() && ident_part(b[j]) {
                j += 1;
            }
            let word = &text[i..j];
            let next = skip_space(b, j);
            let at = Around {
                prev,
                prev2,
                dot,
                called: b.get(next) == Some(&b'('),
                keyed: (b.get(next) == Some(&b':') && b.get(next + 1) != Some(&b':'))
                    || (b.get(next) == Some(&b'?') && b.get(next + 1) == Some(&b':')),
            };
            if let Some(tone) = word_tone(lang, word, &at) {
                out.push((i..j, tone));
            }
            // Only the JavaScript `function` keyword has a parameter list that highlight.js colors as one.
            params_next = lang == Lang::Js && prev == "function" && !dot;
            (prev2, prev, dot, i) = (prev, word, false, j);
            continue;
        }
        match c {
            b'.' if !rest.starts_with(b"..") => dot = true,
            b'(' => {
                match &mut params {
                    Some((_, depth)) => *depth += 1,
                    None if params_next => params = Some((i + 1, 1)),
                    None => {}
                }
                dot = false;
            }
            b')' => {
                if let Some((from, depth)) = &mut params {
                    *depth -= 1;
                    if *depth == 0 {
                        let from = *from;
                        fill(&mut out, from..i, Tone::Type, text);
                        params = None;
                    }
                }
                dot = false;
            }
            b' ' | b'\t' | b'\r' | b'\n' => {}
            _ => dot = false,
        }
        if !matches!(c, b' ' | b'\t' | b'\r' | b'\n') {
            (prev, prev2) = ("", "");
            params_next &= c == b'(';
        }
        i += 1;
    }
    out
}

fn memchr(byte: u8, b: &[u8], from: usize) -> usize {
    b[from..].iter().position(|c| *c == byte).map_or(b.len(), |k| from + k)
}

/// Colors the part of `range` that no token has with `tone`, keeping the tokens in order.
fn fill(out: &mut Vec<(Range<usize>, Tone)>, range: Range<usize>, tone: Tone, text: &str) {
    let first = out.partition_point(|(r, _)| r.end <= range.start);
    let mut gaps = Vec::new();
    let mut at = range.start;
    for (r, _) in &out[first..] {
        if r.start >= range.end {
            break;
        }
        if r.start > at {
            gaps.push(at..r.start);
        }
        at = r.end;
    }
    if at < range.end {
        gaps.push(at..range.end);
    }
    for gap in gaps {
        // White space has no glyph: leave it out, so a run ends where the text does.
        let trimmed = text[gap.clone()].trim_matches(|c: char| c.is_whitespace());
        if trimmed.is_empty() {
            continue;
        }
        let start = gap.start + (text[gap.clone()].len() - text[gap.clone()].trim_start().len());
        out.push((start..start + trimmed.len(), tone));
    }
    out.sort_by_key(|(r, _)| r.start);
}

impl Tone {
    /// The name the theme's `highlight.syntax` has its color under: `tools/theme.ts` sets these from the page's `--code-*`.
    fn name(self) -> &'static str {
        match self {
            Tone::Keyword => "keyword",
            Tone::Title => "title",
            Tone::Str => "string",
            Tone::Number => "number",
            Tone::Type => "type",
            Tone::Comment => "comment",
        }
    }
}

/// The editor's highlighter: the file's kind, colored by the theme.
pub struct CodeHighlighter {
    lang: Lang,
    runs: Vec<(Range<usize>, Tone)>,
}

impl CodeHighlighter {
    pub fn factory() -> InputHighlighterFactory {
        std::rc::Rc::new(|name| {
            Lang::from_name(name)
                .map(|lang| Box::new(CodeHighlighter { lang, runs: Vec::new() }) as Box<dyn InputHighlighter>)
        })
    }

    /// The name the editor is given for a file's kind.
    pub fn language(file: &str) -> &'static str {
        Lang::of(file).unwrap_or(Lang::Plain).name()
    }
}

impl InputHighlighter for CodeHighlighter {
    fn language(&self) -> SharedString {
        self.lang.name().into()
    }

    fn update(&mut self, _: Option<InputEdit>, text: &Rope, _: bool, _: &mut Window, _: &mut Context<EditorState>) {
        self.runs = lex(self.lang, &text.to_string());
    }

    fn styles(&self, range: &Range<usize>, theme: &dyn HighlightStyleResolver) -> Vec<(Range<usize>, HighlightStyle)> {
        // Text no token colors is the page's `.hljs` color.
        let plain = theme.style("variable").unwrap_or_default();
        let mut out = Vec::new();
        let mut at = range.start;
        let first = self.runs.partition_point(|(r, _)| r.end <= range.start);
        for (r, tone) in &self.runs[first..] {
            if r.start >= range.end {
                break;
            }
            let (start, end) = (r.start.max(range.start), r.end.min(range.end));
            if start > at {
                out.push((at..start, plain));
            }
            out.push((start..end, theme.style(tone.name()).unwrap_or(plain)));
            at = end;
        }
        if at < range.end {
            out.push((at..range.end, plain));
        }
        out
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::{Lang, Tone, lex};

    /// `(word, tone)` of the tokens in `text`, the way highlight.js names them.
    fn tones(lang: Lang, text: &str) -> Vec<(&str, Tone)> {
        lex(lang, text).into_iter().map(|(r, t)| (&text[r], t)).collect()
    }

    /// The lines of `text`, each followed by a ruler with a letter under every colored character: the golden's form.
    fn ruler(lang: Lang, text: &str) -> String {
        let mut letters = vec!['.'; text.len()];
        for (range, tone) in lex(lang, text) {
            letters[range].fill(match tone {
                Tone::Keyword => 'k',
                Tone::Title => 't',
                Tone::Str => 's',
                Tone::Number => 'n',
                Tone::Type => 'y',
                Tone::Comment => 'c',
            });
        }
        let mut at = 0;
        let mut out = String::new();
        for line in text.split('\n') {
            let under: String = line
                .char_indices()
                .map(|(i, c)| if c.is_whitespace() { ' ' } else { letters[at + i] })
                .collect();
            out += &format!("{line}\n{}\n", under.trim_end());
            at += line.len() + 1;
        }
        out
    }

    /// `desktop/tools/highlight.ts` colored these files with lowlight and the page's `.hljs-*` rules.
    #[test]
    fn the_code_fixtures_are_colored_as_the_page_colors_them() {
        let cases = [
            (
                Lang::Js,
                include_str!("../../../../fixtures/code/web/cart.ts"),
                include_str!("../../../../fixtures/highlight/web-cart.ts.tones"),
            ),
            (
                Lang::Rust,
                include_str!("../../../../fixtures/code/src/lib.rs"),
                include_str!("../../../../fixtures/highlight/src-lib.rs.tones"),
            ),
        ];
        for (lang, source, golden) in cases {
            let (got, want) = (ruler(lang, source), golden.replace("\r\n", "\n"));
            let pairs = got.lines().zip(want.lines()).enumerate();
            if let Some((n, (g, w))) = pairs.clone().find(|(_, (g, w))| g != w) {
                panic!("{lang:?}, line {}: got {g:?}, want {w:?}", n / 2 + 1);
            }
            assert_eq!(got.lines().count(), want.lines().count());
        }
    }

    #[test]
    fn json_keys_are_attributes() {
        use Tone::*;
        assert_eq!(
            tones(Lang::Json, r#"{"a": [1, "b", true]}"#),
            [("\"a\"", Number), ("1", Number), ("\"b\"", Str), ("true", Keyword)]
        );
        // Like highlight.js's json, which tsconfig.json and the like need.
        assert_eq!(
            tones(Lang::Json, "// a\n{} /* b */ # c"),
            [("// a", Comment), ("/* b */", Comment)]
        );
    }

    #[test]
    fn a_file_kind_is_known_by_its_extension() {
        assert_eq!(Lang::of("web/cart.ts"), Some(Lang::Js));
        assert_eq!(Lang::of("src/LIB.RS"), Some(Lang::Rust));
        assert_eq!(Lang::of("Makefile"), Some(Lang::Hash));
        assert_eq!(Lang::of("notes.txt"), None);
    }

    #[test]
    fn strings_comments_and_templates_run_to_their_end() {
        use Tone::*;
        assert_eq!(
            tones(Lang::Js, "`a\nb ${c}` /* x\ny */ 'q\\'r' z"),
            [("`a\nb ${c}`", Str), ("/* x\ny */", Comment), ("'q\\'r'", Str)]
        );
        assert_eq!(
            tones(Lang::Python, "x = '''a\nb''' # c"),
            [("'''a\nb'''", Str), ("# c", Comment)]
        );
        // An unclosed string stops at the line's end, and nothing runs off the text.
        assert_eq!(tones(Lang::Js, "\"abc\nlet"), [("\"abc", Str), ("let", Keyword)]);
        assert_eq!(tones(Lang::Js, "/* open"), [("/* open", Comment)]);
    }
}

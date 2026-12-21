//! `client/src/components/common/file-icon.tsx`: a file's or folder's icon, colored by its kind.

use crate::fonts;
use crate::theme::Tokens;
use crate::ui::icon;
use gpui_kit::*;

/// A stroked glyph (`icons/glyph-*.svg`, the page's paths), or a filled tag with a short label for languages best known by
/// their letters.
#[derive(Clone, Copy)]
enum Look {
    Glyph(&'static str),
    Label(&'static str),
}

/// Theme colors, so every icon reads in light and dark.
#[derive(Clone, Copy)]
enum Tone {
    Blue,
    Sky,
    Amber,
    Green,
    Red,
    Purple,
    Orange,
    Gray,
    Muted,
}

impl Tone {
    fn color(self, tk: &Tokens) -> Hsla {
        match self {
            Tone::Blue => tk.info,
            Tone::Sky => tk.code_number,
            Tone::Amber => tk.warn,
            Tone::Green => tk.ok,
            Tone::Red => tk.code_keyword,
            Tone::Purple => tk.code_title,
            Tone::Orange => tk.code_type,
            Tone::Gray => tk.code_comment,
            Tone::Muted => tk.muted_foreground,
        }
    }
}

use Look::{Glyph, Label};
use Tone::*;

const FILE: (Tone, Look) = (Gray, Glyph("file"));
const TEST: (Tone, Look) = (Green, Glyph("flask"));
const ENV: (Tone, Look) = (Amber, Glyph("settings"));

/// Extensions and whole names, as the page's TABLE lists them: a test compares the two.
const TABLE: &[(Tone, Look, &str)] = &[
    (Blue, Label("TS"), "ts mts cts"),
    (Amber, Label("JS"), "js mjs cjs"),
    (Sky, Glyph("atom"), "tsx jsx"),
    (Amber, Glyph("braces"), "json jsonc json5"),
    (Orange, Glyph("markup"), "html htm xml xhtml vue svelte astro"),
    (Purple, Glyph("hash"), "css scss sass less styl"),
    (Blue, Glyph("markdown"), "md mdx markdown"),
    (Gray, Glyph("text"), "txt log rst license licence notice authors"),
    (
        Purple,
        Glyph("image"),
        "png jpg jpeg gif webp avif bmp ico tif tiff heic",
    ),
    (Orange, Glyph("image"), "svg"),
    (Red, Glyph("video"), "mp4 mov webm mkv avi m4v"),
    (Red, Glyph("audio"), "mp3 wav ogg flac m4a aac opus"),
    (Amber, Glyph("archive"), "zip tar gz tgz bz2 xz 7z rar zst"),
    (Red, Label("PDF"), "pdf"),
    (Green, Glyph("shell"), "sh bash zsh fish ps1 psm1 bat cmd"),
    (Orange, Glyph("shell"), "makefile justfile"),
    (
        Gray,
        Glyph("settings"),
        "yml yaml toml ini conf cfg properties editorconfig npmrc",
    ),
    (Blue, Glyph("settings"), "dockerfile containerfile dockerignore"),
    (Gray, Glyph("lock"), "lock lockb package-lock.json pnpm-lock.yaml"),
    (Orange, Glyph("git"), "gitignore gitattributes gitmodules gitkeep"),
    (Sky, Glyph("database"), "sql db sqlite sqlite3 prisma"),
    (Purple, Glyph("font"), "ttf otf woff woff2"),
    (Sky, Label("PY"), "py pyi"),
    (Blue, Label("GO"), "go"),
    (Orange, Label("RS"), "rs"),
    (Red, Label("JV"), "java"),
    (Purple, Label("KT"), "kt kts"),
    (Blue, Label("C"), "c"),
    (Purple, Label("H"), "h hpp"),
    (Blue, Label("C++"), "cpp cc cxx"),
    (Purple, Label("C#"), "cs"),
    (Red, Label("RB"), "rb"),
    (Purple, Label("PHP"), "php"),
    (Orange, Label("SW"), "swift"),
    (Blue, Label("LUA"), "lua"),
    (Sky, Label("DT"), "dart"),
    (Amber, Label("ZIG"), "zig"),
];

fn lookup(key: &str) -> Option<(Tone, Look)> {
    TABLE
        .iter()
        .find(|(_, _, keys)| keys.split(' ').any(|k| k == key))
        .map(|(tone, look, _)| (*tone, *look))
}

/// `name.test.ts`, `x.spec.mjs`: a test file of any JS or TS kind.
fn is_test(name: &str) -> bool {
    let Some((rest, ext)) = name.rsplit_once('.') else {
        return false;
    };
    let ext = ext.strip_prefix(['c', 'm']).unwrap_or(ext);
    matches!(ext, "js" | "jsx" | "ts" | "tsx") && (rest.ends_with(".test") || rest.ends_with(".spec"))
}

fn pick(path: &str) -> (Tone, Look) {
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    if is_test(&name) {
        return TEST;
    }
    if name.starts_with(".env") {
        return ENV;
    }
    lookup(&name)
        .or_else(|| lookup(name.rsplit('.').next().unwrap_or(&name)))
        .unwrap_or(FILE)
}

/// A file's icon, `size` square.
pub fn file_icon(tk: &Tokens, name: &str, size: Pixels) -> AnyElement {
    let (tone, look) = pick(name);
    draw(tk, tone, look, size)
}

/// A folder's icon: open when its row is.
pub fn dir_icon(tk: &Tokens, open: bool, size: Pixels) -> AnyElement {
    draw(tk, Muted, Glyph(if open { "folder-open" } else { "folder" }), size)
}

fn draw(tk: &Tokens, tone: Tone, look: Look, size: Pixels) -> AnyElement {
    let color = tone.color(tk);
    match look {
        Glyph(name) => icon(&format!("glyph-{name}"), size, color).into_any_element(),
        Label(label) => {
            // The page's tag: a 15 by 12 rounded box in a 16 box, its letters in the page's background.
            let unit = size / 16.;
            let long = label.chars().count() > 2;
            div()
                .flex_none()
                .size(size)
                .relative()
                .child(
                    div()
                        .absolute()
                        .left(unit * 0.5)
                        .top(unit * 2.)
                        .w(unit * 15.)
                        .h(unit * 12.)
                        .rounded(unit * 2.5)
                        .bg(color)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(tk.background)
                        .font_family(fonts::sans(if long { 5.5 } else { 7.5 } * f32::from(unit)))
                        .text_size(unit * if long { 5.5 } else { 7.5 })
                        .line_height(unit * 12.)
                        .font_weight(FontWeight(800.))
                        .child(label),
                )
                .into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Look, Tone, pick};

    fn glyph(name: &str) -> Option<&'static str> {
        match pick(name).1 {
            Look::Glyph(g) => Some(g),
            Look::Label(_) => None,
        }
    }

    fn label(name: &str) -> Option<&'static str> {
        match pick(name).1 {
            Look::Label(l) => Some(l),
            Look::Glyph(_) => None,
        }
    }

    #[test]
    fn a_file_is_known_by_its_name_then_its_extension() {
        assert_eq!(label("web/cart.ts"), Some("TS"));
        assert_eq!(label("SRC/LIB.RS"), Some("RS"));
        assert_eq!(
            glyph("package-lock.json"),
            Some("lock"),
            "a whole name beats the extension"
        );
        assert_eq!(glyph("Makefile"), Some("shell"));
        assert_eq!(glyph("cart.test.ts"), Some("flask"));
        assert_eq!(glyph("x.spec.mjs"), Some("flask"));
        assert_eq!(glyph(".env.local"), Some("settings"));
        assert_eq!(glyph("notes.unknown"), Some("file"));
        assert_eq!(glyph("README"), Some("file"));
        assert!(matches!(pick("a.json").0, Tone::Amber));
    }
}

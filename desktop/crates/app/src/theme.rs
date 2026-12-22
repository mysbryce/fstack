//! The black-and-white theme: colors, radii and fonts.

use crate::prefs::ThemePref;
use gpui_kit::component::{Theme, ThemeMode, ThemeSet};
use gpui_kit::{App, Global, Hsla, Window, WindowAppearance, px, rgb};
use serde::Deserialize;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::LazyLock;

/// GPUI Component's theme set, plus fstack's radius scale and tokens.
const THEME: &str = include_str!("../theme/fstack.json");

static FILE: LazyLock<File> =
    LazyLock::new(|| serde_json::from_str(THEME).expect("theme/fstack.json has radii and tokens"));

/// The page's `--radius-*` scale in px. GPUI Component keeps only two radii, so the rest are read from here.
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Radii {
    pub sm: f32,
    pub md: f32,
    pub lg: f32,
    pub xl: f32,
    #[serde(rename = "2xl")]
    pub xl2: f32,
    #[serde(rename = "3xl")]
    pub xl3: f32,
    #[serde(rename = "4xl")]
    pub xl4: f32,
}

impl Global for Radii {}

/// The page's color variables for the current mode: what its `bg-muted` or `text-muted-foreground` resolve to.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(Default))]
pub struct Tokens {
    pub dark: bool,
    pub background: Hsla,
    pub foreground: Hsla,
    pub popover: Hsla,
    pub popover_foreground: Hsla,
    pub primary: Hsla,
    pub primary_foreground: Hsla,
    pub secondary: Hsla,
    pub secondary_foreground: Hsla,
    pub muted: Hsla,
    pub muted_foreground: Hsla,
    pub accent: Hsla,
    pub accent_foreground: Hsla,
    pub destructive: Hsla,
    pub border: Hsla,
    pub input: Hsla,
    pub ring: Hsla,
    pub surface: Hsla,
    pub ok: Hsla,
    pub warn: Hsla,
    pub bad: Hsla,
    pub info: Hsla,
    /// `--code-*`: the colors of highlighted code, and of the file icons that borrow them.
    pub code_text: Hsla,
    pub code_keyword: Hsla,
    pub code_title: Hsla,
    pub code_string: Hsla,
    pub code_number: Hsla,
    pub code_type: Hsla,
    pub code_tag: Hsla,
    pub code_comment: Hsla,
}

impl Global for Tokens {}

#[derive(Deserialize)]
struct File {
    radii: Radii,
    tokens: HashMap<String, HashMap<String, String>>,
}

fn color(set: &HashMap<String, String>, name: &str) -> Hsla {
    let hex = set
        .get(name)
        .unwrap_or_else(|| panic!("theme/fstack.json has no token {name}"));
    let value = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or_else(|_| panic!("{name}: {hex}"));
    rgb(value).into()
}

fn tokens_of(set: &HashMap<String, String>, dark: bool) -> Tokens {
    let c = |name| color(set, name);
    Tokens {
        dark,
        background: c("background"),
        foreground: c("foreground"),
        popover: c("popover"),
        popover_foreground: c("popover-foreground"),
        primary: c("primary"),
        primary_foreground: c("primary-foreground"),
        secondary: c("secondary"),
        secondary_foreground: c("secondary-foreground"),
        muted: c("muted"),
        muted_foreground: c("muted-foreground"),
        accent: c("accent"),
        accent_foreground: c("accent-foreground"),
        destructive: c("destructive"),
        border: c("border"),
        input: c("input"),
        ring: c("ring"),
        surface: c("surface"),
        ok: c("ok"),
        warn: c("warn"),
        bad: c("bad"),
        info: c("info"),
        code_text: c("code-text"),
        code_keyword: c("code-keyword"),
        code_title: c("code-title"),
        code_string: c("code-string"),
        code_number: c("code-number"),
        code_type: c("code-type"),
        code_tag: c("code-tag"),
        code_comment: c("code-comment"),
    }
}

/// Installs both modes, the radii and the tokens. Call after `gpui_kit::init`; the mode stays what `init` left it.
pub fn init(cx: &mut App) {
    let set: ThemeSet = serde_json::from_str(THEME).expect("theme/fstack.json is a theme set");
    cx.set_global(FILE.radii);
    let mode = Theme::global(cx).mode;
    Theme::update(cx, |theme| {
        for config in set.themes {
            theme.apply_config(&Rc::new(config));
        }
    });
    set_mode(mode, cx);
}

pub fn set_mode(mode: ThemeMode, cx: &mut App) {
    Theme::change(mode, None, cx);
    settle(cx);
}

/// Makes the mode the preference asks for; `system` is what the window's appearance is now.
pub fn apply(pref: ThemePref, window: &Window, cx: &mut App) {
    let dark = match pref {
        ThemePref::Light => false,
        ThemePref::Dark => true,
        ThemePref::System => matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ),
    };
    if cx.global::<Tokens>().dark != dark {
        set_mode(if dark { ThemeMode::Dark } else { ThemeMode::Light }, cx);
    }
}

/// Light or dark as the system is now.
pub fn follow_system(window: &mut Window, cx: &mut App) {
    Theme::sync_system_appearance(Some(window), cx);
    settle(cx);
}

/// A mode change loads whole-px radii from the theme file, and the tokens belong to the mode.
fn settle(cx: &mut App) {
    let radii = *cx.global::<Radii>();
    Theme::update(cx, |theme| {
        theme.radius = px(radii.lg);
        theme.radius_lg = px(radii.xl);
    });
    let dark = Theme::global(cx).mode.is_dark();
    cx.set_global(tokens_of(&FILE.tokens[if dark { "dark" } else { "light" }], dark));
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::component::try_parse_color;

    #[test]
    fn the_theme_file_holds_both_modes_and_every_color_parses() {
        let set: ThemeSet = serde_json::from_str(THEME).unwrap();
        let modes: Vec<ThemeMode> = set.themes.iter().map(|theme| theme.mode).collect();
        assert_eq!(modes, [ThemeMode::Light, ThemeMode::Dark]);
        for theme in &set.themes {
            let colors = serde_json::to_value(&theme.colors).unwrap();
            for (key, value) in colors.as_object().unwrap() {
                if let Some(color) = value.as_str() {
                    try_parse_color(color).unwrap_or_else(|err| panic!("{} {key}: {err}", theme.name));
                }
            }
        }
    }

    #[test]
    fn radii_are_the_pages() {
        let file: File = serde_json::from_str(THEME).unwrap();
        assert_eq!((file.radii.lg, file.radii.xl), (12., 16.8));
    }

    #[test]
    fn both_modes_have_every_token() {
        let file: File = serde_json::from_str(THEME).unwrap();
        assert!(!tokens_of(&file.tokens["light"], false).dark);
        assert!(tokens_of(&file.tokens["dark"], true).dark);
    }
}

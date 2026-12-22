//! The icons the app draws, lucide's and the agent marks, embedded from the icons folder.

use gpui_kit::{AssetSource, Result, SharedString};
use std::borrow::Cow;

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        /// One for each file of the icons folder (a test checks it).
        const ICONS: &[(&str, &str)] = &[$(
            (concat!("icons/", $name, ".svg"), include_str!(concat!("../icons/", $name, ".svg"))),
        )*];
    };
}

icons!(
    "agent-agy",
    "agent-api",
    "agent-app",
    "agent-claude",
    "agent-codex",
    "agent-user",
    "archive",
    "arrow-down",
    "arrow-left",
    "arrow-up",
    "bell",
    "box",
    "check",
    "chevron-down",
    "chevron-right",
    "circle",
    "circle-arrow-up",
    "circle-check",
    "circle-dashed",
    "circle-dot",
    "circle-exclamation-point",
    "circle-question-mark",
    "circle-x",
    "code",
    "copy",
    "cpu",
    "eye",
    "eye-off",
    "file-text",
    "folder",
    "folder-open",
    "gauge",
    "git-branch",
    "git-branch-plus",
    "git-merge",
    "globe",
    "glyph-archive",
    "glyph-atom",
    "glyph-audio",
    "glyph-braces",
    "glyph-database",
    "glyph-file",
    "glyph-flask",
    "glyph-folder",
    "glyph-folder-open",
    "glyph-font",
    "glyph-git",
    "glyph-hash",
    "glyph-image",
    "glyph-lock",
    "glyph-markdown",
    "glyph-markup",
    "glyph-settings",
    "glyph-shell",
    "glyph-text",
    "glyph-video",
    "hard-drive",
    "monitor",
    "folder-plus",
    "hourglass",
    "house",
    "image",
    "loader-circle",
    "message-square-plus",
    "minus",
    "network",
    "package",
    "palette",
    "paperclip",
    "pencil",
    "plug",
    "plus",
    "refresh-cw",
    "rotate-cw",
    "save",
    "scan",
    "settings",
    "settings-2",
    "shield-check",
    "signal",
    "signal-high",
    "signal-low",
    "signal-medium",
    "square",
    "square-dashed-text",
    "square-function",
    "square-plus",
    "trash",
    "triangle-exclamation-point",
    "undo-2",
    "user-minus",
    "variable",
    "whole-word",
    "wifi-off",
    "wrench",
    "x",
);

/// GPUI Kit's own icons stay available for its components; the app's come first.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match ICONS.iter().find(|(name, _)| *name == path) {
            Some((_, svg)) => Ok(Some(Cow::Borrowed(svg.as_bytes()))),
            None => gpui_kit::assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut found: Vec<SharedString> = ICONS
            .iter()
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| SharedString::from(*name))
            .collect();
        found.extend(gpui_kit::assets::Assets.list(path)?);
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_generated_icon_is_embedded() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("icons");
        let mut on_disk: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".svg"))
            .map(|n| format!("icons/{n}"))
            .collect();
        on_disk.sort();
        let mut embedded: Vec<&str> = ICONS.iter().map(|(name, _)| *name).collect();
        embedded.sort();
        assert_eq!(on_disk, embedded);
    }
}

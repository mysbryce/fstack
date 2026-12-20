//! The icons the app draws: the page's lucide icons and agent marks, written by `tools/icons.ts` and embedded here.

use gpui_kit::{AssetSource, Result, SharedString};
use std::borrow::Cow;

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        /// Keep in step with ICONS in tools/icons.ts (a test checks the folder).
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
    "arrow-left",
    "arrow-up",
    "bell",
    "check",
    "chevron-down",
    "chevron-right",
    "circle-question-mark",
    "copy",
    "cpu",
    "file-text",
    "folder",
    "folder-open",
    "gauge",
    "globe",
    "hourglass",
    "house",
    "image",
    "loader-circle",
    "palette",
    "paperclip",
    "pencil",
    "plug",
    "plus",
    "settings",
    "settings-2",
    "shield-check",
    "square",
    "square-plus",
    "trash",
    "triangle-exclamation-point",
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

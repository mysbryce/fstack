//! The user's preferences: what `client/src/lib/prefs.ts` keeps in localStorage, kept in `prefs.json` in the data folder.

use fstack_core::{AgentConfig, AgentKind, Locale, Permission, WorkspaceDefaults, write_atomic};
use gpui_kit::{App, Global};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemePref {
    Light,
    Dark,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextSize {
    S,
    M,
    L,
    Xl,
}

impl TextSize {
    pub const ALL: [TextSize; 4] = [Self::S, Self::M, Self::L, Self::Xl];

    /// The root font size: sizes in the UI are rem, so everything scales with it.
    pub fn px(self) -> f32 {
        match self {
            Self::S => 14.,
            Self::M => 16.,
            Self::L => 18.,
            Self::Xl => 20.,
        }
    }

    /// The name in `prefs.json` and on the command line.
    pub fn id(self) -> &'static str {
        match self {
            Self::S => "s",
            Self::M => "m",
            Self::L => "l",
            Self::Xl => "xl",
        }
    }

    /// The locale key of the option's label.
    pub fn key(self) -> &'static str {
        match self {
            Self::S => "prefs.size.s",
            Self::M => "prefs.size.m",
            Self::L => "prefs.size.l",
            Self::Xl => "prefs.size.xl",
        }
    }
}

impl ThemePref {
    pub const ALL: [ThemePref; 3] = [Self::Light, Self::Dark, Self::System];

    pub fn key(self) -> &'static str {
        match self {
            Self::Light => "prefs.theme.light",
            Self::Dark => "prefs.theme.dark",
            Self::System => "prefs.theme.system",
        }
    }
}

/// What a new workspace starts with, as far as the user changed it: the rest is `BLANK_WORKSPACE`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DefaultsPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orchestrator: Option<AgentConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agents: Option<Vec<AgentKind>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission: Option<Permission>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_workers: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<bool>,
}

impl DefaultsPatch {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// `BLANK_WORKSPACE` of workspace-form.tsx, as far as the settings page sets defaults.
    pub fn apply(&self) -> WorkspaceDefaults {
        WorkspaceDefaults {
            orchestrator: self.orchestrator.clone().unwrap_or(AgentConfig {
                agent: AgentKind::Claude,
                model: String::new(),
                effort: String::new(),
            }),
            agents: self.agents.clone().unwrap_or_else(|| AgentKind::ALL.to_vec()),
            permission: self.permission.unwrap_or(Permission::Edit),
            budget: self.budget.unwrap_or(0),
            max_workers: self.max_workers.unwrap_or(6),
            review: self.review.unwrap_or(false),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prefs {
    pub locale: Locale,
    pub theme: ThemePref,
    pub text_size: TextSize,
    /// Desktop notifications when the team needs the user.
    pub notify: bool,
    /// Ask GitHub for the newest fstack release: when the app opens, then every 24 hours.
    pub updates: bool,
    /// The release whose notice the user closed; a newer one shows again.
    pub dismissed_update: String,
    pub workspace: DefaultsPatch,
}

/// The file's shape. Every field may be missing or hand-edited: a value that is not one falls back to its default, as
/// `load` of prefs.ts does.
#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Stored {
    locale: Option<serde_json::Value>,
    theme: Option<serde_json::Value>,
    text_size: Option<serde_json::Value>,
    notify: Option<serde_json::Value>,
    updates: Option<serde_json::Value>,
    dismissed_update: Option<serde_json::Value>,
    workspace: Option<serde_json::Value>,
}

fn field<T: serde::de::DeserializeOwned>(v: &Option<serde_json::Value>) -> Option<T> {
    v.clone().and_then(|v| serde_json::from_value(v).ok())
}

impl Default for Prefs {
    fn default() -> Self {
        Self::from_stored(Stored::default())
    }
}

impl Prefs {
    /// The language of the system when it is Thai, else English, as the page does with `navigator.language`.
    fn system_locale() -> Locale {
        match sys_locale::get_locale() {
            Some(tag) if tag.to_lowercase().starts_with("th") => Locale::Th,
            _ => Locale::En,
        }
    }

    fn from_stored(stored: Stored) -> Self {
        Prefs {
            locale: field::<String>(&stored.locale)
                .and_then(|id| Locale::parse(&id))
                .unwrap_or_else(Self::system_locale),
            theme: field(&stored.theme).unwrap_or(ThemePref::Dark),
            text_size: field(&stored.text_size).unwrap_or(TextSize::M),
            notify: field(&stored.notify).unwrap_or(false),
            updates: field(&stored.updates).unwrap_or(true),
            dismissed_update: field(&stored.dismissed_update).unwrap_or_default(),
            workspace: field(&stored.workspace).unwrap_or_default(),
        }
    }

    /// `prefs.json` in `data`; a missing or unreadable file is the defaults.
    pub fn load(data: &Path) -> Self {
        let stored = std::fs::read(file(data))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok());
        Self::from_stored(stored.unwrap_or_default())
    }

    fn save(&self, data: &Path) {
        let out = serde_json::json!({
            "locale": self.locale.id(),
            "theme": self.theme,
            "textSize": self.text_size,
            "notify": self.notify,
            "updates": self.updates,
            "dismissedUpdate": self.dismissed_update,
            "workspace": self.workspace,
        });
        if let Err(err) = write_atomic(&file(data), out.to_string().as_bytes()) {
            eprintln!("could not save the preferences: {err}");
        }
    }
}

fn file(data: &Path) -> PathBuf {
    data.join("prefs.json")
}

/// The preferences in force, and where they are saved. A global, so every view reads the same ones.
pub struct Store {
    prefs: Prefs,
    data: Option<PathBuf>,
}

impl Global for Store {}

/// Installs the preferences read from `data`. `data: None` keeps them in memory, as the snapshot tool wants.
pub fn init(prefs: Prefs, data: Option<PathBuf>, cx: &mut App) {
    cx.set_global(Store { prefs, data });
}

pub fn get(cx: &App) -> &Prefs {
    &cx.global::<Store>().prefs
}

/// The data folder the preferences are kept in, for what else the app keeps there; none in a snapshot.
pub fn data(cx: &App) -> Option<PathBuf> {
    cx.global::<Store>().data.clone()
}

/// Changes the preferences, saves them and redraws every window, so a new language shows at once.
pub fn update(cx: &mut App, change: impl FnOnce(&mut Prefs)) {
    let store = cx.global_mut::<Store>();
    change(&mut store.prefs);
    if let Some(data) = &store.data {
        store.prefs.save(data);
    }
    cx.refresh_windows();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_is_the_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let prefs = Prefs::load(dir.path());
        assert_eq!(
            (prefs.theme, prefs.text_size, prefs.updates, prefs.notify),
            (ThemePref::Dark, TextSize::M, true, false)
        );
        assert!(prefs.workspace.is_empty());
    }

    #[test]
    fn a_bad_value_falls_back_and_the_rest_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            file(dir.path()),
            r#"{"locale":"th","theme":"purple","textSize":"xl","notify":"yes","updates":false,"workspace":{"budget":5}}"#,
        )
        .unwrap();
        let prefs = Prefs::load(dir.path());
        assert_eq!(prefs.locale, Locale::Th);
        assert_eq!(
            (prefs.theme, prefs.text_size, prefs.notify, prefs.updates),
            (ThemePref::Dark, TextSize::Xl, false, false)
        );
        assert_eq!(prefs.workspace.budget, Some(5));
    }

    #[test]
    fn saving_and_loading_agree() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(dir.path());
        prefs.locale = Locale::En;
        prefs.theme = ThemePref::System;
        prefs.workspace.review = Some(true);
        prefs.save(dir.path());
        assert_eq!(Prefs::load(dir.path()), prefs);
    }

    #[test]
    fn defaults_fill_what_the_patch_leaves() {
        let defaults = DefaultsPatch {
            budget: Some(10),
            ..Default::default()
        }
        .apply();
        assert_eq!(
            (defaults.budget, defaults.max_workers, defaults.permission),
            (10, 6, Permission::Edit)
        );
        assert_eq!(defaults.agents.len(), 4);
    }
}

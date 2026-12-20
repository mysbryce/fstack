//! The desktop app: its windows and views. `main.rs` runs it, and `tools/snapshot` renders its views without showing one.

pub mod assets;
pub mod backend;
mod fields;
mod folder_picker;
pub mod fonts;
pub mod prefs;
mod providers;
mod settings;
mod shell;
pub mod thai;
pub mod theme;
mod ui;
mod workspace_form;

use backend::Env;
use fstack_core::data_dir;
use gpui_kit::*;
use settings::Tab;
use shell::{Route, Shell};

const TITLE: &str = "fstack";

/// Everything a window needs: the component kit, the embedded fonts and the page's theme.
pub fn init(cx: &mut App) {
    gpui_kit::init(cx);
    fonts::register(cx);
    theme::init(cx);
}

/// Names of the screens `screen` can build, for the snapshot tool: each is a place in the app, or a dialog over one.
pub const SCREENS: [&str; 14] = [
    "home",
    "workspace",
    "form-new",
    "form-new-error",
    "form-edit",
    "form-edit-team",
    "form-delete",
    "settings-general",
    "settings-appearance",
    "settings-workspace",
    "settings-providers",
    "provider-form",
    "provider-form-edit",
    "provider-delete",
];

/// Starts the scroll area `id` (a dialog is `<name>-scroll`, the settings page `settings-main`) `px` down, for a snapshot
/// of a screen that is scrolled.
pub fn scroll_to(id: &str, px: f32, cx: &mut App) {
    if cx.try_global::<ui::ScrollPresets>().is_none() {
        cx.set_global(ui::ScrollPresets::default());
    }
    cx.global_mut::<ui::ScrollPresets>().0.insert(id.to_owned(), px);
}

/// A screen by name, in the state a person would see it: with `env` for what it reads.
pub fn screen(name: &str, env: Env, window: &mut Window, cx: &mut App) -> Option<AnyView> {
    let route = match name {
        "home" => Route::Home,
        "workspace" | "form-edit" | "form-delete" => {
            let first = backend::workspaces(&env.data).into_iter().next()?;
            Route::Workspace(first.id)
        }
        // The fixtures' second workspace has fallbacks, a team and an allow list.
        "form-edit-team" => Route::Workspace(backend::workspaces(&env.data).into_iter().nth(1)?.id),
        "form-new" | "form-new-error" => Route::Home,
        "settings-general" => Route::Settings(Tab::General),
        "settings-appearance" => Route::Settings(Tab::Appearance),
        "settings-workspace" => Route::Settings(Tab::Workspace),
        _ if name.starts_with("settings-") || name.starts_with("provider-") => Route::Settings(Tab::Providers),
        _ => return None,
    };
    let shell = cx.new(|cx| Shell::new(env.clone(), route, window, cx));
    shell.update(cx, |shell, cx| match name {
        "form-new" => shell.open_workspace_form(None, window, cx),
        "form-new-error" => {
            shell.open_workspace_form(None, window, cx);
            shell.fill_form("Demo workspace", "Z:\\no\\such\\folder", window, cx);
        }
        "form-edit" | "form-edit-team" | "form-delete" => {
            let open = backend::workspaces(&env.data)
                .into_iter()
                .nth(usize::from(name == "form-edit-team"));
            shell.open_workspace_form(open, window, cx);
            if name == "form-delete" {
                shell.ask_delete(cx);
            }
        }
        "provider-form" => shell.settings().update(cx, |s, cx| s.edit_provider(None, window, cx)),
        "provider-form-edit" => {
            let first = backend::providers(&env.data).ok().and_then(|p| p.into_iter().next());
            shell.settings().update(cx, |s, cx| s.edit_provider(first, window, cx));
        }
        "provider-delete" => {
            let first = backend::providers(&env.data).ok().and_then(|p| p.into_iter().next());
            shell.settings().update(cx, |s, cx| {
                s.confirm = first;
                cx.notify();
            });
        }
        _ => {}
    });
    Some(shell.into())
}

pub fn run() {
    let data = data_dir();
    gpui_kit::application().with_assets(assets::Assets).run(move |cx| {
        init(cx);
        prefs::init(prefs::Prefs::load(&data), Some(data.clone()), cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let options = WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some(TITLE.into()),
                ..Default::default()
            }),
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1280.), px(800.)),
                cx,
            ))),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, move |window, cx| {
            // The system's light or dark follows the window as it changes, for the `system` theme.
            window.observe_window_appearance(|_, cx| cx.refresh_windows()).detach();
            let env = Env::new(data);
            cx.new(|cx| Shell::new(env, Route::Home, window, cx))
        })
        .detach_and_log_err(cx);
    });
}

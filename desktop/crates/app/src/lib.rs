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
pub mod tabs;
mod taskbar;
#[cfg(test)]
mod testing;
pub mod thai;
pub mod theme;
mod ui;
mod update;
pub mod workspace;
mod workspace_form;

use backend::Env;
use fstack_core::{data_dir, translate};
use gpui_kit::*;
use settings::Tab;
use shell::{Route, Shell};
use std::fs::{File, TryLockError};
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

const TITLE: &str = "fstack";

/// Everything a window needs: the component kit, the embedded fonts and the page's theme.
pub fn init(cx: &mut App) {
    gpui_kit::init(cx);
    fonts::register(cx);
    theme::init(cx);
    tabs::init(cx);
    workspace::init(cx);
    // A notification needs the app's name to show under, and clicking one brings the window forward.
    cx.set_app_identity("fstack", TITLE);
    cx.on_system_notification_response(|_, cx| {
        for window in cx.windows() {
            window.update(cx, |_, window, _| window.activate_window()).ok();
        }
    });
}

/// Names of the screens `screen` can build, for the snapshot tool: each is a place in the app, or a dialog over one.
pub const SCREENS: [&str; 64] = [
    "home",
    "workspace",
    "ws-review",
    "ws-feed",
    "ws-usage",
    "ws-shared",
    "ws-full",
    "ws-slash",
    "ws-dollar",
    "ws-text",
    "ws-files",
    "ws-error",
    "ws-live",
    "ws-rail-team",
    "ws-rail-focus",
    "ws-rail-tasks",
    "ws-rail-tasks-edit",
    "ws-rail-tasks-status",
    "ws-rail-files",
    "ws-rail-git",
    "ws-rail-git-diff",
    "ws-rail-git-end",
    "ws-rail-branches",
    "ws-rail-show",
    "ws-rail-menu",
    "ws-rail-menu-git",
    "ws-rail-remove",
    "ws-rail-prompt",
    "form-new",
    "form-new-ai",
    "form-new-folder",
    "form-new-naming",
    "form-new-chosen",
    "form-new-all",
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
    // The tabs, over the code workspace of the parity data.
    "home-tabs",
    "tabs-file-ts",
    "tabs-file-rs-edited",
    "tabs-completion",
    "tabs-conflict",
    "tabs-line-menu",
    "tabs-graph",
    "tabs-graph-node",
    "tabs-graph-stale",
    "tabs-graph-many",
    "tabs-graph-search",
    "tabs-graph-symbol",
    "tabs-graph-long",
    "update-bar",
    "update-busy",
    "update-notes",
    "update-run",
    "update-failed",
    // The bar over a workspace page that has its tabs open.
    "update-tabs",
];

/// Starts the scroll area `id` (a dialog is `<name>-scroll`, the settings page `settings-main`) `px` down, for a snapshot
/// of a screen that is scrolled.
pub fn scroll_to(id: &str, px: f32, cx: &mut App) {
    if cx.try_global::<ui::ScrollPresets>().is_none() {
        cx.set_global(ui::ScrollPresets::default());
    }
    cx.global_mut::<ui::ScrollPresets>().0.insert(id.to_owned(), px);
}

/// Starts the select `id` open, for a snapshot of a list that is down.
pub fn open_select(id: &str, cx: &mut App) {
    if cx.try_global::<ui::OpenSelects>().is_none() {
        cx.set_global(ui::OpenSelects::default());
    }
    cx.global_mut::<ui::OpenSelects>().0.insert(id.to_owned());
}

/// Sets the model lists before a screen is built, so a snapshot never draws without them.
pub fn set_catalog(catalog: fstack_core::Catalog, cx: &mut App) {
    cx.set_global(fields::Models(catalog));
}

/// The fixture workspace a `ws-*` screen opens, and the state it puts the page in: what the page's side does by hand.
fn workspace_screen(name: &str) -> Option<(&'static str, &'static str)> {
    // One workspace waits on a review; the other has one of every kind of entry in its feed.
    const HELD: &str = "55555555-0000-4000-8000-000000000005";
    const FEED: &str = "44444444-0000-4000-8000-000000000004";
    // The one whose folder is a git repository, and whose team is in every state a card has.
    const RAIL: &str = "66666666-0000-4000-8000-000000000006";
    Some(match name {
        "ws-review" => (HELD, ""),
        "ws-feed" => (FEED, ""),
        "ws-usage" => (FEED, "usage"),
        "ws-shared" => (FEED, "shared"),
        "ws-full" => (FEED, "full"),
        "ws-slash" => (FEED, "slash"),
        "ws-dollar" => (FEED, "dollar"),
        "ws-text" => (FEED, "text"),
        "ws-files" => (FEED, "files"),
        "ws-error" => (FEED, "error"),
        "ws-live" => (FEED, "live"),
        "ws-rail-team" => (RAIL, ""),
        "ws-rail-focus" => (RAIL, "focus:tester"),
        "ws-rail-tasks" => (RAIL, "rail:tasks"),
        "ws-rail-tasks-edit" => (RAIL, "rail:tasks;edit"),
        "ws-rail-tasks-status" => (RAIL, "rail:tasks;status:1"),
        "ws-rail-files" => (RAIL, "rail:files;open:src"),
        "ws-rail-git" => (RAIL, "rail:git"),
        "ws-rail-git-diff" => (RAIL, "rail:git;diff:src/ProductCard.tsx"),
        "ws-rail-git-end" => (RAIL, "rail:git;stashes"),
        "ws-rail-branches" => (RAIL, "rail:git;branches"),
        "ws-rail-show" => (
            RAIL,
            "rail:git;show:19117254fa93a1071d8cb2fd20314a4d93f3a6c0|Round the total to cents",
        ),
        "ws-rail-menu" => (RAIL, "rail:files;open:src;menu:src/cart.ts"),
        "ws-rail-menu-git" => (RAIL, "rail:git;menu:src/heart.ts"),
        "ws-rail-remove" => (RAIL, "rail:remove:tester"),
        "ws-rail-prompt" => (RAIL, "rail:git;prompt"),
        _ => return None,
    })
}

/// A screen by name, in the state a person would see it: with `env` for what it reads.
pub fn screen(name: &str, env: Env, window: &mut Window, cx: &mut App) -> Option<AnyView> {
    if name == "update-tabs" {
        let shell = tabs::screen("tabs-file-ts", env, window, cx)?
            .downcast::<Shell>()
            .ok()?;
        shell.update(cx, |shell, cx| {
            shell
                .update_notice()
                .update(cx, |notice, cx| notice.script("update-bar", window, cx));
        });
        return Some(shell.into());
    }
    if name.starts_with("tabs-") || name == "home-tabs" {
        return tabs::screen(name, env, window, cx);
    }
    let route = match name {
        "home" => Route::Home,
        "workspace" | "form-edit" | "form-delete" => {
            let first = backend::workspaces(&env).into_iter().next()?;
            Route::Workspace(first.id)
        }
        // The fixtures' second workspace has fallbacks, a team and an allow list.
        "form-edit-team" => Route::Workspace(backend::workspaces(&env).into_iter().nth(1)?.id),
        _ if name.starts_with("form-new") => Route::Home,
        _ if name.starts_with("update-") => Route::Home,
        _ if workspace_screen(name).is_some() => Route::Workspace(workspace_screen(name)?.0.to_owned()),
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
            shell.form_step("all", window, cx);
            shell.fill_form("Demo workspace", "Z:\\no\\such\\folder", window, cx);
        }
        _ if name.starts_with("form-new-") => {
            shell.open_workspace_form(None, window, cx);
            shell.form_step(&name["form-new-".len()..], window, cx);
        }
        "form-edit" | "form-edit-team" | "form-delete" => {
            let open = backend::workspaces(&env)
                .into_iter()
                .nth(usize::from(name == "form-edit-team"));
            shell.open_workspace_form(open, window, cx);
            if name == "form-delete" {
                shell.ask_delete(cx);
            }
        }
        _ if workspace_screen(name).is_some_and(|(_, step)| !step.is_empty()) => {
            shell.script(workspace_screen(name).map_or("", |(_, step)| step), window, cx);
        }
        _ if name.starts_with("update-") => {
            shell
                .update_notice()
                .update(cx, |notice, cx| notice.script(name, window, cx));
        }
        "provider-form" => shell.settings().update(cx, |s, cx| s.edit_provider(None, window, cx)),
        "provider-form-edit" => {
            let first = backend::providers(&env).ok().and_then(|p| p.into_iter().next());
            shell.settings().update(cx, |s, cx| s.edit_provider(first, window, cx));
        }
        "provider-delete" => {
            let first = backend::providers(&env).ok().and_then(|p| p.into_iter().next());
            shell.settings().update(cx, |s, cx| {
                s.confirm = first;
                cx.notify();
            });
        }
        _ => {}
    });
    Some(shell.into())
}

/// What follows the last window: the runtime saves and stops, and an update that waited starts the new program. One that
/// cannot start gets a window of its own to say so, and the program ends with that; otherwise it ends now.
fn windows_gone(runtime: Option<std::sync::Arc<fstack_runtime::Runtime>>, cx: &mut App) {
    if let Some(runtime) = runtime {
        backend::shutdown(runtime);
    }
    match update::restart(cx) {
        Some(err) => {
            let message = err.message(prefs::get(cx).locale);
            update::report("update.failed", message, cx).detach_and_log_err(cx);
        }
        None => cx.quit(),
    }
}

/// The lock on the data folder, held until the program ends.
struct Locked(#[allow(dead_code)] File);

impl Global for Locked {}

/// Locks the data folder for this copy of the app: two at once would each save over the other's work. A copy that is just
/// closing, or that started this one after an update, is waited for as long as `wait`; then the error is `WouldBlock`.
fn lock_data(data: &Path, wait: Duration) -> io::Result<Locked> {
    std::fs::create_dir_all(data)?;
    let file = File::create(data.join("fstack.lock"))?;
    let start = Instant::now();
    while let Err(TryLockError::WouldBlock) = file.try_lock() {
        if start.elapsed() >= wait {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    // A disk that has no locks, such as some network folders, is used without one.
    Ok(Locked(file))
}

fn start(data: &Path) -> io::Result<(Locked, Env)> {
    let locked = lock_data(data, Duration::from_secs(5))?;
    // What the last update left beside the program; it may wait for the old program to exit, so not on the UI thread. Only
    // once no other copy runs: it may be in the middle of an update.
    std::thread::spawn(fstack_updater::cleanup);
    Ok((locked, Env::start(data.to_owned())?))
}

/// Says in a window why the app could not start: a release build has no console to say it in.
fn not_started(err: &io::Error, data: &Path, cx: &mut App) {
    let locale = prefs::get(cx).locale;
    let message = match err.kind() {
        io::ErrorKind::WouldBlock => translate(locale, "err.running", None),
        _ => {
            let message = format!("{}: {err}", data.display());
            let params = [("message".to_owned(), message.into())].into_iter().collect();
            translate(locale, "err.app", Some(&params))
        }
    };
    cx.on_window_closed(|cx, _| cx.quit()).detach();
    update::report("err.start", message, cx).detach_and_log_err(cx);
}

pub fn run() {
    let data = data_dir();
    let started = start(&data);
    gpui_kit::application().with_assets(assets::Assets).run(move |cx| {
        init(cx);
        prefs::init(prefs::Prefs::load(&data), Some(data.clone()), cx);
        let env = match started {
            Ok((locked, env)) => {
                cx.set_global(locked);
                env
            }
            Err(err) => return not_started(&err, &data, cx),
        };
        let mut runtime = Some(env.runtime.clone());
        cx.on_window_closed(move |cx, _| {
            if cx.windows().is_empty() {
                // After the window's views are dropped.
                let runtime = runtime.take();
                cx.defer(move |cx| windows_gone(runtime, cx));
            }
        })
        .detach();
        let options = WindowOptions {
            titlebar: Some(ui::titlebar_options(TITLE)),
            // The sidebar, the message box and a dialog fit at every text size.
            window_min_size: Some(size(px(800.), px(560.))),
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
            let shell = cx.new(|cx| Shell::new(env, Route::Home, window, cx));
            shell.update(cx, |shell, cx| shell.watch_updates(window, cx));
            Shell::ask_before_closing(&shell, window, cx);
            shell
        })
        .detach_and_log_err(cx);
    });
}

#[cfg(test)]
mod tests {
    use fstack_core::{Locale, translate};
    use gpui_kit::{AppContext as _, TestAppContext};
    use std::io;
    use std::time::Duration;

    #[test]
    fn a_second_copy_does_not_get_the_data_folder_until_the_first_has_ended() {
        let data = tempfile::tempdir().unwrap();
        let first = super::lock_data(data.path(), Duration::ZERO).unwrap();
        let second = super::lock_data(data.path(), Duration::ZERO).err().unwrap();
        assert_eq!(second.kind(), io::ErrorKind::WouldBlock);
        // The new program of an update starts while the old one is ending.
        let ending = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            drop(first);
        });
        super::lock_data(data.path(), Duration::from_secs(5)).unwrap();
        ending.join().unwrap();
    }

    #[gpui_kit::test]
    fn an_app_that_cannot_start_says_so_in_a_window(cx: &mut TestAppContext) {
        crate::testing::init(cx);
        let data = tempfile::tempdir().unwrap();
        let file = data.path().join("not a folder");
        std::fs::write(&file, "").unwrap();
        let err = super::start(&file).err().unwrap();
        cx.update(|cx| super::not_started(&err, &file, cx));
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 1);
        cx.update_window(cx.windows()[0], |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
    }

    /// Every UI string is a locale key: one a view names but the locale files lack would show as the bare key.
    #[test]
    fn every_key_a_view_names_is_in_both_languages() {
        let sources = [
            include_str!("shell.rs"),
            include_str!("settings.rs"),
            include_str!("workspace_form.rs"),
            include_str!("providers.rs"),
            include_str!("folder_picker.rs"),
            include_str!("fields.rs"),
            include_str!("ui/dialog.rs"),
            include_str!("ui/form.rs"),
            include_str!("ui/select.rs"),
            include_str!("ui/title_bar.rs"),
            include_str!("update.rs"),
            include_str!("workspace/composer.rs"),
            include_str!("workspace/feed.rs"),
            include_str!("workspace/live.rs"),
            include_str!("workspace/menu.rs"),
            include_str!("workspace/markdown/code.rs"),
            include_str!("workspace/mod.rs"),
            include_str!("workspace/rail/board.rs"),
            include_str!("workspace/rail/changes.rs"),
            include_str!("workspace/rail/dialogs.rs"),
            include_str!("workspace/rail/files.rs"),
            include_str!("workspace/rail/git.rs"),
            include_str!("workspace/rail/mod.rs"),
            include_str!("workspace/rail/team.rs"),
            include_str!("workspace/review.rs"),
            include_str!("workspace/shared.rs"),
            include_str!("workspace/usage.rs"),
            include_str!("tabs/strip.rs"),
            include_str!("tabs/file_view.rs"),
            include_str!("tabs/graph_view.rs"),
            include_str!("tabs/path_menu.rs"),
        ];
        let mut checked = 0;
        for source in sources {
            for call in ["ui.t(\"", "ui.tp(\""] {
                for part in source.split(call).skip(1) {
                    let key = part.split('"').next().unwrap();
                    for locale in Locale::ALL {
                        assert_ne!(
                            translate(locale, key, None),
                            key,
                            "{key} has no text in {}",
                            locale.name()
                        );
                    }
                    checked += 1;
                }
            }
        }
        assert!(checked > 50, "the scan found only {checked} keys");
    }
}

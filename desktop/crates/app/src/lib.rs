//! The desktop app: its windows and views. `main.rs` runs it, and `tools/snapshot` renders its views without showing one.

pub mod fonts;
pub mod thai;
pub mod theme;
pub mod workspaces;

use fstack_core::{data_dir, list_workspaces};
use gpui_kit::*;
use std::path::Path;
use workspaces::Workspaces;

const TITLE: &str = "fstack";

/// Everything a window needs: the component kit, the embedded fonts and the page's theme.
pub fn init(cx: &mut App) {
    gpui_kit::init(cx);
    fonts::register(cx);
    theme::init(cx);
}

/// Names of the views `view` can build, for the snapshot tool.
pub const VIEWS: [&str; 1] = ["workspaces"];

/// A view by name, reading what it shows from the data folder `data`.
pub fn view(name: &str, data: &Path, cx: &mut App) -> Option<AnyView> {
    match name {
        "workspaces" => Some(cx.new(|_| Workspaces(list_workspaces(data))).into()),
        _ => None,
    }
}

pub fn run() {
    let data = data_dir();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            init(cx);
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
                    size(px(960.), px(640.)),
                    cx,
                ))),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                theme::follow_system(window, cx);
                window.observe_window_appearance(theme::follow_system).detach();
                cx.new(|_| Workspaces(list_workspaces(&data)))
            })
            .detach_and_log_err(cx);
        });
}

//! `client/src/components/tabs`: the tab strip over the middle of the page, and what a file or the code graph tab shows.

mod body;
mod edit;
mod editor;
pub mod file_icon;
mod file_view;
mod graph_layout;
mod graph_view;
mod highlight;
mod model;
mod mount;
pub mod path_menu;
mod screen;
mod strip;

pub use body::{BodyEvent, TabBody};
pub use file_view::{FileEvent, FileView};
pub use graph_view::GraphView;
pub use model::{Draft, Tab, Tabs, TabsEvent};
pub use mount::Mount;
pub use screen::screen;
pub use strip::TabStrip;

/// Binds the keys of the code editor.
pub fn init(cx: &mut gpui_kit::App) {
    editor::init(cx);
}

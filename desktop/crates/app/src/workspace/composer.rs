//! `components/feed/composer.tsx`: the message box under the feed.

use gpui_kit::*;

/// What the composer tells the page.
pub enum ComposerEvent {
    /// A session's pill was pressed: write to it.
    To(String),
}

pub struct Composer;

impl EventEmitter<ComposerEvent> for Composer {}

impl Render for Composer {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

//! The workspace list: the names found in the data folder.

use crate::fonts;
use crate::thai::breakable;
use fstack_core::WorkspaceSummary;
use gpui_kit::component::{ActiveTheme, StyledExt, label::Label, v_flex};
use gpui_kit::*;

// shortcut: English only until the locale system lands (Phase 1 locales), then these become keys.
const HEADING: &str = "Workspaces";
const NO_WORKSPACES: &str = "No workspaces found in the data folder.";

pub struct Workspaces(pub Vec<WorkspaceSummary>);

impl Render for Workspaces {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let body = if self.0.is_empty() {
            v_flex().child(Label::new(NO_WORKSPACES).id("empty").text_color(theme.muted_foreground))
        } else {
            v_flex().gap_1().children(
                self.0
                    .iter()
                    .map(|ws| Label::new(breakable(&ws.name).into_owned()).id(ws.id.clone())),
            )
        };
        v_flex()
            .size_full()
            .gap_4()
            .p_6()
            .bg(theme.background)
            .text_color(theme.foreground)
            // The page's body: font-sans at 16px, line-height 1.6.
            .font_family(theme.font_family.clone())
            .text_size(theme.font_size)
            .line_height(relative(1.6))
            .child(
                Label::new(HEADING)
                    .id("heading")
                    .font_family(fonts::sans(20.))
                    .text_xl()
                    .font_semibold(),
            )
            .child(body)
    }
}

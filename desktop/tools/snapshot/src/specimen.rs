//! A page of text in every family, size and weight the page uses, to check the embedded fonts against the browser.

use fstack_app::fonts;
use fstack_app::thai::breakable;
use gpui_kit::component::{ActiveTheme, v_flex};
use gpui_kit::*;

const LATIN: &str = "The quick brown fox jumps over the lazy dog 0123456789";
const THAI: &str = "ภาษาไทย ทดสอบ น้ำใจ ที่นี่ ก็ได้ เสร็จแล้ว";
const MIXED: &str = "Sample docs site (ภาษาไทย)";
/// Thai has no spaces between words: a browser breaks lines with a dictionary, so this row shows whether GPUI does.
const THAI_LONG: &str = "ฟีเจอร์นี้ทำงานบนเครื่องของผู้ใช้เท่านั้น ไม่มีการส่งข้อมูลออกไปข้างนอก และทุกอย่างถูกบันทึกไว้ในโฟลเดอร์ข้อมูลของแอป";
const CODE: &str = "const total = items.length; // ภาษาไทย";

/// (text, size in px, weight, mono): the same rows as `tools/snapshot/specimen.html`.
const ROWS: [(&str, f32, f32, bool); 21] = [
    ("Workspaces", 20., 600., false),
    (LATIN, 12., 400., false),
    (LATIN, 12., 500., false),
    (LATIN, 12., 600., false),
    (LATIN, 14., 400., false),
    (LATIN, 14., 500., false),
    (LATIN, 14., 600., false),
    (LATIN, 16., 400., false),
    (LATIN, 16., 500., false),
    (LATIN, 16., 600., false),
    (THAI, 14., 400., false),
    (THAI, 14., 500., false),
    (THAI, 14., 600., false),
    (THAI, 16., 400., false),
    (MIXED, 16., 400., false),
    (MIXED, 16., 600., false),
    (CODE, 13., 400., true),
    (CODE, 13., 500., true),
    (CODE, 13., 600., true),
    (CODE, 12., 400., true),
    (THAI, 12., 400., true),
];

pub struct Specimen;

impl Render for Specimen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let wrapped = div()
            .w(px(320.))
            .font_family(fonts::sans(14.))
            .text_size(px(14.))
            .line_height(relative(1.6))
            .child(breakable(THAI_LONG).into_owned());
        v_flex()
            .size_full()
            .p(px(24.))
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(wrapped)
            .children(ROWS.map(|(text, size, weight, mono)| {
                let family = if mono {
                    theme.mono_font_family.clone()
                } else {
                    fonts::sans(size)
                };
                div()
                    .font_family(family)
                    .font_weight(FontWeight(weight))
                    .text_size(px(size))
                    .line_height(relative(1.6))
                    .child(text)
            }))
    }
}

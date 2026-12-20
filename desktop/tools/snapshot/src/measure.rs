//! `snapshot measure`: how wide GPUI sets a text, to compare with what the browser measures (`desktop/tools/parity/measure.ts`).

use fstack_app::fonts;
use gpui_kit::*;
use std::process::ExitCode;

/// `snapshot measure <sans|mono> <weight> <text> <size px>...`: one `size width` line per size, in px.
pub fn run(args: &[String]) -> ExitCode {
    let [family, weight, text, sizes @ ..] = args else {
        eprintln!("usage: snapshot measure <sans|mono> <weight> <text> <size>...");
        return ExitCode::from(2);
    };
    let (family, weight, text) = (family.clone(), weight.parse::<f32>().unwrap_or(400.), text.clone());
    let sizes: Vec<f32> = sizes.iter().filter_map(|s| s.parse().ok()).collect();
    gpui_kit::application()
        .with_assets(fstack_app::assets::Assets)
        .run(move |cx| {
            fstack_app::init(cx);
            let options = WindowOptions {
                show: false,
                focus: false,
                ..Default::default()
            };
            let opened = gpui_kit::open_window(options, cx, move |window, cx| {
                for size in &sizes {
                    let name = if family == "mono" {
                        fonts::MONO.into()
                    } else {
                        fonts::sans(*size)
                    };
                    let mut face = font(name);
                    face.weight = FontWeight(weight);
                    face.features = fonts::features();
                    let run = TextRun {
                        len: text.len(),
                        font: face,
                        color: black(),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let line = window
                        .text_system()
                        .shape_line(text.clone().into(), px(*size), &[run], None);
                    println!(
                        "{size} {} ascent {} descent {}",
                        f32::from(line.width),
                        f32::from(line.ascent),
                        f32::from(line.descent)
                    );
                }
                cx.new(|_| Nothing)
            });
            cx.spawn(async move |cx| {
                opened.await.ok();
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    ExitCode::SUCCESS
}

struct Nothing;

impl Render for Nothing {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

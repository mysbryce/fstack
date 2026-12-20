//! Renders one of the app's views to a PNG without showing a window, for looking at UI work and comparing it with the page.
//!
//! The window is created hidden and never shown, so nothing appears on the desktop or takes focus. GPUI's D3D11 renderer
//! draws the frame to a texture, which is read back (`Window::render_to_image`, behind GPUI's `test-support` feature).
//!
//!     cargo run -p fstack-snapshot -- workspaces out.png --theme dark --size 960x640 --data desktop/fixtures/data
//!
//! The PNG is the window's client area at the display's scale, so it has no title bar.

mod specimen;

use gpui_kit::component::ThemeMode;
use gpui_kit::*;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

struct Args {
    view: String,
    out: PathBuf,
    mode: ThemeMode,
    size: Size<Pixels>,
    data: PathBuf,
}

/// The tool's own view: text in every font, for checking them against the browser (see specimen.html).
const SPECIMEN: &str = "specimen";

const USAGE: &str = "usage: snapshot <view> <out.png> [--theme light|dark] [--size WIDTHxHEIGHT] [--data folder]";

fn parse_size(text: &str) -> Option<Size<Pixels>> {
    let (width, height) = text.split_once('x')?;
    Some(size(px(width.parse().ok()?), px(height.parse().ok()?)))
}

fn parse() -> Result<Args, String> {
    let mut positional = Vec::new();
    let mut mode = ThemeMode::Light;
    let mut window_size = size(px(960.), px(640.));
    let mut data = fstack_core::data_dir();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--theme" => match value()?.as_str() {
                "light" => mode = ThemeMode::Light,
                "dark" => mode = ThemeMode::Dark,
                other => return Err(format!("--theme is light or dark, not {other}")),
            },
            "--size" => window_size = parse_size(&value()?).ok_or("--size is WIDTHxHEIGHT, in px")?,
            "--data" => data = PathBuf::from(value()?),
            flag if flag.starts_with("--") => return Err(format!("unknown option {flag}\n{USAGE}")),
            _ => positional.push(arg),
        }
    }
    let [view, out] = <[String; 2]>::try_from(positional).map_err(|_| USAGE.to_string())?;
    if view != SPECIMEN && !fstack_app::VIEWS.contains(&view.as_str()) {
        return Err(format!(
            "no view {view}; the views are {SPECIMEN}, {}",
            fstack_app::VIEWS.join(", ")
        ));
    }
    Ok(Args {
        view,
        out: PathBuf::from(out),
        mode,
        size: window_size,
        data,
    })
}

/// Shows a view that was built by name, so one window type serves every view.
struct Holder(AnyView);

impl Render for Holder {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.0.clone()
    }
}

fn main() -> ExitCode {
    let args = match parse() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    let failure = std::rc::Rc::new(std::cell::RefCell::new(None::<String>));
    let report = failure.clone();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            fstack_app::init(cx);
            fstack_app::theme::set_mode(args.mode, cx);
            let options = WindowOptions {
                show: false,
                focus: false,
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), args.size))),
                ..Default::default()
            };
            let args_size = args.size;
            let Args { view, out, data, .. } = args;
            let opened = gpui_kit::open_window(options, cx, move |_, cx| {
                cx.new(|cx| {
                    Holder(if view == SPECIMEN {
                        cx.new(|_| specimen::Specimen).into()
                    } else {
                        fstack_app::view(&view, &data, cx).expect("the view name was checked")
                    })
                })
            });
            let want = args_size;
            cx.spawn(async move |cx| {
                let result = async {
                    let (window, _) = opened.await.map_err(|err| err.to_string())?;
                    // A window that was never shown keeps the default size it was created with: resize it, and wait for it.
                    window
                        .update(cx, |_, window, _| window.resize(want))
                        .map_err(|err| err.to_string())?;
                    for _ in 0..100 {
                        let now = window
                            .update(cx, |_, window, _| window.viewport_size())
                            .map_err(|err| err.to_string())?;
                        if (now.width - want.width).abs() < px(1.) && (now.height - want.height).abs() < px(1.) {
                            break;
                        }
                        cx.background_executor().timer(Duration::from_millis(20)).await;
                    }
                    window
                        .update(cx, |_, window, cx| {
                            // A frame has to be drawn before there is a scene to render.
                            window.refresh();
                            window.draw(cx).clear(cx);
                            let image = window.render_to_image().map_err(|err| err.to_string())?;
                            image.save(&out).map_err(|err| format!("{}: {err}", out.display()))
                        })
                        .map_err(|err| err.to_string())?
                }
                .await;
                if let Err(message) = result {
                    *report.borrow_mut() = Some(message);
                }
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    match failure.take() {
        Some(message) => {
            eprintln!("snapshot failed: {message}");
            ExitCode::FAILURE
        }
        None => ExitCode::SUCCESS,
    }
}

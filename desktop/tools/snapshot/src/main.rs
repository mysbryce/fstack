//! Renders one of the app's screens to a PNG without showing a window, for looking at UI work and comparing it with the
//! page.
//!
//! The window is created hidden and never shown, so nothing appears on the desktop or takes focus. GPUI's D3D11 renderer
//! draws the frame to a texture, which is read back (`Window::render_to_image`, behind GPUI's `test-support` feature).
//!
//!     snapshot <screen> <out.png> [--theme light|dark] [--locale en|th] [--size WxH] [--text-size s|m|l|xl]
//!                                 [--data folder] [--home folder] [--scroll id=px] [--open id] [--keys k,k] [--hover x,y]
//!     snapshot compare <page.png> <app.png> <out.png>      page | app | difference, and the share of pixels that differ
//!     snapshot crop <in.png> <out.png> <x> <y> <w> <h> [zoom]
//!     snapshot ink <in.png> <x> <y> <w> <h>                  the rows and columns that have ink in a box
//!     snapshot edges <in.png> <x> <y0> <y1>                  the rows where one column of pixels changes colour
//!
//! `--open` starts the select with that id open, `--keys` presses keys (`tab`, `shift-tab`, `enter`) and `--hover` puts the
//! pointer at a point, which is how a focus ring, a hover state and a tooltip are photographed. Without it the pointer is
//! outside the window, whatever the reader's own is doing.
//!
//! The PNG is the window's client area at the display's scale, so it has no title bar. Preferences are in memory: a
//! screen starts from the options. The runtime runs on the data folder (an empty one when there is no `--data`) with no CLI
//! to find, so the model lists are the same every time; it writes only the `bin` and `offline` folders there.

mod compare;
mod measure;
mod specimen;

use fstack_app::backend::Env;
use fstack_app::prefs::{Prefs, TextSize, ThemePref};
use fstack_core::Locale;
use gpui_kit::*;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

struct Args {
    screen: String,
    out: PathBuf,
    prefs: Prefs,
    size: Size<Pixels>,
    data: PathBuf,
    home: PathBuf,
    /// Scroll areas to start part of the way down: (id, px).
    scrolls: Vec<(String, f32)>,
    /// Selects that start open, by id.
    opens: Vec<String>,
    /// Keys pressed once the screen is drawn.
    keys: Vec<String>,
    /// Where the pointer is, once the keys are pressed.
    hover: Option<Point<Pixels>>,
}

/// The tool's own screen: text in every font, for checking them against the browser (see specimen.html).
const SPECIMEN: &str = "specimen";

const USAGE: &str = "usage: snapshot <screen> <out.png> [--theme light|dark] [--locale en|th] [--size WIDTHxHEIGHT] \
[--text-size s|m|l|xl] [--data folder] [--home folder] [--scroll id=px] [--open id] [--keys k,k] [--hover x,y]\n       snapshot compare <page.png> <app.png> <out.png>\n       \
snapshot crop <in.png> <out.png> <x> <y> <w> <h> [zoom]";

fn parse_size(text: &str) -> Option<Size<Pixels>> {
    let (width, height) = text.split_once('x')?;
    Some(size(px(width.parse().ok()?), px(height.parse().ok()?)))
}

/// A new empty folder to read and write.
fn scratch() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fstack-snapshot-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("the temp folder can be made");
    dir
}

fn parse() -> Result<Args, String> {
    let mut positional = Vec::new();
    let mut prefs = Prefs {
        theme: ThemePref::Light,
        locale: Locale::En,
        ..Prefs::default()
    };
    let mut window_size = size(px(1280.), px(800.));
    let mut scrolls = Vec::new();
    let mut opens = Vec::new();
    let mut keys = Vec::new();
    let mut hover = None;
    let mut data = None;
    let mut home = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--theme" => match value()?.as_str() {
                "light" => prefs.theme = ThemePref::Light,
                "dark" => prefs.theme = ThemePref::Dark,
                other => return Err(format!("--theme is light or dark, not {other}")),
            },
            "--locale" => {
                let id = value()?;
                prefs.locale = Locale::parse(&id).ok_or(format!("--locale is en or th, not {id}"))?;
            }
            "--text-size" => {
                let id = value()?;
                prefs.text_size = TextSize::ALL
                    .into_iter()
                    .find(|s| s.id() == id)
                    .ok_or(format!("--text-size is s, m, l or xl, not {id}"))?;
            }
            "--size" => window_size = parse_size(&value()?).ok_or("--size is WIDTHxHEIGHT, in px")?,
            "--data" => data = Some(PathBuf::from(value()?)),
            "--home" => home = Some(PathBuf::from(value()?)),
            "--scroll" => {
                let spec = value()?;
                let (id, px) = spec.split_once('=').ok_or("--scroll is ID=PX")?;
                scrolls.push((id.to_owned(), px.parse().map_err(|_| "--scroll is ID=PX")?));
            }
            "--open" => opens.push(value()?),
            "--keys" => keys.extend(value()?.split(',').map(str::to_owned)),
            "--hover" => {
                let spec = value()?;
                let (x, y) = spec.split_once(',').ok_or("--hover is X,Y")?;
                let (x, y) = (x.parse::<f32>(), y.parse::<f32>());
                hover = Some(point(
                    px(x.map_err(|_| "--hover is X,Y")?),
                    px(y.map_err(|_| "--hover is X,Y")?),
                ));
            }
            flag if flag.starts_with("--") => return Err(format!("unknown option {flag}\n{USAGE}")),
            _ => positional.push(arg),
        }
    }
    let [screen, out] = <[String; 2]>::try_from(positional).map_err(|_| USAGE.to_string())?;
    if screen != SPECIMEN && !fstack_app::SCREENS.contains(&screen.as_str()) {
        return Err(format!(
            "no screen {screen}; the screens are {SPECIMEN}, {}",
            fstack_app::SCREENS.join(", ")
        ));
    }
    Ok(Args {
        screen,
        out: PathBuf::from(out),
        prefs,
        size: window_size,
        // shortcut: the folder is left behind when there is no `--data`; temp folders are cleaned by the OS.
        data: data.unwrap_or_else(scratch),
        home: home.unwrap_or_else(scratch),
        scrolls,
        opens,
        keys,
        hover,
    })
}

/// Shows a view that was built by name, so one window type serves every screen.
struct Holder(AnyView);

impl Render for Holder {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.0.clone()
    }
}

/// Moves the window's pointer to a point, as the mouse would.
fn pointer(window: &AnyWindowHandle, position: Point<Pixels>, cx: &mut AsyncApp) -> Result<(), String> {
    window
        .update(cx, |_, window, cx| pointer_to(window, position, cx))
        .map_err(|err| err.to_string())
}

fn pointer_to(window: &mut Window, position: Point<Pixels>, cx: &mut App) {
    let event = MouseMoveEvent {
        position,
        pressed_button: None,
        modifiers: Modifiers::default(),
    };
    window.dispatch_event(PlatformInput::MouseMove(event), cx);
}

/// One more frame, and a moment for what it started.
async fn redraw(window: &AnyWindowHandle, cx: &mut AsyncApp) -> Result<(), String> {
    window
        .update(cx, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .map_err(|err| err.to_string())?;
    cx.background_executor().timer(Duration::from_millis(30)).await;
    Ok(())
}

fn render(args: Args) -> ExitCode {
    let failure = std::rc::Rc::new(std::cell::RefCell::new(None::<String>));
    let report = failure.clone();
    gpui_kit::application()
        .with_assets(fstack_app::assets::Assets)
        .run(move |cx| {
            fstack_app::init(cx);
            let Args {
                screen,
                out,
                prefs,
                size: want,
                data,
                home,
                scrolls,
                opens,
                keys,
                hover,
            } = args;
            let env = Env::offline(data, home).expect("the runtime starts");
            // Before the screen is built, so it never draws without the model lists.
            let catalog = cx.foreground_executor().block_on(fstack_app::backend::catalog(&env));
            fstack_app::set_catalog(catalog, cx);
            fstack_app::prefs::init(prefs, None, cx);
            for (id, px) in &scrolls {
                fstack_app::scroll_to(id, *px, cx);
            }
            for id in &opens {
                fstack_app::open_select(id, cx);
            }
            let options = WindowOptions {
                show: false,
                focus: false,
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), want))),
                ..Default::default()
            };
            let opened = gpui_kit::open_window(options, cx, move |window, cx| {
                let view = if screen == SPECIMEN {
                    cx.new(|_| specimen::Specimen).into()
                } else {
                    fstack_app::screen(&screen, env, window, cx).expect("the screen name was checked")
                };
                cx.new(|_| Holder(view))
            });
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
                    // The window asks the OS where the real pointer is when it is made and sized, and this one sits at the
                    // screen's corner: a row under the reader's own pointer would be photographed hovered. It starts outside,
                    // and only `--hover` brings it in.
                    pointer(&window, point(px(-1e4), px(-1e4)), cx)?;
                    // A screen that reads on its own (the rail lists the folder) is photographed once the reads are in: no call
                    // pending for a while, since an answer's view may start the next read when it takes it.
                    let mut quiet = 0;
                    for _ in 0..500 {
                        quiet = if fstack_app::backend::in_flight() == 0 {
                            quiet + 1
                        } else {
                            0
                        };
                        if quiet >= 5 {
                            break;
                        }
                        cx.background_executor().timer(Duration::from_millis(30)).await;
                    }
                    // Draw again and again: what a frame measures (a scroll area's overflow, the code graph's size) shapes the
                    // next, and what a screen does on its second frame shows on the third or fourth.
                    for _ in 0..6 {
                        window
                            .update(cx, |_, window, cx| {
                                window.refresh();
                                window.draw(cx).clear(cx);
                            })
                            .map_err(|err| err.to_string())?;
                        cx.background_executor().timer(Duration::from_millis(30)).await;
                    }
                    for key in &keys {
                        let stroke = Keystroke::parse_with_os(key, OperatingSystem::Windows)
                            .map_err(|err| format!("--keys {key}: {err}"))?;
                        window
                            .update(cx, |_, window, cx| {
                                // As the keyboard sends it, so the window notes the input was the keyboard's: that is
                                // what shows a focus ring.
                                let before = window.focused(cx);
                                let down = KeyDownEvent {
                                    keystroke: stroke.clone(),
                                    is_held: false,
                                    prefer_character_input: false,
                                };
                                window.dispatch_event(PlatformInput::KeyDown(down), cx);
                                window.dispatch_event(
                                    PlatformInput::KeyUp(KeyUpEvent {
                                        keystroke: stroke.clone(),
                                    }),
                                    cx,
                                );
                                // The window moves focus on Tab through a binding of its root view; this one has none to
                                // hear a key the tool sends, so a Tab that moved nothing is made to.
                                if stroke.key == "tab" && window.focused(cx) == before {
                                    if stroke.modifiers.shift {
                                        window.focus_prev(cx)
                                    } else {
                                        window.focus_next(cx)
                                    }
                                }
                            })
                            .map_err(|err| err.to_string())?;
                        redraw(&window, cx).await?;
                    }
                    if let Some(position) = hover {
                        pointer(&window, position, cx)?;
                        // A tooltip comes up after half a second of the pointer staying.
                        for _ in 0..24 {
                            redraw(&window, cx).await?;
                        }
                    }
                    window
                        .update(cx, |_, window, cx| {
                            // The window re-reads the OS pointer whenever its bounds change, and one more change can land
                            // at any moment before this: the last frame is drawn with the pointer put outside again, in the
                            // same breath as the photograph.
                            if hover.is_none() {
                                pointer_to(window, point(px(-1e4), px(-1e4)), cx);
                                for _ in 0..2 {
                                    window.refresh();
                                    window.draw(cx).clear(cx);
                                }
                            }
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

fn main() -> ExitCode {
    let words: Vec<String> = std::env::args().skip(1).collect();
    match words.first().map(String::as_str) {
        Some("compare") => compare::run(&words[1..]),
        Some("crop") => compare::crop(&words[1..]),
        Some("ink") => compare::ink(&words[1..]),
        Some("edges") => compare::edges(&words[1..]),
        Some("measure") => measure::run(&words[1..]),
        _ => match parse() {
            Ok(args) => render(args),
            Err(message) => {
                eprintln!("{message}");
                ExitCode::from(2)
            }
        },
    }
}

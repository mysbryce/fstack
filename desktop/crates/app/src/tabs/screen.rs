//! The tab strip and the view of the tab on show, as one column: what the snapshot tool photographs against the page's
//! `main`, and the arrangement the workspace page puts its own content in.

use super::model::{Tab, Tabs};
use super::{TabBody, TabStrip};
use crate::backend::{self, Env};
use crate::theme::Tokens;
use gpui_kit::*;

/// The workspace the screens open: the code project of `fixtures/code`, which the parity tool adds as a third workspace.
pub const CODE_WORKSPACE: &str = "33333333-0000-4000-8000-000000000003";

struct Column {
    strip: Entity<TabStrip>,
    body: Entity<TabBody>,
}

impl Render for Column {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // What the shell does for the pages it holds; this column stands in for one.
        let prefs = crate::prefs::get(cx).clone();
        crate::theme::apply(prefs.theme, window, cx);
        window.set_rem_size(px(prefs.text_size.px()));
        let tk = *cx.global::<Tokens>();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(tk.background)
            .text_color(tk.foreground)
            .child(self.strip.clone())
            .child(div().relative().flex_1().min_h_0().child(self.body.clone()))
    }
}

/// A screen of the tabs by name; none when the data has no code workspace.
pub fn screen(name: &str, env: Env, window: &mut Window, cx: &mut App) -> Option<AnyView> {
    let workspace = backend::workspaces(&env).into_iter().find(|w| w.id == CODE_WORKSPACE)?;
    let ws = workspace.id.as_str();
    let tabs = cx.new(|_| Tabs::new(None));
    let on_show = match name {
        "tabs-file-rs-edited" => Tab::file(ws, "src/lib.rs"),
        "tabs-conflict" => Tab::file(ws, "tsconfig.json"),
        "tabs-graph" | "tabs-graph-node" => Tab::graph(ws),
        _ => Tab::file(ws, "web/cart.ts"),
    };
    tabs.update(cx, |tabs, cx| {
        for tab in [
            Tab::workspace(ws),
            Tab::file(ws, "web/cart.ts"),
            Tab::file(ws, "src/lib.rs"),
            Tab::graph(ws),
        ] {
            tabs.go(tab, None, cx);
        }
        tabs.go(on_show, None, cx);
    });
    let strip = cx.new(|cx| TabStrip::new(env.clone(), tabs.clone(), cx));
    let body = cx.new(|cx| TabBody::new(env.clone(), tabs, cx));
    let name = name.to_owned();
    // The views the body builds exist after its first frame, and what a person does on them comes in steps, each after the
    // events of the last have been handled.
    let (acting, cwd, handle) = (body.clone(), workspace.config.cwd.clone(), window.window_handle());
    cx.spawn(async move |cx| {
        let mut step = 0;
        for _ in 0..200 {
            let acted = cx.update_window(handle, |_, window, cx| {
                let ready = acting.read(cx).file_view().is_some() || acting.read(cx).graph_view().is_some();
                ready.then(|| act(&name, step, &env, &cwd, &acting, window, cx))
            });
            match acted {
                Ok(Some(false)) => step += 1,
                Ok(None) => {}
                _ => break,
            }
            cx.background_executor()
                .timer(std::time::Duration::from_millis(20))
                .await;
        }
    })
    .detach();
    Some(cx.new(|_| Column { strip, body }).into())
}

/// What a person did on the screen after it came up: typed, selected, pressed Save or opened a menu. Each call is one step;
/// true when there are no more.
fn act(name: &str, step: u32, env: &Env, cwd: &str, body: &Entity<TabBody>, window: &mut Window, cx: &mut App) -> bool {
    let file = body.read(cx).file_view().cloned();
    let graph = body.read(cx).graph_view().cloned();
    let editor = file.as_ref().and_then(|f| f.read(cx).editor().cloned());
    match (name, editor, file, graph) {
        (_, Some(editor), ..) if step == 0 && name != "tabs-file-ts" => {
            match name {
                // The page's menu takes the focus, and a textarea that has lost it shows no selection.
                "tabs-line-menu" => {}
                _ => editor.update(cx, |e, cx| e.focus_end(window, cx)),
            }
            match name {
                "tabs-file-rs-edited" | "tabs-conflict" => editor.update(cx, |e, cx| e.type_at_end("//", window, cx)),
                "tabs-completion" => editor.update(cx, |e, cx| e.type_at_end("\ncart.", window, cx)),
                _ => {}
            }
            matches!(name, "tabs-file-rs-edited")
        }
        ("tabs-completion", Some(editor), Some(file), _) => {
            let text = editor.read(cx).text(cx);
            let line = text.matches('\n').count();
            let asked = cx.foreground_executor().block_on(backend::complete(
                env,
                CODE_WORKSPACE,
                "web/cart.ts",
                &text,
                line,
                "cart.".len(),
            ));
            let items = asked.ok().flatten().map(|s| s.items).unwrap_or_default();
            editor.update(cx, |e, cx| e.open_menu(items, cx));
            file.update(cx, |_, cx| cx.notify());
            true
        }
        ("tabs-conflict", _, Some(file), _) => {
            // An agent wrote the file after the edits began.
            std::thread::sleep(std::time::Duration::from_millis(20));
            std::fs::write(
                std::path::Path::new(cwd).join("tsconfig.json"),
                "// changed by an agent\n",
            )
            .ok();
            file.update(cx, |f, cx| f.save_draft(cx));
            true
        }
        ("tabs-line-menu", Some(editor), Some(file), _) => {
            editor.update(cx, |e, cx| {
                e.select_lines(33, 35, cx);
                // The page keeps its scroll when a script selects: the lines are on screen already.
                e.scroll_to_line(1, window, cx);
            });
            let lines = editor.read(cx).selected_lines(cx);
            // [500, 760] of the page's window, less the 240px sidebar at the left of its middle column.
            file.update(cx, |f, cx| f.show_menu(point(px(260.), px(760.)), lines, cx));
            true
        }
        ("tabs-graph" | "tabs-graph-node", _, _, Some(graph)) => {
            let nodes = cx.foreground_executor().block_on(backend::graph(env, CODE_WORKSPACE));
            let first = nodes.as_ref().ok().and_then(|n| n.first().map(|n| n.name.clone()));
            graph.update(cx, |g, cx| {
                g.set_nodes(nodes, cx);
                if name == "tabs-graph-node" {
                    g.select(first.as_deref(), cx);
                }
            });
            true
        }
        _ => true,
    }
}

//! The screens of the tabs: the workspace page of the code project with its tab strip, and a file or the code graph on show,
//! in the state a person leaves it after typing, a save that was refused or a right-click.

use super::TabBody;
use super::graph_view::Graph;
use super::model::Tab;
use crate::backend::{self, Env};
use crate::shell::{Route, Shell};
use gpui_kit::*;

/// The workspace the screens open: the code project of `fixtures/code`, which the parity tool adds as a third workspace.
pub const CODE_WORKSPACE: &str = "33333333-0000-4000-8000-000000000003";

/// A screen of the tabs by name; none when the data has no code workspace.
pub fn screen(name: &str, env: Env, window: &mut Window, cx: &mut App) -> Option<AnyView> {
    let workspace = backend::workspaces(&env).into_iter().find(|w| w.id == CODE_WORKSPACE)?;
    let ws = workspace.id.as_str();
    let shell = cx.new(|cx| Shell::new(env.clone(), Route::Workspace(ws.to_owned()), window, cx));
    let on_show = match name {
        "tabs-file-rs-edited" => Tab::file(ws, "src/lib.rs"),
        "tabs-conflict" => Tab::file(ws, "tsconfig.json"),
        "tabs-graph" | "tabs-graph-node" | "tabs-graph-stale" | "tabs-graph-many" | "tabs-graph-search"
        | "tabs-graph-symbol" | "tabs-graph-long" => Tab::graph(ws),
        _ => Tab::file(ws, "web/cart.ts"),
    };
    let tabs = shell.read(cx).tabs();
    tabs.update(cx, |tabs, cx| {
        for tab in [
            Tab::file(ws, "web/cart.ts"),
            Tab::file(ws, "src/lib.rs"),
            Tab::graph(ws),
        ] {
            tabs.go(tab, None, cx);
        }
        tabs.go(on_show, None, cx);
    });
    // The tabs stay open under the home page, with none on show.
    if name == "home-tabs" {
        // After the tabs' events, which have the shell follow the last tab opened.
        let home = shell.clone();
        cx.defer(move |cx| home.update(cx, |shell, cx| shell.go(Route::Home, cx)));
        return Some(shell.into());
    }
    let name = name.to_owned();
    // The views of the tab on show exist after the first frame, and what a person does on them comes in steps, each after the
    // events of the last have been handled.
    let (watched, cwd, handle) = (shell.clone(), workspace.config.cwd.clone(), window.window_handle());
    cx.spawn(async move |cx| {
        let mut step = 0;
        for _ in 0..200 {
            let acted = cx.update_window(handle, |_, window, cx| {
                let body = watched.read(cx).body(cx)?;
                let ready = body.read(cx).file_view().is_some() || body.read(cx).graph_view().is_some();
                ready.then(|| act(&name, step, &env, &cwd, &body, window, cx))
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
    Some(shell.into())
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
            file.update(cx, |f, cx| f.show_menu(point(px(500.), px(760.)), lines, cx));
            true
        }
        (
            "tabs-graph" | "tabs-graph-node" | "tabs-graph-stale" | "tabs-graph-many" | "tabs-graph-search"
            | "tabs-graph-symbol" | "tabs-graph-long",
            _,
            _,
            Some(graph),
        ) => {
            let read = cx.foreground_executor().block_on(backend::graph(env, CODE_WORKSPACE));
            // The first is a plain node, the third "checkout", stale and linked to a node that is gone.
            let nodes: Vec<String> = read
                .iter()
                .flat_map(|(n, _)| n.iter().map(|n| n.name.clone()))
                .collect();
            // The graph with sixty-seven nodes: a search narrows the list, and the long one is picked from what is left.
            let query = match name {
                "tabs-graph-search" => "cart",
                "tabs-graph-long" => "breakdown",
                _ => "",
            };
            let picked = match name {
                "tabs-graph-node" => nodes.first().cloned(),
                "tabs-graph-stale" => nodes.get(2).cloned(),
                "tabs-graph-long" => nodes.iter().find(|n| n.contains(query)).cloned(),
                "tabs-graph-symbol" => Some("Cart".to_owned()),
                _ => None,
            };
            if step == 0 {
                graph.update(cx, |g, cx| {
                    g.set_graph(read.map(Graph::new), cx);
                    if !query.is_empty() {
                        g.search(query, window, cx);
                    }
                });
                // The search box tells of its words once this step is over, and that lets go of what was picked.
                return false;
            }
            graph.update(cx, |g, cx| g.select(picked.as_deref(), cx));
            // The page's list item took the click, and the focus with it.
            if name == "tabs-graph-long" {
                window.blur(cx);
            }
            true
        }
        _ => true,
    }
}

//! `client/src/components/rail/path-menu.tsx`: what a right-click on a file offers: put its path in the message, or copy it.

use crate::ui::{ContextMenu, MenuRow, Ui};
use gpui_kit::*;
use std::rc::Rc;

/// How a path goes into a message: relative to the workspace folder, in backticks so spaces and the end are clear.
pub fn prompt_path(rel: &str, dir: bool) -> String {
    format!("`{rel}{}`", if dir && !rel.is_empty() { "/" } else { "" })
}

/// The path on this computer, with the folder's own separator.
pub fn full_path(cwd: &str, rel: &str) -> String {
    if rel.is_empty() {
        return cwd.to_owned();
    }
    let sep = if cwd.contains('\\') { '\\' } else { '/' };
    let rel = rel.replace('/', &sep.to_string());
    format!("{}{sep}{rel}", cwd.trim_end_matches(['/', '\\']))
}

/// What goes into the message box, from the menu's own text.
pub type Insert = Rc<dyn Fn(String, &mut Window, &mut App)>;
/// The first and last line of a selection.
pub type Lines = (usize, usize);

/// The page's `PathMenu` open at `at`. `lines`: the lines selected in the file, to point the message at them alone.
/// `insert` receives what goes into the message box.
#[allow(clippy::too_many_arguments)]
pub fn path_menu(
    ui: &Ui,
    at: Point<Pixels>,
    cwd: &str,
    path: &str,
    dir: bool,
    lines: Option<Lines>,
    insert: Insert,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
) -> ContextMenu {
    let copy = |text: String| {
        move |_: &mut Window, cx: &mut App| cx.write_to_clipboard(ClipboardItem::new_string(text.clone()))
    };
    let mut menu = ContextMenu::new(ui, "path-menu", at, on_close)
        .label(if path.is_empty() {
            ".".to_owned()
        } else {
            path.to_owned()
        })
        .label_tip(path.to_owned())
        .item(MenuRow::new("message-square-plus", ui.t("path.insert"), {
            let (insert, text) = (insert.clone(), prompt_path(path, dir));
            move |window, cx| insert(text.clone(), window, cx)
        }));
    if let Some((from, to)) = lines {
        let text = if to > from {
            ui.tp(
                "file.lines",
                &[("from", (from as u64).into()), ("to", (to as u64).into())],
            )
        } else {
            ui.tp("file.line", &[("line", (from as u64).into())])
        };
        let range = if to > from {
            format!("{from}-{to}")
        } else {
            from.to_string()
        };
        let at_lines = prompt_path(&format!("{path}:{range}"), false);
        menu = menu.item(MenuRow::new("square-dashed-text", text, move |window, cx| {
            insert(at_lines.clone(), window, cx)
        }));
    }
    menu.item(MenuRow::new(
        "copy",
        ui.t("path.copy"),
        copy(if path.is_empty() {
            ".".to_owned()
        } else {
            path.to_owned()
        }),
    ))
    .item(MenuRow::new("copy", ui.t("path.copyFull"), copy(full_path(cwd, path))))
}

#[cfg(test)]
mod tests {
    use super::{full_path, prompt_path};

    #[test]
    fn a_path_goes_into_a_message_in_backticks() {
        assert_eq!(prompt_path("src/a b.ts", false), "`src/a b.ts`");
        assert_eq!(prompt_path("src", true), "`src/`");
        assert_eq!(prompt_path("", true), "``");
        assert_eq!(prompt_path("web/cart.ts:5-9", false), "`web/cart.ts:5-9`");
    }

    #[test]
    fn the_full_path_takes_the_folders_separator() {
        assert_eq!(
            full_path("C:\\work\\shop\\", "web/cart.ts"),
            "C:\\work\\shop\\web\\cart.ts"
        );
        assert_eq!(full_path("/home/me/shop", "web/cart.ts"), "/home/me/shop/web/cart.ts");
        assert_eq!(full_path("/home/me/shop", ""), "/home/me/shop");
    }
}

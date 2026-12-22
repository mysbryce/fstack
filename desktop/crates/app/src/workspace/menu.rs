//! `components/feed/command-menu.tsx`: what the "/" and "$" menus list, and the panel that shows them.

use super::Composer;
use crate::ui::{ScrollY, Size, Tw, Ui, agent_name};
use fstack_core::{AgentKind, CliCommand, CommandKind, CommandSource, Param};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Commands fstack runs itself, before any CLI sees the text.
pub const APP_COMMANDS: [&str; 7] = [
    "stop",
    "stop-all",
    "resume",
    "goal",
    "task",
    "learn-my-flow",
    "interrogate",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuItem {
    pub key: String,
    pub label: String,
    pub description: String,
    /// Replaces the trigger token.
    pub insert: String,
    pub group: String,
    /// The CLI expands it only at the very start of a message (claude, agy): picked mid-text, it moves there.
    pub lead: bool,
}

/// The token being typed at the caret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trigger {
    pub ch: char,
    pub query: String,
    /// Byte offset of the `/` or `$`.
    pub start: usize,
}

/// A word character of the page's `[\w:.-]`: `\w` is ASCII there.
fn is_token(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '.' | '-')
}

/// "/x" only at the very start of the message (CLIs expand it only there), "$x" anywhere: the page's
/// `/(^|\s)([/$])([\w:.-]*)$/` on the text before the caret.
pub fn trigger_at(text: &str, caret: usize) -> Option<Trigger> {
    let before = text.get(..caret)?;
    let word = before.len() - before.trim_end_matches(is_token).len();
    let head = &before[..before.len() - word];
    let ch = head.chars().next_back().filter(|c| matches!(c, '/' | '$'))?;
    let start = head.len() - 1;
    if !head[..start].chars().next_back().is_none_or(char::is_whitespace) || (ch == '/' && start != 0) {
        return None;
    }
    Some(Trigger {
        ch,
        query: before[before.len() - word..].to_lowercase(),
        start,
    })
}

/// `/^\/\w/`: the text opens with a slash command.
pub fn opens_with_command(text: &str) -> bool {
    text.strip_prefix('/')
        .and_then(|rest| rest.chars().next())
        .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// How each CLI wants a skill or plugin named in a message.
fn mention(agent: AgentKind, c: &CliCommand) -> String {
    if agent != AgentKind::Codex {
        return format!("/{}", c.name);
    }
    // shortcut: codex plugin mention syntax comes from strings in the codex binary, not from a test run.
    match c.kind {
        CommandKind::Plugin => format!("[@{}](plugin://{})", c.name, c.id.as_deref().unwrap_or(&c.name)),
        _ => format!("${}", c.name),
    }
}

fn kind_name(kind: CommandKind) -> &'static str {
    match kind {
        CommandKind::Command => "command",
        CommandKind::Skill => "skill",
        CommandKind::Plugin => "plugin",
    }
}

fn source_name(source: CommandSource) -> &'static str {
    match source {
        CommandSource::Project => "project",
        CommandSource::User => "user",
        CommandSource::Plugin => "plugin",
        CommandSource::Builtin => "builtin",
    }
}

/// The entries of the menu for what is typed: the page's `useMenuItems`, over `cli` (what the CLI lists in this folder).
pub fn menu_items(ui: &Ui, agent: AgentKind, trigger: &Trigger, cli: &[CliCommand]) -> Vec<MenuItem> {
    let query = &trigger.query;
    let matches = |name: &str, description: &str| {
        query.is_empty() || name.to_lowercase().contains(query) || description.to_lowercase().contains(query)
    };
    let agent_param = [("agent", Param::from(agent_name(agent)))];
    let describe = |c: &CliCommand| {
        if c.description.is_empty() {
            ui.t(&format!("cmd.source.{}", source_name(c.source))).to_string()
        } else {
            c.description.clone()
        }
    };
    let mut items = Vec::new();
    if trigger.ch == '/' {
        for c in APP_COMMANDS.iter().filter(|c| matches(c, "")) {
            items.push(MenuItem {
                key: format!("app:{c}"),
                label: format!("/{c}"),
                description: ui.t(&format!("cmd.{c}")).to_string(),
                insert: format!("/{c} "),
                group: ui.t("cmd.groupApp").to_string(),
                lead: false,
            });
        }
        if agent != AgentKind::Codex {
            let group = ui.tp("cmd.groupCli", &agent_param).to_string();
            for c in cli
                .iter()
                .filter(|c| c.kind != CommandKind::Plugin && matches(&c.name, &c.description))
            {
                items.push(MenuItem {
                    key: format!("cli:{}:{}", kind_name(c.kind), c.name),
                    label: match c.hint.as_deref().filter(|h| !h.is_empty()) {
                        Some(hint) => format!("/{} {hint}", c.name),
                        None => format!("/{}", c.name),
                    },
                    description: describe(c),
                    insert: format!("/{} ", c.name),
                    group: group.clone(),
                    lead: false,
                });
            }
        }
    } else {
        for c in cli
            .iter()
            .filter(|c| c.kind != CommandKind::Command && matches(&c.name, &c.description))
        {
            let plugin = c.kind == CommandKind::Plugin;
            items.push(MenuItem {
                key: format!("cli:{}:{}", kind_name(c.kind), c.name),
                label: format!("{}{}", if plugin { '@' } else { '$' }, c.name),
                description: describe(c),
                insert: format!("{} ", mention(agent, c)),
                group: ui
                    .tp(
                        if plugin { "cmd.groupPlugins" } else { "cmd.groupSkills" },
                        &agent_param,
                    )
                    .to_string(),
                lead: agent != AgentKind::Codex,
            });
        }
    }
    items.truncate(80);
    items
}

/// What the menu shows now: the token, its entries, the one highlighted, and the line under them.
pub struct Menu {
    pub trigger: Trigger,
    pub items: Vec<MenuItem>,
    pub shown: usize,
    pub note: Option<&'static str>,
}

/// `CommandMenu`: the panel above the box. Rows keep the caret in the text (no focus change on a press).
pub fn panel(ui: &Ui, menu: &Menu, cx: &Context<Composer>) -> impl IntoElement {
    let tk = ui.tk;
    let mut rows = div().flex().flex_col();
    let mut down = ui.steps();
    for (i, item) in menu.items.iter().enumerate() {
        if i == 0 || menu.items[i - 1].group != item.group {
            rows = rows.child(
                div()
                    .px(ui.r(0.625))
                    .pt(ui.r(0.5))
                    .pb(ui.r(0.25))
                    .text(ui, Size::Rem(0.6875))
                    .medium()
                    .text_color(tk.muted_foreground)
                    .child(item.group.to_uppercase()),
            );
        }
        let active = i == menu.shown;
        // py-1.5 around a name of text-[0.8125rem], then the gap-0.5 and a line of text-xs.
        let row = down.next(2.05 + if item.description.is_empty() { 0. } else { 1.125 });
        rows = rows.child(
            div()
                .id(("composer-opt", i))
                .flex()
                .flex_col()
                .gap(ui.r(0.125))
                .w_full()
                .h(row)
                .rounded(ui.radius(1.))
                .px(ui.r(0.625))
                .py(ui.r(0.375))
                .cursor_pointer()
                .when(active, |d| d.bg(tk.accent))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(move |this, _, window, cx| this.pick_at(i, window, cx)))
                // A real move, not `on_hover`: a menu opening under a still pointer keeps its first row lit.
                .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| this.hover(i, cx)))
                .child(
                    div()
                        .mono(ui, Size::Rem(0.8125))
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(item.label.clone()),
                )
                .when(!item.description.is_empty(), |d| {
                    d.child(
                        div()
                            .text(ui, Size::Xs)
                            .text_color(tk.muted_foreground)
                            .line_clamp(1)
                            .child(item.description.clone()),
                    )
                }),
        );
    }
    let note = menu
        .note
        .map(|key| ui.t(key))
        .or_else(|| menu.items.is_empty().then(|| ui.t("cmd.none")));
    let list = div().p(ui.r(0.25)).child(rows).children(note.map(|note| {
        div()
            .px(ui.r(0.625))
            .py(ui.r(0.5))
            .text(ui, Size::Xs)
            .text_color(tk.muted_foreground)
            .child(note)
    }));
    div()
        .id("composer-menu-panel")
        .occlude()
        .absolute()
        .left_0()
        .right_0()
        .bottom(relative(1.))
        .mb(ui.r(0.5))
        .flex()
        .flex_col()
        .max_h(ui.r(18.))
        .rounded(ui.radius(1.4))
        .border_1()
        .border_color(tk.border)
        .bg(tk.popover)
        .text_color(tk.popover_foreground)
        .text(ui, Size::Sm)
        .shadow(vec![
            BoxShadow {
                color: hsla(0., 0., 0., 0.1),
                offset: point(px(0.), px(10.)),
                blur_radius: px(15.),
                spread_radius: px(-3.),
                inset: false,
            },
            BoxShadow {
                color: hsla(0., 0., 0., 0.1),
                offset: point(px(0.), px(4.)),
                blur_radius: px(6.),
                spread_radius: px(-4.),
                inset: false,
            },
        ])
        .child(ScrollY::new(ui, "composer-menu", list))
}

#[cfg(test)]
mod tests {
    use super::{MenuItem, Trigger, menu_items, opens_with_command, trigger_at};
    use crate::ui::Ui;
    use fstack_core::{AgentKind, CliCommand, CommandKind, CommandSource};
    use gpui_kit::TestAppContext;

    fn command(name: &str, kind: CommandKind) -> CliCommand {
        CliCommand {
            name: name.into(),
            description: format!("does {name}"),
            kind,
            source: CommandSource::Project,
            hint: None,
            id: None,
        }
    }

    fn at(text: &str) -> Option<Trigger> {
        trigger_at(text, text.len())
    }

    #[test]
    fn a_slash_counts_only_at_the_start_and_a_dollar_anywhere() {
        let slash = at("/co").expect("a slash command");
        assert_eq!((slash.ch, slash.query.as_str(), slash.start), ('/', "co", 0));
        assert_eq!(at("/").map(|t| t.query), Some(String::new()));
        assert!(
            at("hello /co").is_none(),
            "a CLI expands a slash only at the very start"
        );
        assert!(at(" /co").is_none(), "not even after a space");
        assert_eq!(
            at("fix this $Sk-1").map(|t| (t.ch, t.query, t.start)),
            Some(('$', "sk-1".into(), 9))
        );
        assert!(at("price$5").is_none(), "a dollar sign inside a word is no token");
        assert!(at("/compact now").is_none(), "the word ended");
        assert!(at("/a/b").is_none());
        assert!(at("a\n$x").is_some(), "a newline is a space");
        // The caret counts, not the end of the text.
        assert_eq!(trigger_at("/co later", 3).map(|t| t.query), Some("co".into()));
        assert!(
            trigger_at("ü/co", 1).is_none(),
            "a caret inside a character is no token"
        );
        assert!(trigger_at("ü/co", 3).is_none(), "a slash after a letter is no token");
    }

    #[test]
    fn a_message_opens_with_a_command_only_for_slash_and_a_word_character() {
        assert!(opens_with_command("/compact x"));
        assert!(opens_with_command("/_x"));
        assert!(!opens_with_command("/ x"));
        assert!(!opens_with_command("compact"));
        assert!(!opens_with_command("//x"));
    }

    #[gpui_kit::test]
    fn the_menus_list_fstacks_commands_then_the_clis(cx: &mut TestAppContext) {
        crate::testing::init(cx);
        let window = cx.add_window(|_, _| gpui_kit::Empty);
        let cli = vec![
            command("compact", CommandKind::Command),
            command("deploy", CommandKind::Skill),
            command("figma", CommandKind::Plugin),
        ];
        let (slash_all, slash_c, dollar_codex, dollar_claude, none) = window
            .update(cx, |_, window, cx| {
                let ui = Ui::new(window, cx);
                let slash = |q: &str| Trigger {
                    ch: '/',
                    query: q.into(),
                    start: 0,
                };
                let keys = |items: Vec<MenuItem>| items.into_iter().map(|i| i.key).collect::<Vec<_>>();
                (
                    keys(menu_items(&ui, AgentKind::Claude, &slash(""), &cli)),
                    menu_items(&ui, AgentKind::Claude, &slash("co"), &cli),
                    menu_items(
                        &ui,
                        AgentKind::Codex,
                        &Trigger {
                            ch: '$',
                            query: String::new(),
                            start: 0,
                        },
                        &cli,
                    ),
                    menu_items(
                        &ui,
                        AgentKind::Claude,
                        &Trigger {
                            ch: '$',
                            query: "fig".into(),
                            start: 0,
                        },
                        &cli,
                    ),
                    keys(menu_items(&ui, AgentKind::Codex, &slash(""), &cli)),
                )
            })
            .unwrap();
        assert_eq!(
            slash_all,
            [
                "app:stop",
                "app:stop-all",
                "app:resume",
                "app:goal",
                "app:task",
                "app:learn-my-flow",
                "app:interrogate",
                "cli:command:compact",
                "cli:skill:deploy"
            ]
        );
        // "co" is in "compact" and in the description "does compact"; of fstack's it is none.
        assert_eq!(
            slash_c.iter().map(|i| i.key.as_str()).collect::<Vec<_>>(),
            ["cli:command:compact"]
        );
        assert_eq!(
            (slash_c[0].label.as_str(), slash_c[0].insert.as_str()),
            ("/compact", "/compact ")
        );
        assert_eq!(slash_c[0].group, "claude commands and skills");
        // codex reads no slash command: its menu is fstack's alone, and its skills and plugins go in by its own syntax.
        assert_eq!(none.len(), 7);
        assert_eq!(
            dollar_codex
                .iter()
                .map(|i| (i.label.as_str(), i.insert.as_str(), i.lead))
                .collect::<Vec<_>>(),
            [
                ("$deploy", "$deploy ", false),
                ("@figma", "[@figma](plugin://figma) ", false)
            ]
        );
        assert_eq!(
            dollar_claude
                .iter()
                .map(|i| (i.insert.as_str(), i.lead))
                .collect::<Vec<_>>(),
            [("/figma ", true)]
        );
        assert_eq!(dollar_claude[0].group, "claude plugins");
    }
}

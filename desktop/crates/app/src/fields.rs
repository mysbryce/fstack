//! `components/settings/workspace-fields.tsx`: the controls the workspace form and the settings page share.

use crate::ui::{
    BtnSize, Button, Select, SelectOption, Size, TextField, Tip, Tw, Ui, Variant, agent_mark, agent_name, card,
    checkbox, field, hint, icon, legend, radio,
};
use fstack_core::{AgentConfig, AgentKind, Catalog, Permission, WorkspaceDefaults};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;

/// `DEFAULT` of the page: the empty choice of a model or an effort.
pub const DEFAULT: &str = "__default";
/// The model list's last entry: type a model the CLI knows but its list does not show.
pub const CUSTOM: &str = "__custom";

/// Each CLI's models and efforts, which the selects list. A global: the list is read once, and `agy` adds its part later.
pub struct Models(pub Catalog);

impl Global for Models {}

/// What the controls report. The form and the settings page apply it to their own values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Orchestrator(AgentConfig),
    Agents(Vec<AgentKind>),
    Permission(Permission),
    Budget(u64),
    MaxWorkers(u32),
    Review(bool),
}

pub type OnChange = Rc<dyn Fn(Change, &mut Window, &mut App)>;

/// The locale keys of a permission's name and its explanation.
pub fn permission_text(p: Permission) -> (&'static str, &'static str) {
    match p {
        Permission::Read => ("perm.read", "perm.read.detail"),
        Permission::Edit => ("perm.edit", "perm.edit.detail"),
        Permission::Full => ("perm.full", "perm.full.detail"),
    }
}

/// `grid grid-cols-2 gap-2 sm:grid-cols-4`: the four cards of the agents, in a row, or two by two when narrow.
fn card_grid(ui: &Ui, cards: Vec<AnyElement>) -> Div {
    let per_row = if ui.sm() { 4 } else { 2 };
    let rows: Vec<Vec<AnyElement>> = {
        let mut rows = Vec::new();
        let mut it = cards.into_iter().peekable();
        while it.peek().is_some() {
            rows.push(it.by_ref().take(per_row).collect());
        }
        rows
    };
    div()
        .flex()
        .flex_col()
        .gap(ui.r(0.5))
        .children(rows.into_iter().map(|row| {
            div()
                .flex()
                .gap(ui.r(0.5))
                .children(row.into_iter().map(|c| div().flex_1().min_w_0().child(c)))
        }))
}

/// The AI the user talks to, and the CLIs the team may use.
pub fn ai_choice(
    ui: &Ui,
    form: &WorkspaceDefaults,
    on: OnChange,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let tk = ui.tk;
    let main = form.orchestrator.agent;
    let talk = AgentKind::ALL.map(|a| {
        let on = on.clone();
        card(
            ui,
            SharedString::from(format!("ai-{}", agent_name(a))),
            main == a,
            main == a,
            window,
            cx,
        )
        .items_center()
        .text(ui, Size::Sm)
        .medium()
        .on_click(move |_, window, cx| {
            on(
                Change::Orchestrator(AgentConfig {
                    agent: a,
                    model: String::new(),
                    effort: String::new(),
                }),
                window,
                cx,
            )
        })
        .child(radio(ui, main == a))
        .child(agent_mark(a, ui.r(0.875), tk.foreground))
        .child(agent_name(a))
        .into_any_element()
    });
    let team = AgentKind::ALL.map(|a| {
        let is_main = main == a;
        let on_list = form.agents.clone();
        let on = on.clone();
        let checked = is_main || form.agents.contains(&a);
        card(
            ui,
            SharedString::from(format!("team-{}", agent_name(a))),
            checked,
            !is_main,
            window,
            cx,
        )
        .items_center()
        .text(ui, Size::Sm)
        .when(is_main, |d| d.cursor_default())
        .when(!is_main, |d| {
            d.on_click(move |_, window, cx| {
                let next = AgentKind::ALL
                    .into_iter()
                    .filter(|x| {
                        if *x == a {
                            !on_list.contains(&a)
                        } else {
                            on_list.contains(x)
                        }
                    })
                    .collect();
                on(Change::Agents(next), window, cx)
            })
        })
        .child(checkbox(ui, checked, is_main))
        .child(agent_mark(a, ui.r(0.875), tk.foreground))
        .child(div().medium().child(agent_name(a)))
        .when(AgentKind::IMAGE.contains(&a), |d| {
            // The page's `<title>` inside the icon.
            d.child(
                div()
                    .id(SharedString::from(format!("images-{}", agent_name(a))))
                    .ml_auto()
                    .tip(ui.t("form.images"))
                    .child(icon("image", ui.r(1.), tk.muted_foreground)),
            )
        })
        .into_any_element()
    });
    div()
        .flex()
        .flex_col()
        .gap(ui.r(1.25))
        .child(
            div().flex().flex_col().child(legend(ui, ui.t("form.ai"))).child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui.r(0.5))
                    .child(card_grid(ui, talk.into()))
                    .child(hint(ui, ui.t("form.aiHint"))),
            ),
        )
        .child(
            div().flex().flex_col().child(legend(ui, ui.t("form.agents"))).child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui.r(0.5))
                    .child(card_grid(ui, team.into()))
                    .child(hint(ui, ui.t("form.agentsHint"))),
            ),
        )
}

/// `PermissionChoice`: three cards, one per level, each with what it allows.
pub fn permission_choice(
    ui: &Ui,
    permission: Permission,
    on: OnChange,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let tk = ui.tk;
    let cards = [Permission::Read, Permission::Edit, Permission::Full].map(|p| {
        let on = on.clone();
        let (name, detail) = permission_text(p);
        card(
            ui,
            SharedString::from(format!("perm-{name}")),
            permission == p,
            permission == p,
            window,
            cx,
        )
        .on_click(move |_, window, cx| on(Change::Permission(p), window, cx))
        // A native radio stretches to the card's height and draws itself in the middle.
        .child(
            div()
                .mt(ui.r(0.25))
                .flex()
                .items_center()
                .child(radio(ui, permission == p)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(ui.r(0.125))
                .child(div().text(ui, Size::Sm).medium().child(ui.t(name)))
                .child(
                    div()
                        .text(ui, Size::Xs)
                        .text_color(tk.muted_foreground)
                        .child(ui.t(detail)),
                ),
        )
    });
    div()
        .flex()
        .flex_col()
        .child(legend(ui, ui.t("form.permission")))
        .child(div().flex().flex_col().gap(ui.r(0.5)).children(cards))
}

/// The two number boxes of the limits, which keep what is typed until it is a whole number in range.
pub struct Limits {
    pub budget: Entity<InputState>,
    pub max_workers: Entity<InputState>,
}

/// `count` of the page: whole, at least 0 and at most `max`; anything else is 0.
pub fn count(text: &str, max: u64) -> u64 {
    let n: f64 = text.trim().parse().unwrap_or(0.);
    if n.is_nan() {
        0
    } else {
        (n.max(0.).floor() as u64).min(max)
    }
}

impl Limits {
    pub fn new<V: 'static>(
        window: &mut Window,
        cx: &mut Context<V>,
        budget: u64,
        max_workers: u32,
        placeholder: SharedString,
        on_change: impl Fn(&mut V, Change, &mut Window, &mut Context<V>) + Clone + 'static,
    ) -> Self {
        let make = |window: &mut Window, cx: &mut Context<V>, value: u64| {
            cx.new(|cx| {
                let mut state = InputState::new(window, cx).placeholder(placeholder.clone());
                if value > 0 {
                    state.set_value(value.to_string(), window, cx);
                }
                state
            })
        };
        let budget = make(window, cx, budget);
        let max_workers = make(window, cx, u64::from(max_workers));
        for (state, is_budget) in [(&budget, true), (&max_workers, false)] {
            let on_change = on_change.clone();
            cx.subscribe_in(state, window, move |this, state, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::Change) {
                    return;
                }
                let text = state.read(cx).value();
                let n = count(&text, if is_budget { 1_000_000_000_000 } else { 50 });
                // The box shows the number it holds: "abc" is nothing, "007" is 7.
                let shown = if n == 0 { String::new() } else { n.to_string() };
                if text.as_ref() != shown {
                    state.update(cx, |s, cx| s.set_value(shown, window, cx));
                }
                on_change(
                    this,
                    if is_budget {
                        Change::Budget(n)
                    } else {
                        Change::MaxWorkers(n as u32)
                    },
                    window,
                    cx,
                );
            })
            .detach();
        }
        Limits { budget, max_workers }
    }
}

/// Token budget, team size and review: what keeps a workspace's cost in check.
pub fn limit_fields(
    ui: &Ui,
    limits: &Limits,
    review: bool,
    on: OnChange,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let tk = ui.tk;
    let w48 = ui.r(12.);
    let on_review = {
        let on = on.clone();
        move |_: &ClickEvent, window: &mut Window, cx: &mut App| on(Change::Review(!review), window, cx)
    };
    div()
        .flex()
        .flex_col()
        .gap(ui.r(1.25))
        .child(field(
            ui,
            ui.t("form.budget"),
            Some(ui.t("form.budgetHint")),
            TextField::new(ui, "ws-budget", &limits.budget).width(w48),
        ))
        .child(field(
            ui,
            ui.t("form.maxWorkers"),
            Some(ui.t("form.maxWorkersHint")),
            TextField::new(ui, "ws-max-workers", &limits.max_workers).width(w48),
        ))
        .child(
            card(ui, "review", review, true, window, cx)
                .on_click(on_review)
                .child(div().mt(ui.r(0.125)).child(checkbox(ui, review, false)))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(ui.r(0.125))
                        .child(div().text(ui, Size::Sm).medium().child(ui.t("form.review")))
                        .child(
                            div()
                                .text(ui, Size::Xs)
                                .text_color(tk.muted_foreground)
                                .child(ui.t("form.reviewHint")),
                        ),
                ),
        )
}

/// One model and effort choice with its CLI: the orchestrator, a fallback or a team member.
pub struct AgentRow {
    pub config: AgentConfig,
    /// "Type my own" was chosen for this CLI.
    pub typing: bool,
    /// The model typed by hand.
    pub model: Entity<InputState>,
}

pub enum AgentEdit {
    Config(AgentConfig),
    Typing(bool),
}

pub type OnAgent = Rc<dyn Fn(AgentEdit, &mut Window, &mut App)>;

fn agent_of(name: &str) -> Option<AgentKind> {
    AgentKind::ALL.into_iter().find(|a| agent_name(*a) == name)
}

/// Which row `agent_fields` draws: its element id, its values, the label of the empty model choice, and whether the CLI
/// is a control of its own (the orchestrator's is chosen elsewhere).
pub struct AgentSlot<'a> {
    pub id: &'a str,
    pub row: &'a AgentRow,
    pub empty: SharedString,
    pub pick_agent: bool,
}

/// `AgentFields`: the CLI, its model and its effort, as the separate controls the caller lays out. `allowed` is the CLIs
/// the workspace allows; the current one stays listed, so a choice the user unchecked still shows.
pub fn agent_fields(
    ui: &Ui,
    slot: AgentSlot,
    catalog: &Catalog,
    allowed: &[AgentKind],
    on: OnAgent,
) -> Vec<AnyElement> {
    let AgentSlot {
        id,
        row,
        empty,
        pick_agent,
    } = slot;
    let tk = ui.tk;
    let value = &row.config;
    let cli = catalog.get(&value.agent);
    let models = cli.map(|c| c.models.as_slice()).unwrap_or_default();
    // Efforts the chosen model takes, when its CLI says; else the CLI's own list.
    let efforts_of = |model: &str| -> Vec<String> {
        models
            .iter()
            .find(|m| m.id == model)
            .and_then(|m| m.efforts.clone())
            .or_else(|| cli.map(|c| c.efforts.clone()))
            .unwrap_or_default()
    };
    let efforts = efforts_of(&value.model);
    let typing = row.typing || (!value.model.is_empty() && !models.iter().any(|m| m.id == value.model));
    let mut out = Vec::new();
    if pick_agent {
        let on = on.clone();
        let (model, effort) = (String::new(), String::new());
        out.push(
            Select::new(
                ui,
                format!("{id}-agent"),
                agent_name(value.agent),
                AgentKind::ALL
                    .into_iter()
                    .filter(|a| allowed.contains(a) || *a == value.agent)
                    .map(|a| SelectOption::new(agent_name(a), agent_name(a)).agent(a))
                    .collect(),
                move |choice, window, cx| {
                    if let Some(agent) = agent_of(choice) {
                        on(
                            AgentEdit::Config(AgentConfig {
                                agent,
                                model: model.clone(),
                                effort: effort.clone(),
                            }),
                            window,
                            cx,
                        );
                    }
                },
            )
            .into_any_element(),
        );
    }
    if typing {
        let clear = {
            let (on, value) = (on.clone(), value.clone());
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                on(AgentEdit::Typing(false), window, cx);
                on(
                    AgentEdit::Config(AgentConfig {
                        model: String::new(),
                        ..value.clone()
                    }),
                    window,
                    cx,
                );
            }
        };
        out.push(
            div()
                .flex()
                .gap(ui.r(0.25))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(TextField::new(ui, format!("{id}-model"), &row.model).mono()),
                )
                .child(
                    Button::new(SharedString::from(format!("{id}-model-list")), ui)
                        .tip(ui.t("form.modelList"))
                        .variant(Variant::Ghost)
                        .size(BtnSize::Icon)
                        .on_click(clear)
                        .child(icon("x", ui.r(1.), tk.foreground)),
                )
                .into_any_element(),
        );
    } else {
        let mut options = vec![SelectOption::new(DEFAULT, empty.clone())];
        options.extend(
            models
                .iter()
                .map(|m| SelectOption::new(m.id.clone(), m.label.clone()).tip(m.id.clone())),
        );
        options.push(SelectOption::new(CUSTOM, ui.t("form.modelCustom")));
        let (on, current, known) = (on.clone(), value.clone(), models.to_vec());
        let default_efforts = cli.map(|c| c.efforts.clone()).unwrap_or_default();
        out.push(
            Select::new(
                ui,
                format!("{id}-model"),
                if value.model.is_empty() {
                    SharedString::from(DEFAULT)
                } else {
                    value.model.clone().into()
                },
                options,
                move |choice, window, cx| {
                    if choice.as_ref() == CUSTOM {
                        return on(AgentEdit::Typing(true), window, cx);
                    }
                    let next = if choice.as_ref() == DEFAULT {
                        String::new()
                    } else {
                        choice.to_string()
                    };
                    // An effort the new model does not take goes back to the default.
                    let takes = known
                        .iter()
                        .find(|m| m.id == next)
                        .and_then(|m| m.efforts.clone())
                        .unwrap_or_else(|| default_efforts.clone());
                    let effort = if takes.contains(&current.effort) {
                        current.effort.clone()
                    } else {
                        String::new()
                    };
                    on(
                        AgentEdit::Config(AgentConfig {
                            model: next,
                            effort,
                            ..current.clone()
                        }),
                        window,
                        cx,
                    );
                },
            )
            .into_any_element(),
        );
    }
    let mut options = vec![SelectOption::new(DEFAULT, empty)];
    options.extend(efforts.iter().map(|e| SelectOption::new(e.clone(), e.clone())));
    let (on, current) = (on, value.clone());
    out.push(
        Select::new(
            ui,
            format!("{id}-effort"),
            if value.effort.is_empty() {
                SharedString::from(DEFAULT)
            } else {
                value.effort.clone().into()
            },
            options,
            move |choice, window, cx| {
                let effort = if choice.as_ref() == DEFAULT {
                    String::new()
                } else {
                    choice.to_string()
                };
                on(
                    AgentEdit::Config(AgentConfig {
                        effort,
                        ..current.clone()
                    }),
                    window,
                    cx,
                );
            },
        )
        .disabled(efforts.is_empty() && value.effort.is_empty())
        .into_any_element(),
    );
    out
}

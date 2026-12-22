//! `client/src/routes/settings.tsx`: the settings page, with its sidebar and four tabs.

use crate::backend::{self, Env, Failure};
use crate::fields::{Change, FullAccess, Limits, OnChange, ai_choice, limit_fields, permission_choice};
use crate::prefs::{self, TextSize, ThemePref};
use crate::providers::{self, ProviderEvent, ProviderForm};
use crate::shell::{Route, Shell};
use crate::ui::{
    BtnSize, Button, HoverIf, ScrollY, Size, Tw, Ui, Variant, hint_relaxed, icon, legend, pill, ring_shadow,
};
use fstack_core::{Locale, Permission, Provider};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    General,
    Appearance,
    Workspace,
    Providers,
}

impl Tab {
    pub const ALL: [Tab; 4] = [Tab::General, Tab::Appearance, Tab::Workspace, Tab::Providers];

    /// The name in the URL of the page, and the key of its label: `prefs.<name>`.
    pub fn name(self) -> &'static str {
        match self {
            Tab::General => "general",
            Tab::Appearance => "appearance",
            Tab::Workspace => "workspace",
            Tab::Providers => "providers",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Tab::General => "bell",
            Tab::Appearance => "palette",
            Tab::Workspace => "square-plus",
            Tab::Providers => "plug",
        }
    }
}

pub struct Settings {
    shell: WeakEntity<Shell>,
    env: Env,
    tab: Tab,
    pub providers: Result<Vec<Provider>, Failure>,
    /// Why the last removal failed: shown over the list, which stays, as the page's `remove.error` is.
    pub removal: Option<Failure>,
    /// The provider the user is asked to confirm deleting.
    pub confirm: Option<Provider>,
    provider_form: Option<Entity<ProviderForm>>,
    full: Option<Entity<FullAccess>>,
    limits: Limits,
    /// The language the limit boxes' placeholders were made in.
    limits_locale: Locale,
}

impl Settings {
    pub fn new(shell: WeakEntity<Shell>, env: Env, tab: Tab, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let limits_locale = prefs::get(cx).locale;
        Settings {
            shell,
            providers: backend::providers(&env),
            removal: None,
            env,
            tab,
            confirm: None,
            provider_form: None,
            full: None,
            limits: Self::limits(limits_locale, window, cx),
            limits_locale,
        }
    }

    fn limits(locale: Locale, window: &mut Window, cx: &mut Context<Self>) -> Limits {
        let defaults = prefs::get(cx).workspace.apply();
        Limits::new(
            window,
            cx,
            defaults.budget,
            defaults.max_workers,
            fstack_core::translate(locale, "form.budgetPh", None).into(),
            |this: &mut Settings, change, window, cx| this.apply(change, window, cx),
        )
    }

    pub fn edit_provider(&mut self, provider: Option<Provider>, window: &mut Window, cx: &mut Context<Self>) {
        let env = self.env.clone();
        let form = cx.new(|cx| ProviderForm::new(env, provider, window, cx));
        cx.subscribe(&form, |this, _, event: &ProviderEvent, cx| {
            if matches!(event, ProviderEvent::Saved) {
                this.reload_providers(cx);
            }
            this.provider_form = None;
            cx.notify();
        })
        .detach();
        self.provider_form = Some(form);
        cx.notify();
    }

    pub fn close_confirm(&mut self, cx: &mut Context<Self>) {
        self.confirm = None;
        cx.notify();
    }

    pub fn remove_provider(&mut self, id: &str, cx: &mut Context<Self>) {
        self.confirm = None;
        self.removal = None;
        if let Err(err) = backend::remove_provider(&self.env, id) {
            self.removal = Some(err);
            return cx.notify();
        }
        self.reload_providers(cx);
    }

    pub fn show(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = tab;
        cx.notify();
    }

    /// Reads the providers file again, after one was added, changed or removed.
    pub fn reload_providers(&mut self, cx: &mut Context<Self>) {
        self.providers = backend::providers(&self.env);
        // The workspace form's model lists come from the catalog, which now holds these models.
        crate::shell::reload_catalog(&self.env, cx);
        cx.notify();
    }

    /// A change to what new workspaces start with.
    fn apply(&mut self, change: Change, window: &mut Window, cx: &mut Context<Self>) {
        let now = prefs::get(cx).workspace.apply().permission;
        if change == Change::Permission(Permission::Full) && now != Permission::Full {
            self.full = Some(FullAccess::ask(window, cx, |this, yes, _, cx| {
                this.full = None;
                if yes {
                    prefs::update(cx, |p| p.workspace.permission = Some(Permission::Full));
                }
            }));
            return;
        }
        prefs::update(cx, |p| {
            let w = &mut p.workspace;
            match change {
                Change::Orchestrator(o) => w.orchestrator = Some(o),
                Change::Agents(a) => w.agents = Some(a),
                Change::Permission(x) => w.permission = Some(x),
                Change::Budget(n) => w.budget = Some(n),
                Change::MaxWorkers(n) => w.max_workers = Some(n),
                Change::Review(r) => w.review = Some(r),
            }
        });
    }

    /// A row of radio buttons drawn as one pill per option. Arrow keys move the choice, as they do in a browser's radio group.
    #[allow(clippy::too_many_arguments)]
    fn segmented<T: Copy + PartialEq + 'static>(
        ui: &Ui,
        name: &'static str,
        legend_text: SharedString,
        value: T,
        options: Vec<(T, SharedString)>,
        set: impl Fn(&mut prefs::Prefs, T) + Clone + 'static,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        let values: Vec<T> = options.iter().map(|(v, _)| *v).collect();
        let focuses: Vec<FocusHandle> = (0..values.len())
            .map(|i| {
                window
                    .use_keyed_state((SharedString::from(name), i), cx, |_, cx| cx.focus_handle())
                    .read(cx)
                    .clone()
            })
            .collect();
        let pills = options.into_iter().enumerate().map(|(i, (v, label))| {
            let (set, values, focuses) = (set.clone(), values.clone(), focuses.clone());
            pill(
                ui,
                SharedString::from(format!("{name}-{i}")),
                label,
                v == value,
                &focuses[i],
                window,
            )
            .on_click({
                let set = set.clone();
                move |_, _, cx| prefs::update(cx, |p| set(p, v))
            })
            .on_key_down(move |event, window, cx| {
                let by = match event.keystroke.key.as_str() {
                    "right" | "down" => 1,
                    "left" | "up" => values.len() - 1,
                    _ => return,
                };
                let next = (i + by) % values.len();
                prefs::update(cx, |p| set(p, values[next]));
                window.focus(&focuses[next], cx);
                cx.stop_propagation();
            })
        });
        div()
            .flex()
            .flex_col()
            .child(legend(ui, legend_text))
            .child(div().flex().flex_wrap().gap(ui.r(0.375)).children(pills))
    }

    fn general(&self, ui: &Ui, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = prefs::get(cx).clone();
        let tk = ui.tk;
        let toggle = |id: &'static str, on: bool, label_on: &str, label_off: &str, set: fn(&mut prefs::Prefs, bool)| {
            Button::new(id, ui)
                .variant(if on { Variant::Default } else { Variant::Outline })
                .size(BtnSize::Sm)
                .pill()
                .on_click(move |_, _, cx| prefs::update(cx, |p| set(p, !on)))
                .child(ui.t(if on { label_on } else { label_off }))
        };
        let language = Self::segmented(
            ui,
            "locale",
            ui.t("prefs.language"),
            p.locale,
            Locale::ALL.iter().map(|l| (*l, SharedString::from(l.name()))).collect(),
            |p, v| p.locale = v,
            window,
            cx,
        );
        let group = |legend_key: &str, hint_key: &str, button: Button| {
            div()
                .flex()
                .flex_col()
                .child(div().mb(ui.r(0.25)).text(ui, Size::Sm).medium().child(ui.t(legend_key)))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(ui.r(0.5))
                        .child(hint_relaxed(ui, ui.t(hint_key)))
                        .child(button),
                )
        };
        let _ = tk;
        vec![
            language.into_any_element(),
            group(
                "prefs.notify",
                "prefs.notifyHintApp",
                toggle("notify", p.notify, "prefs.notifyOn", "prefs.notifyOff", |p, v| {
                    p.notify = v
                }),
            )
            .into_any_element(),
            group(
                "prefs.updates",
                "prefs.updatesHintApp",
                toggle("updates", p.updates, "prefs.updatesOn", "prefs.updatesOff", |p, v| {
                    p.updates = v
                }),
            )
            .into_any_element(),
        ]
    }

    fn appearance(&self, ui: &Ui, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = prefs::get(cx).clone();
        vec![
            Self::segmented(
                ui,
                "theme",
                ui.t("prefs.theme"),
                p.theme,
                ThemePref::ALL.iter().map(|t| (*t, ui.t(t.key()))).collect(),
                |p, v| p.theme = v,
                window,
                cx,
            )
            .into_any_element(),
            Self::segmented(
                ui,
                "textSize",
                ui.t("prefs.textSize"),
                p.text_size,
                TextSize::ALL.iter().map(|s| (*s, ui.t(s.key()))).collect(),
                |p, v| p.text_size = v,
                window,
                cx,
            )
            .into_any_element(),
            div()
                .rounded(ui.radius(1.4))
                .bg(ui.tk.muted)
                .px(ui.r(1.))
                .py(ui.r(0.75))
                .text(ui, Size::Rem(0.9375))
                .line_height(relative(1.625))
                .child(ui.t("prefs.preview"))
                .into_any_element(),
        ]
    }

    fn workspace(&mut self, ui: &Ui, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if self.limits_locale != ui.locale {
            self.limits = Self::limits(ui.locale, window, cx);
            self.limits_locale = ui.locale;
        }
        let patch = prefs::get(cx).workspace.clone();
        let form = patch.apply();
        let this = cx.entity();
        let on: OnChange = Rc::new(move |change, window, cx| this.update(cx, |s, cx| s.apply(change, window, cx)));
        vec![
            div()
                .flex()
                .flex_col()
                .gap(ui.r(1.25))
                .child(hint_relaxed_sm(ui, ui.t("prefs.workspaceDesc")))
                .child(ai_choice(ui, &form, on.clone(), window, cx))
                .child(permission_choice(ui, form.permission, on.clone(), window, cx))
                .child(limit_fields(ui, &self.limits, form.review, on, window, cx))
                .child(
                    // `w-fit`: a flex row keeps the button as wide as its words, where a block would stretch it.
                    div().flex().child(
                        Button::new("reset-defaults", ui)
                            .variant(Variant::Outline)
                            .pill()
                            .disabled(patch.is_empty())
                            .on_click(cx.listener(|this, _, window, cx| this.reset(window, cx)))
                            .child(ui.t("prefs.reset")),
                    ),
                )
                .into_any_element(),
        ]
    }

    fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        prefs::update(cx, |p| p.workspace = Default::default());
        let blank = prefs::get(cx).workspace.apply();
        for (state, value) in [
            (&self.limits.budget, blank.budget),
            (&self.limits.max_workers, u64::from(blank.max_workers)),
        ] {
            state.update(cx, |s, cx| {
                s.set_value(if value == 0 { String::new() } else { value.to_string() }, window, cx)
            });
        }
    }

    fn nav(&self, ui: &Ui, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = ui.tk;
        let mut down = ui.steps();
        let line = ui.whole_line(Size::Sm);
        let tabs = Tab::ALL.map(|tab| {
            let (above, name, below, gap) = (down.next(0.5), down.next(1.25), down.next(0.5), down.next(0.125));
            let active = self.tab == tab;
            let shell = self.shell.clone();
            let tab_id = SharedString::from(format!("tab-{}", tab.name()));
            let (focus, keyed) = crate::ui::key_focus(tab_id.clone(), true, window, cx);
            div()
                .id(tab_id)
                .track_focus(&focus)
                .relative()
                .flex()
                .items_center()
                .gap(ui.r(0.625))
                .rounded(ui.radius(1.4))
                .px(ui.r(0.75))
                .pt(above)
                .pb(below + name - line)
                .mb(gap)
                .text(ui, Size::Sm)
                .line_height(line)
                .cursor_pointer()
                .text_color(if active { tk.foreground } else { tk.muted_foreground })
                .when(active, |d| {
                    d.bg(tk.background).medium().shadow(vec![
                        BoxShadow {
                            color: hsla(0., 0., 0., 0.1),
                            offset: point(px(0.), px(1.)),
                            blur_radius: px(3.),
                            spread_radius: px(0.),
                            inset: false,
                        },
                        BoxShadow {
                            color: hsla(0., 0., 0., 0.1),
                            offset: point(px(0.), px(1.)),
                            blur_radius: px(2.),
                            spread_radius: px(-1.),
                            inset: false,
                        },
                        ring_shadow(1., tk.border),
                    ])
                })
                .hover_if(!active, move |s| s.bg(tk.accent).text_color(tk.foreground))
                // Not a listener: the shell shows the tab here, which it cannot while this view is being updated.
                .on_click(move |_, _, cx| {
                    shell.update(cx, |shell, cx| shell.go(Route::Settings(tab), cx)).ok();
                })
                .children(keyed.then(|| crate::ui::ring_2(ui, ui.radius(1.4), 0.)))
                .child(icon(
                    tab.icon(),
                    ui.r(1.),
                    if active { tk.foreground } else { tk.muted_foreground },
                ))
                .child(ui.t(&format!("prefs.{}", tab.name())))
        });
        let (back_focus, back_keyed) = crate::ui::key_focus("settings-back", true, window, cx);
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(ui.r(15.))
            .h_full()
            .min_h_0()
            .border_r_1()
            .border_color(tk.border)
            .bg(tk.surface)
            .child(
                div()
                    .id("settings-back")
                    .track_focus(&back_focus)
                    .relative()
                    .flex()
                    .flex_none()
                    .h(ui.r(4.))
                    .items_center()
                    .gap(ui.r(0.5))
                    .px(ui.r(1.25))
                    .text(ui, Size::Sm)
                    .text_color(tk.muted_foreground)
                    .cursor_pointer()
                    .hover(move |s| s.text_color(tk.foreground))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.shell.update(cx, |shell, cx| shell.go(Route::Home, cx)).ok();
                    }))
                    .children(back_keyed.then(|| crate::ui::ring_2(ui, px(0.), 0.)))
                    .child(icon("arrow-left", ui.r(1.), tk.muted_foreground))
                    .child(ui.t("prefs.back")),
            )
            .child(
                div()
                    .px(ui.r(1.5))
                    .pb(ui.r(0.75))
                    .text_tight(ui, Size::Lg)
                    .child(ui.t("prefs.title")),
            )
            .child(div().flex().flex_col().px(ui.r(0.75)).children(tabs))
            .child(
                div()
                    .mt_auto()
                    .p(ui.r(1.5))
                    .text(ui, Size::Xs)
                    .text_color(tk.muted_foreground)
                    .child(ui.t("prefs.descApp")),
            )
    }
}

/// `text-sm leading-relaxed text-muted-foreground`.
fn hint_relaxed_sm(ui: &Ui, text: SharedString) -> Div {
    div()
        .text(ui, Size::Sm)
        .line_height(relative(1.625))
        .text_color(ui.tk.muted_foreground)
        .child(text)
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Ui::new(window, cx);
        let tab = self.tab;
        let body = match tab {
            Tab::General => self.general(&ui, window, cx),
            Tab::Appearance => self.appearance(&ui, window, cx),
            Tab::Workspace => self.workspace(&ui, window, cx),
            Tab::Providers => providers::list(&ui, self, cx),
        };
        let section = div()
            .mx_auto()
            .flex()
            .flex_col()
            .gap(ui.r(1.5))
            .max_w(ui.r(42.))
            .w_full()
            .px(ui.r(2.))
            .py(ui.r(2.5))
            .child(
                div()
                    .text_tight(&ui, Size::X2)
                    .child(ui.t(&format!("prefs.{}", tab.name()))),
            )
            .children(body);
        div()
            .relative()
            .flex()
            .size_full()
            .child(self.nav(&ui, window, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(ScrollY::new(&ui, "settings-main", section).fill()),
            )
            .children(self.provider_form.clone())
            .children(self.full.clone())
            .children(
                self.confirm
                    .clone()
                    .map(|p| providers::confirm_delete(&ui, &p, cx).into_any_element()),
            )
    }
}

#[cfg(test)]
mod tests {
    // Explicit, not `super::*`: that brings gpui's `test` attribute, which shadows the built-in.
    use super::{Change, Permission, Settings, Tab};
    use crate::backend::Env;
    use crate::fields::FullAnswer;
    use crate::prefs::{self, Prefs};
    use gpui_kit::{TestAppContext, WeakEntity};

    #[gpui_kit::test]
    fn new_workspaces_start_at_full_access_only_once_the_risk_is_taken(cx: &mut TestAppContext) {
        let data = tempfile::tempdir().unwrap();
        let env = Env::offline(data.path().to_path_buf(), data.path().join("home")).unwrap();
        cx.update(|cx| {
            crate::init(cx);
            prefs::init(Prefs::default(), None, cx);
        });
        let window =
            cx.add_window(|window, cx| Settings::new(WeakEntity::new_invalid(), env, Tab::Workspace, window, cx));
        for (yes, level) in [(false, None), (true, Some(Permission::Full))] {
            window
                .update(cx, |s, window, cx| {
                    s.apply(Change::Permission(Permission::Full), window, cx)
                })
                .unwrap();
            assert_eq!(cx.read(|cx| prefs::get(cx).workspace.permission), None);
            let ask = window
                .read_with(cx, |s, _| s.full.clone())
                .unwrap()
                .expect("the question is up");
            ask.update(cx, |_, cx| cx.emit(FullAnswer(yes)));
            cx.run_until_parked();
            assert_eq!(cx.read(|cx| prefs::get(cx).workspace.permission), level);
        }
    }

    #[gpui_kit::test]
    fn a_removal_that_fails_says_why_and_keeps_the_list(cx: &mut TestAppContext) {
        let data = tempfile::tempdir().unwrap();
        let env = Env::offline(data.path().to_path_buf(), data.path().join("home")).unwrap();
        cx.update(|cx| {
            crate::init(cx);
            prefs::init(Prefs::default(), None, cx);
        });
        let window =
            cx.add_window(|window, cx| Settings::new(WeakEntity::new_invalid(), env, Tab::Providers, window, cx));
        window
            .update(cx, |settings, _, cx| settings.remove_provider("no-such-provider", cx))
            .unwrap();
        window
            .read_with(cx, |settings, _| {
                assert!(settings.removal.is_some(), "the refusal is kept to be shown");
                assert!(settings.providers.is_ok(), "and the list stays");
            })
            .unwrap();
    }
}

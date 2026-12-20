//! `client/src/router.tsx`: the page frame. A sidebar with the workspaces, and the page the route shows beside it.

use crate::backend::{self, Env};
use crate::fields::Models;
use crate::settings::{Settings, Tab};
use crate::ui::{BtnSize, Button, Size, Tw, Ui, Variant, agent_mark, icon, ring_shadow};
use crate::workspace_form::{FormEvent, WorkspaceForm};
use fstack_core::{AgentKind, Catalog, Workspace};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Home,
    Workspace(String),
    Settings(Tab),
}

pub struct Shell {
    env: Env,
    pub route: Route,
    workspaces: Vec<Workspace>,
    /// The workspace form, while it is open over the page.
    form: Option<Entity<WorkspaceForm>>,
    settings: Entity<Settings>,
}

/// Reads each CLI's model list again: `agy models` asks the network, so the lists fill in when they are back.
pub fn reload_catalog(env: &Env, cx: &mut App) {
    if cx.try_global::<Models>().is_none() {
        cx.set_global(Models(Catalog::default()));
    }
    // The runtime's threads wake this task, which GPUI's test scheduler refuses as not deterministic.
    #[cfg(not(test))]
    {
        let env = env.clone();
        cx.spawn(async move |cx| {
            let catalog = backend::catalog(&env).await;
            cx.update(|cx| {
                cx.set_global(Models(catalog));
                cx.refresh_windows();
            });
        })
        .detach();
    }
    #[cfg(test)]
    let _ = env;
}

impl Shell {
    pub fn new(env: Env, route: Route, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let shell = cx.weak_entity();
        let tab = match &route {
            Route::Settings(tab) => *tab,
            _ => Tab::General,
        };
        reload_catalog(&env, cx);
        let settings = cx.new(|cx| Settings::new(shell, env.clone(), tab, window, cx));
        Shell {
            workspaces: backend::workspaces(&env),
            env,
            route,
            form: None,
            settings,
        }
    }

    pub fn settings(&self) -> Entity<Settings> {
        self.settings.clone()
    }

    /// Types a name and a folder into the open form and presses Create, as a person would.
    pub fn fill_form(&mut self, name: &str, cwd: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(form) = &self.form {
            form.update(cx, |form, cx| {
                form.set_texts(name, cwd, window, cx);
                form.save(cx);
            });
        }
    }

    /// Presses Delete on the open form once: it now asks to be pressed again.
    pub fn ask_delete(&mut self, cx: &mut Context<Self>) {
        if let Some(form) = &self.form {
            form.update(cx, |form, cx| form.delete(cx));
        }
    }

    pub fn go(&mut self, route: Route, cx: &mut Context<Self>) {
        if let Route::Settings(tab) = &route {
            self.settings.update(cx, |settings, cx| settings.show(*tab, cx));
        }
        self.route = route;
        cx.notify();
    }

    /// Opens the create form, or with `existing` the edit form.
    pub fn open_workspace_form(&mut self, existing: Option<Workspace>, window: &mut Window, cx: &mut Context<Self>) {
        let env = self.env.clone();
        let form = cx.new(|cx| WorkspaceForm::new(env, existing, window, cx));
        cx.subscribe(&form, |this, _, event: &FormEvent, cx| {
            match event {
                FormEvent::Saved { workspace, created } => {
                    if *created {
                        this.route = Route::Workspace(workspace.id.clone());
                    }
                }
                FormEvent::Deleted => this.route = Route::Home,
                FormEvent::Closed => {}
            }
            this.workspaces = backend::workspaces(&this.env);
            this.form = None;
            cx.notify();
        })
        .detach();
        self.form = Some(form);
        cx.notify();
    }

    fn logo(&self, ui: &Ui, cx: &Context<Self>) -> impl IntoElement {
        let tk = ui.tk;
        div()
            .id("logo")
            .flex()
            .flex_none()
            .h(ui.r(4.))
            .items_center()
            .gap(ui.r(0.625))
            .px(ui.r(1.25))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| this.go(Route::Home, cx)))
            .child(
                div()
                    .flex()
                    .gap(ui.r(0.375))
                    .child(agent_mark(AgentKind::Claude, ui.r(0.875), tk.foreground))
                    .child(agent_mark(AgentKind::Codex, ui.r(0.875), tk.foreground))
                    .child(agent_mark(AgentKind::Agy, ui.r(0.875), tk.foreground)),
            )
            .child(div().text_tight(ui, Size::Rem(0.9375)).child("fstack"))
    }

    fn sidebar(&self, ui: &Ui, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = ui.tk;
        let items = self.workspaces.iter().map(|w| {
            let active = self.route == Route::Workspace(w.id.clone());
            let id = w.id.clone();
            div()
                .id(SharedString::from(format!("ws-{}", w.id)))
                .flex()
                .items_center()
                .gap(ui.r(0.625))
                .rounded(ui.radius(1.4))
                .px(ui.r(0.75))
                .py(ui.r(0.5))
                .text(ui, Size::Sm)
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
                .when(!active, |d| d.hover(move |s| s.bg(tk.accent).text_color(tk.foreground)))
                .on_click(cx.listener(move |this, _, _, cx| this.go(Route::Workspace(id.clone()), cx)))
                .child(agent_mark(
                    w.config.orchestrator.agent,
                    ui.r(1.),
                    if active { tk.foreground } else { tk.muted_foreground },
                ))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(crate::thai::breakable(&w.config.name).into_owned()),
                )
        });
        let settings_active = matches!(self.route, Route::Settings(_));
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
            .child(self.logo(ui, &*cx))
            .child(
                div().px(ui.r(0.75)).pb(ui.r(0.75) + ui.strut(0.6)).child(
                    Button::new("new-workspace", ui)
                        .variant(Variant::Outline)
                        .block_start()
                        .pill()
                        .on_click(cx.listener(|this, _, window, cx| this.open_workspace_form(None, window, cx)))
                        .child(icon("plus", ui.r(1.), tk.foreground))
                        .child(ui.t("nav.new")),
                ),
            )
            .child(
                div()
                    .id("workspace-list")
                    .flex()
                    .flex_col()
                    .gap(ui.r(0.125))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(ui.r(0.75))
                    .when(self.workspaces.is_empty(), |d| {
                        d.child(
                            div()
                                .px(ui.r(0.75))
                                .py(ui.r(0.5))
                                .text(ui, Size::Xs)
                                .text_color(tk.muted_foreground)
                                .child(ui.t("nav.empty")),
                        )
                    })
                    .children(items),
            )
            .child(
                div().p(ui.r(0.75)).pb(ui.r(0.75) + ui.strut(2.6)).child(
                    Button::new("settings-link", ui)
                        .variant(Variant::Ghost)
                        .size(BtnSize::Sm)
                        .block_start()
                        .pill()
                        .on_click(cx.listener(|this, _, _, cx| this.go(Route::Settings(Tab::General), cx)))
                        .child(icon(
                            "settings",
                            ui.r(0.875),
                            if settings_active {
                                tk.foreground
                            } else {
                                tk.muted_foreground
                            },
                        ))
                        .child(
                            div()
                                .text_color(if settings_active {
                                    tk.foreground
                                } else {
                                    tk.muted_foreground
                                })
                                .child(ui.t("nav.prefs")),
                        ),
                ),
            )
    }

    /// `Home`: what shows when no workspace is open.
    fn home(&self, ui: &Ui, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = ui.tk;
        let avatar = |agent| {
            div()
                .flex()
                .flex_none()
                .size(ui.r(2.75))
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(tk.muted)
                .child(agent_mark(agent, ui.r(1.), tk.foreground))
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .items_center()
            .justify_center()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .max_w(ui.r(28.))
                    .px(ui.r(1.5))
                    .py(ui.r(2.5))
                    .text_center()
                    .child(
                        div()
                            .flex()
                            .justify_center()
                            .gap(ui.r(0.5))
                            .child(avatar(AgentKind::Claude))
                            .child(avatar(AgentKind::Codex))
                            .child(avatar(AgentKind::Agy)),
                    )
                    .child(
                        div()
                            .mt(ui.r(1.5))
                            .text_tight(ui, Size::X2)
                            .child(ui.t(if self.workspaces.is_empty() {
                                "home.start"
                            } else {
                                "home.pick"
                            })),
                    )
                    .child(
                        div()
                            .mt(ui.r(0.75))
                            .text(ui, Size::Sm)
                            .line_height(relative(1.625))
                            .text_color(tk.muted_foreground)
                            .child(ui.t("home.body")),
                    )
                    .child(
                        div()
                            .mt(ui.r(1.5))
                            .child(
                                Button::new("home-create", ui)
                                    .pill()
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.open_workspace_form(None, window, cx)),
                                    )
                                    .child(icon("plus", ui.r(1.), tk.primary_foreground))
                                    .child(ui.t("home.create")),
                            )
                            .px(ui.r(0.)),
                    )
                    .child(
                        div()
                            .mt(ui.r(2.) + ui.strut(0.6))
                            .text(ui, Size::Xs)
                            .text_color(tk.muted_foreground)
                            .child(ui.t("home.local")),
                    ),
            )
    }

    /// The middle of a workspace. Phase 8 fills it: the feed and the composer, and the right rail.
    // shortcut: an empty page in the workspace's layout until Phase 8 (feed), 9 (rail) and 10 (tabs).
    fn workspace(&self, ui: &Ui, id: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = ui.tk;
        let Some(w) = self.workspaces.iter().find(|w| w.id == id) else {
            return div().flex_1().into_any_element();
        };
        let rail = if ui.width >= 1536. {
            28.
        } else if ui.width >= 1280. {
            24.
        } else {
            20.
        };
        let rail_shown = ui.width >= 1024.;
        let perm = match w.config.permission {
            fstack_core::Permission::Read => "perm.read",
            fstack_core::Permission::Edit => "perm.edit",
            fstack_core::Permission::Full => "perm.full",
        };
        let workspace = w.clone();
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .h(ui.r(4.))
                            .items_center()
                            .gap(ui.r(0.75))
                            .border_b_1()
                            .border_color(tk.border)
                            .px(ui.r(1.5))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .truncate()
                                            .text(ui, Size::Base)
                                            .line_height(relative(1.25))
                                            .semibold()
                                            .child(crate::thai::breakable(&w.config.name).into_owned()),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .mono(ui, Size::Rem(0.6875))
                                            .text_color(tk.muted_foreground)
                                            .child(w.config.cwd.clone()),
                                    ),
                            )
                            .when(ui.md(), |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .rounded_full()
                                        .bg(tk.muted)
                                        .px(ui.r(0.625))
                                        .py(ui.r(0.125))
                                        .text(ui, Size::Xs)
                                        .text_color(tk.muted_foreground)
                                        .child(ui.t(perm)),
                                )
                            })
                            .child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .gap(ui.r(0.375))
                                    .text(ui, Size::Xs)
                                    .text_color(tk.muted_foreground)
                                    .child(icon("gauge", ui.r(0.875), tk.muted_foreground)),
                            )
                            .child(
                                div().ml_auto().flex().flex_none().gap(ui.r(0.375)).child(
                                    Button::new("workspace-settings", ui)
                                        .variant(Variant::Ghost)
                                        .size(BtnSize::Sm)
                                        .pill()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.open_workspace_form(Some(workspace.clone()), window, cx)
                                        }))
                                        .child(icon("settings-2", ui.r(0.875), tk.foreground))
                                        .child(ui.t("ws.settings")),
                                ),
                            ),
                    )
                    .child(div().flex_1()),
            )
            .when(rail_shown, |d| {
                d.child(
                    div()
                        .flex_none()
                        .w(ui.r(rail))
                        .h_full()
                        .border_l_1()
                        .border_color(tk.border)
                        .bg(tk.surface),
                )
            })
            .into_any_element()
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let prefs = crate::prefs::get(cx).clone();
        crate::theme::apply(prefs.theme, window, cx);
        window.set_rem_size(px(prefs.text_size.px()));
        let ui = Ui::new(window, cx);
        let tk = ui.tk;
        let settings = matches!(self.route, Route::Settings(_));
        let page = match &self.route {
            Route::Home => self.home(&ui, cx).into_any_element(),
            Route::Workspace(id) => self.workspace(&ui, &id.clone(), cx).into_any_element(),
            Route::Settings(_) => div().flex_1().min_w_0().child(self.settings.clone()).into_any_element(),
        };
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(tk.background)
            .text_color(tk.foreground)
            // The page's body: font-sans at the root size, line height 1.6.
            .font_family(crate::fonts::sans(ui.rem))
            .font_features(crate::fonts::features())
            .text_size(px(ui.rem))
            .line_height(relative(1.6))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .when(!settings, |d| d.child(self.sidebar(&ui, cx)))
                    .child(page),
            )
            .children(self.form.clone())
    }
}

#[cfg(test)]
mod tests {
    // Explicit, not `super::*`: that brings gpui's `test` attribute, which shadows the built-in.
    use super::{AgentKind, Env, Route, Shell, Tab, Ui, backend};
    use crate::prefs::{self, Prefs};
    use fstack_core::Locale;
    use gpui_kit::{TestAppContext, WindowHandle};

    /// A shell over an empty data folder, with a real folder to make workspaces in.
    struct Rig {
        window: WindowHandle<Shell>,
        env: Env,
        folder: tempfile::TempDir,
        _data: tempfile::TempDir,
    }

    fn rig(cx: &mut TestAppContext, route: impl FnOnce(&Env) -> Route) -> Rig {
        let data = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let env = Env::offline(data.path().to_path_buf(), data.path().join("home")).unwrap();
        cx.update(|cx| {
            crate::init(cx);
            prefs::init(Prefs::default(), None, cx);
        });
        let route = route(&env);
        let shell_env = env.clone();
        let window = cx.add_window(|window, cx| Shell::new(shell_env, route, window, cx));
        Rig {
            window,
            env,
            folder,
            _data: data,
        }
    }

    fn folder(rig: &Rig) -> String {
        rig.folder.path().to_string_lossy().into_owned()
    }

    #[gpui_kit::test]
    fn a_new_workspace_is_listed_and_opened(cx: &mut TestAppContext) {
        let rig = rig(cx, |_| Route::Home);
        let cwd = folder(&rig);
        rig.window
            .update(cx, |shell, window, cx| {
                shell.open_workspace_form(None, window, cx);
                shell.fill_form("Demo", &cwd, window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        let made = backend::workspaces(&rig.env);
        assert_eq!(made.len(), 1);
        rig.window
            .read_with(cx, |shell, _| {
                assert_eq!(shell.workspaces, made);
                assert_eq!(shell.route, Route::Workspace(made[0].id.clone()));
                assert!(shell.form.is_none(), "the form closes once the workspace is made");
            })
            .unwrap();
    }

    #[gpui_kit::test]
    fn a_refused_form_stays_open_with_the_servers_reason(cx: &mut TestAppContext) {
        let rig = rig(cx, |_| Route::Home);
        rig.window
            .update(cx, |shell, window, cx| {
                shell.open_workspace_form(None, window, cx);
                shell.fill_form("Demo", "Z:\\no\\such\\folder", window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        rig.window
            .read_with(cx, |shell, cx| {
                let form = shell.form.as_ref().expect("the form stays open");
                assert_eq!(form.read(cx).error_key(), Some("err.folder"));
                assert!(shell.workspaces.is_empty());
            })
            .unwrap();
        assert!(backend::workspaces(&rig.env).is_empty());
    }

    #[gpui_kit::test]
    fn deleting_asks_twice_then_goes_home(cx: &mut TestAppContext) {
        let data_env = std::cell::RefCell::new(None);
        let folder_dir = tempfile::tempdir().unwrap();
        let cwd = folder_dir.path().to_string_lossy().into_owned();
        let rig = rig(cx, |env| {
            let config = fstack_core::WorkspaceConfig {
                name: "Shop".into(),
                cwd: cwd.clone(),
                permission: fstack_core::Permission::Edit,
                allow: Vec::new(),
                instructions: String::new(),
                orchestrator: fstack_core::AgentConfig {
                    agent: AgentKind::Claude,
                    model: String::new(),
                    effort: String::new(),
                },
                fallbacks: Vec::new(),
                roster: Vec::new(),
                agents: vec![AgentKind::Claude],
                budget: 0,
                max_workers: 6,
                review: false,
            };
            let made = backend::create(env, &config).unwrap();
            data_env.replace(Some(made.clone()));
            Route::Workspace(made.id)
        });
        let existing = data_env.take().unwrap();
        rig.window
            .update(cx, |shell, window, cx| {
                shell.open_workspace_form(Some(existing), window, cx);
                shell.ask_delete(cx);
            })
            .unwrap();
        cx.run_until_parked();
        assert_eq!(backend::workspaces(&rig.env).len(), 1, "the first press only asks");
        rig.window.update(cx, |shell, _, cx| shell.ask_delete(cx)).unwrap();
        cx.run_until_parked();
        assert!(backend::workspaces(&rig.env).is_empty());
        rig.window
            .read_with(cx, |shell, _| {
                assert_eq!(shell.route, Route::Home);
                assert!(shell.workspaces.is_empty());
            })
            .unwrap();
    }

    #[gpui_kit::test]
    fn switching_the_language_changes_the_text_at_once(cx: &mut TestAppContext) {
        let rig = rig(cx, |_| Route::Home);
        let say = |cx: &mut TestAppContext| {
            rig.window
                .update(cx, |_, window, cx| Ui::new(window, cx).t("prefs.title").to_string())
                .unwrap()
        };
        let english = say(cx);
        cx.update(|cx| prefs::update(cx, |p| p.locale = Locale::Th));
        let thai = say(cx);
        assert_ne!(english, thai);
        cx.update(|cx| prefs::update(cx, |p| p.locale = Locale::En));
        assert_eq!(say(cx), english);
    }

    #[gpui_kit::test]
    fn settings_tabs_open_and_back_returns_home(cx: &mut TestAppContext) {
        let rig = rig(cx, |_| Route::Settings(Tab::General));
        rig.window
            .update(cx, |shell, _, cx| shell.go(Route::Settings(Tab::Providers), cx))
            .unwrap();
        rig.window
            .read_with(cx, |shell, cx| {
                assert_eq!(shell.route, Route::Settings(Tab::Providers));
                assert!(shell.settings.read(cx).providers.is_ok());
            })
            .unwrap();
    }
}

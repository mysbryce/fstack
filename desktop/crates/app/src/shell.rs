//! `client/src/router.tsx`: the page frame. A sidebar with the workspaces, and the page the route shows beside it.

use crate::backend::{self, Env};
use crate::fields::Models;
use crate::settings::{Settings, Tab};
use crate::tabs::{Mount, Tab as PageTab, TabStrip, Tabs, TabsEvent};
use crate::ui::{
    BtnSize, Button, Dialog, HoverIf, Size, Tw, Ui, Variant, agent_mark, dialog_footer, dialog_header, icon,
    ring_shadow, title_bar,
};
use crate::update::{Ready, UpdateNotice};
use crate::workspace::{Composer, Rail, RailEvent, WorkspaceEvent, WorkspacePage, window_title};
use crate::workspace_form::{FormEvent, WorkspaceForm};
use fstack_core::{AgentKind, Catalog, Workspace, translate};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashMap;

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
    /// The open workspace's page, with the id it was made for.
    page: Option<(String, Entity<WorkspacePage>)>,
    /// Each workspace's message box, with what was typed and attached and not sent, which outlives a page.
    composers: HashMap<String, Entity<Composer>>,
    /// The open tabs of every workspace and the edits not saved in them, which outlive a page.
    tabs: Entity<Tabs>,
    /// The file or graph view that sits in `page`.
    mounted: Option<Entity<Mount>>,
    /// The open tabs, in the title bar.
    strip: Entity<TabStrip>,
    /// The title and the unseen count the window was last given.
    chrome: (String, usize),
    /// The bar that says a newer release is out, over every page.
    update: Entity<UpdateNotice>,
    /// While the window is asked to close with edits not saved: what holds the focus of the question that stops it.
    leaving: bool,
    /// Tells the open workspace's rail that a file was saved, and which one is on show.
    saves: Option<Subscription>,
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
        let update = cx.new(|_| UpdateNotice::new(env.clone()));
        // The new program starts once this window has closed, whenever that is: edits not saved are asked about first.
        cx.subscribe_in(&update, window, |this, update, _: &Ready, window, cx| {
            if this.may_close(cx) {
                window.remove_window();
            } else {
                update.update(cx, |notice, cx| notice.wait(window, cx));
            }
        })
        .detach();
        let settings = cx.new(|cx| Settings::new(shell, env.clone(), tab, window, cx));
        let tabs = cx.new(|cx| {
            let mut tabs = Tabs::new(crate::prefs::data(cx));
            // The page opens the workspace's own tab for a route to it.
            if let Route::Workspace(id) = &route {
                tabs.go(PageTab::workspace(id), None, cx);
            }
            tabs
        });
        // The tab on show is the page's route.
        cx.subscribe(&tabs, |this, _, event: &TabsEvent, cx| match event {
            TabsEvent::Go(tab) => this.go(Route::Workspace(tab.ws.clone()), cx),
            TabsEvent::Home => this.go(Route::Home, cx),
            TabsEvent::Saved(_) => {}
        })
        .detach();
        let strip = cx.new(|cx| TabStrip::new(env.clone(), tabs.clone(), cx));
        // Its question is drawn over the page.
        cx.observe(&strip, |_, _, cx| cx.notify()).detach();
        Shell {
            workspaces: backend::workspaces(&env),
            env,
            route,
            form: None,
            settings,
            page: None,
            composers: HashMap::new(),
            tabs,
            mounted: None,
            strip,
            chrome: Default::default(),
            update,
            leaving: false,
            saves: None,
        }
    }

    /// `beforeunload` of tabs.ts: closing the window with edits not saved asks first. True when the window may close now.
    pub fn may_close(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.tabs.read(cx).has_drafts() {
            return true;
        }
        self.leaving = true;
        cx.notify();
        false
    }

    /// Has the window ask `shell` before it closes, as the browser does for a page with edits not saved.
    pub fn ask_before_closing(shell: &Entity<Shell>, window: &mut Window, cx: &mut App) {
        let shell = shell.downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            shell.update(cx, |shell, cx| shell.may_close(cx)).unwrap_or(true)
        });
    }

    /// The question over the page: lose the edits and close, or go back to them. Escape goes back.
    fn leave_dialog(&self, ui: &Ui, cx: &mut Context<Self>) -> Dialog {
        let this = cx.entity();
        let stay = move |_: &mut Window, cx: &mut App| {
            this.update(cx, |this, cx| {
                this.leaving = false;
                cx.notify();
            })
        };
        Dialog::new(ui, "leave", stay)
            .child(dialog_header(ui, ui.t("tabs.quit"), ui.t("tabs.unsavedQuit"), None))
            .child(
                dialog_footer(ui)
                    .justify_end()
                    .child(
                        Button::new("leave-stay", ui)
                            .variant(Variant::Outline)
                            .pill()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.leaving = false;
                                cx.notify();
                            }))
                            .child(ui.t("common.cancel")),
                    )
                    .child(
                        Button::new("leave-go", ui)
                            .pill()
                            // Closing the window asks again; removing it does not.
                            .on_click(|_, window, _| window.remove_window())
                            .child(ui.t("tabs.closeAnyway")),
                    ),
            )
    }

    pub fn tabs(&self) -> Entity<Tabs> {
        self.tabs.clone()
    }

    /// The view of the tab on show, while a workspace's page is.
    pub fn body(&self, cx: &App) -> Option<Entity<crate::tabs::TabBody>> {
        self.mounted.as_ref().map(|mount| mount.read(cx).body().clone())
    }

    /// Shows a workspace's own tab, as the sidebar and a new workspace do.
    fn open(&mut self, id: &str, cx: &mut Context<Self>) {
        self.tabs
            .update(cx, |tabs, cx| tabs.go(PageTab::workspace(id), None, cx));
        self.go(Route::Workspace(id.to_owned()), cx);
    }

    /// Begins asking for newer releases: when the window opens, and once a day after that.
    pub fn watch_updates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.update.update(cx, |notice, cx| notice.watch(window, cx));
    }

    pub fn update_notice(&self) -> Entity<UpdateNotice> {
        self.update.clone()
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

    /// Puts the open create dialog on one of its steps, for a snapshot.
    pub fn form_step(&mut self, step: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(form) = &self.form {
            form.update(cx, |form, cx| form.script(step, window, cx));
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
        if route == Route::Home {
            self.tabs.update(cx, |tabs, cx| tabs.show_home(cx));
        }
        self.route = route;
        cx.notify();
    }

    /// Puts the open workspace's page in a state the snapshot tool photographs: see `WorkspacePage::script`.
    pub fn script(&mut self, step: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(page) = self.page(window, cx) {
            page.update(cx, |page, cx| page.script(step, window, cx));
        }
    }

    /// Opens the create form, or with `existing` the edit form.
    pub fn open_workspace_form(&mut self, existing: Option<Workspace>, window: &mut Window, cx: &mut Context<Self>) {
        let env = self.env.clone();
        let id = existing.as_ref().map(|w| w.id.clone()).unwrap_or_default();
        let form = cx.new(|cx| WorkspaceForm::new(env, existing, window, cx));
        cx.subscribe(&form, move |this, _, event: &FormEvent, cx| {
            match event {
                FormEvent::Saved { workspace, created } => {
                    if *created {
                        this.open(&workspace.id, cx);
                    }
                }
                FormEvent::Deleted => {
                    this.composers.remove(&id);
                    this.route = Route::Home;
                    this.tabs.update(cx, |tabs, cx| {
                        tabs.forget(&id, cx);
                        tabs.show_home(cx);
                    });
                }
                FormEvent::Closed => {}
            }
            this.workspaces = backend::workspaces(&this.env);
            this.strip.update(cx, |strip, cx| strip.reload(cx));
            this.form = None;
            cx.notify();
        })
        .detach();
        self.form = Some(form);
        cx.notify();
    }

    fn logo(&self, ui: &Ui, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = ui.tk;
        let (focus, keyed) = crate::ui::key_focus("logo", true, window, cx);
        let mut across = ui.steps();
        let pad = across.next(1.25);
        let marks = [AgentKind::Claude, AgentKind::Codex, AgentKind::Agy].map(|agent| {
            let size = across.next(0.875);
            let gap = across.next(if agent == AgentKind::Agy { 0.625 } else { 0.375 });
            agent_mark(agent, size, tk.foreground).mr(gap)
        });
        div()
            .id("logo")
            .track_focus(&focus)
            .relative()
            .flex()
            .flex_none()
            // As wide as the sidebar under it.
            .w(ui.r(15.))
            .h_full()
            .items_center()
            .px(pad)
            .border_r_1()
            .border_color(tk.border)
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| this.go(Route::Home, cx)))
            .children(keyed.then(|| crate::ui::ring_2(ui, px(0.), 0.)))
            .child(div().flex().children(marks))
            .child(div().text_tight(ui, Size::Rem(0.9375)).child("fstack"))
    }

    fn sidebar(&self, ui: &Ui, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = ui.tk;
        let mut across = ui.steps();
        let list_pad = across.next(0.75);
        let (pad, mark, gap) = (across.next(0.75), across.next(1.), across.next(0.625));
        let mut down = ui.steps();
        down.next(3.5);
        let items = self
            .workspaces
            .iter()
            .map(|w| {
                let (above, line, below) = (down.next(0.5), down.next(1.25), down.next(0.5));
                let between = down.next(0.125);
                let active = self.route == Route::Workspace(w.id.clone());
                let id = w.id.clone();
                let item_id = SharedString::from(format!("ws-{}", w.id));
                let (focus, keyed) = crate::ui::key_focus(item_id.clone(), true, window, cx);
                div()
                    .id(item_id)
                    .track_focus(&focus)
                    .relative()
                    .flex()
                    .items_center()
                    .gap(gap)
                    .rounded(ui.radius(1.4))
                    .px(pad)
                    .pt(above)
                    .pb(below)
                    .mb(between)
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
                    .hover_if(!active, move |s| s.bg(tk.accent).text_color(tk.foreground))
                    .on_click(cx.listener(move |this, _, _, cx| this.open(&id, cx)))
                    .children(keyed.then(|| crate::ui::ring_2(ui, ui.radius(1.4), 0.)))
                    .child(agent_mark(
                        w.config.orchestrator.agent,
                        mark,
                        if active { tk.foreground } else { tk.muted_foreground },
                    ))
                    .child(
                        div()
                            .h(line)
                            .line_height(ui.whole_line(Size::Sm))
                            .min_w_0()
                            .truncate()
                            .child(crate::thai::breakable(&w.config.name).into_owned()),
                    )
            })
            .collect::<Vec<_>>();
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
            .child(
                div()
                    .px(ui.r(0.75))
                    .pt(ui.r(0.75))
                    .pb(ui.r(0.75) + ui.strut(0.6))
                    .child(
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
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(list_pad)
                    .when(self.workspaces.is_empty() && self.env.runtime.unread.is_empty(), |d| {
                        d.child(
                            div()
                                .px(ui.r(0.75))
                                .py(ui.r(0.5))
                                .text(ui, Size::Xs)
                                .text_color(tk.muted_foreground)
                                .child(ui.t("nav.empty")),
                        )
                    })
                    .children(items)
                    .children(self.env.runtime.unread.iter().map(|err| {
                        let text = ui.tp("nav.unread", &[("message", err.as_str().into())]);
                        div()
                            .px(ui.r(0.75))
                            .py(ui.r(0.5))
                            .text(ui, Size::Xs)
                            .text_color(tk.bad)
                            .child(crate::thai::breakable(&text).into_owned())
                    })),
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
        div().flex().flex_col().flex_1().min_w_0().min_h_0().child(
            div()
                .flex()
                .flex_col()
                .flex_1()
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
                        .child(div().mt(ui.r(1.5)).text_tight(ui, Size::X2).child(ui.t(
                            if self.workspaces.is_empty() {
                                "home.start"
                            } else {
                                "home.pick"
                            },
                        )))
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
                                            cx.listener(|this, _, window, cx| {
                                                this.open_workspace_form(None, window, cx)
                                            }),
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
                ),
        )
    }

    /// The page of the workspace the route shows, made when the route first reaches it and dropped when it leaves, so each
    /// visit starts from a fresh stream. The message box is the one of the last visit, with what was not sent.
    /// A file or the graph opened from the rail is a tab, and the file on show lights its row in the Files tab.
    fn wire_rail(&mut self, rail: &Entity<Rail>, ws: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (tabs, id) = (self.tabs.clone(), ws.to_owned());
        cx.subscribe(rail, move |_, _, event: &RailEvent, cx| {
            let tab = match event {
                RailEvent::OpenFile(path) => PageTab::file(&id, path),
                RailEvent::OpenGraph => PageTab::graph(&id),
                RailEvent::ShowWorkspace => PageTab::workspace(&id),
            };
            tabs.update(cx, |tabs, cx| tabs.go(tab, None, cx));
        })
        .detach();
        // A save in this workspace is news to its rail; the old rail's listener goes with the last page.
        let (watched, id) = (rail.downgrade(), ws.to_owned());
        let saves = cx.subscribe_in(&self.tabs, window, move |_, _, event: &TabsEvent, window, cx| {
            if matches!(event, TabsEvent::Saved(saved) if *saved == id) {
                watched.update(cx, |rail, cx| rail.file_saved(window, cx)).ok();
            }
        });
        let rail = rail.downgrade();
        let viewing = move |tabs: &Entity<Tabs>, cx: &mut App| {
            let file = tabs.read(cx).active().and_then(|tab| tab.file.clone());
            rail.update(cx, |rail, cx| rail.set_viewing(file, cx)).ok();
        };
        viewing(&self.tabs, cx);
        let shown = cx.observe(&self.tabs, move |_, tabs, cx| viewing(&tabs, cx));
        self.saves = Some(Subscription::join(saves, shown));
    }

    fn page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<WorkspacePage>> {
        let Route::Workspace(id) = &self.route else {
            self.page = None;
            self.mounted = None;
            return None;
        };
        if self.page.as_ref().is_none_or(|(open, _)| open != id) {
            if !self.workspaces.iter().any(|w| &w.id == id) {
                self.page = None;
                self.mounted = None;
                return None;
            }
            let (shell, env, id) = (cx.weak_entity(), self.env.clone(), id.clone());
            let composer = self
                .composers
                .entry(id.clone())
                .or_insert_with(|| cx.new(|cx| Composer::new(env.clone(), id.clone(), window, cx)))
                .clone();
            let page = cx.new(|cx| WorkspacePage::with_composer(shell, env.clone(), id.clone(), composer, window, cx));
            // Its count and name are the window's title, also while the window is away and nothing is drawn.
            cx.subscribe_in(&page, window, |this, _, _: &WorkspaceEvent, window, cx| {
                this.chrome(window, cx)
            })
            .detach();
            let rail = crate::workspace::mount_rail(&page, env.clone(), window, cx);
            self.wire_rail(&rail, &id, window, cx);
            let (tabs, mounting) = (self.tabs.clone(), page.clone());
            self.mounted = Some(cx.new(|cx| Mount::new(mounting, tabs, env, window, cx)));
            self.page = Some((id, page));
        }
        self.page.as_ref().map(|(_, page)| page.clone())
    }
}

impl Shell {
    /// `useTitle`: the window's title and its taskbar button count what the open workspace needs from the user.
    fn chrome(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (name, unseen) = match (&self.route, &self.page) {
            (Route::Workspace(_), Some((_, page))) => {
                let page = page.read(cx);
                (page.state().map(|s| s.workspace.config.name.clone()), page.unseen())
            }
            (Route::Settings(_), _) => (Some(translate(crate::prefs::get(cx).locale, "prefs.title", None)), 0),
            _ => (None, 0),
        };
        let title = window_title(name.as_deref(), unseen);
        if self.chrome != (title.clone(), unseen) {
            window.set_window_title(&title);
            if self.chrome.1 != unseen {
                crate::taskbar::set_unseen(window, unseen);
            }
            self.chrome = (title, unseen);
        }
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
        let workspace = self.page(window, cx);
        self.chrome(window, cx);
        let page = match &self.route {
            Route::Home => self.home(&ui, cx).into_any_element(),
            Route::Workspace(_) => match &workspace {
                Some(page) => div().flex().flex_1().min_w_0().child(page.clone()).into_any_element(),
                None => div().flex_1().into_any_element(),
            },
            Route::Settings(_) => div().flex_1().min_w_0().child(self.settings.clone()).into_any_element(),
        };
        // Settings has a sidebar of its own, and no page a tab could be of.
        let lead = [
            Some(self.logo(&ui, window, cx).into_any_element()),
            (!settings).then(|| self.strip.clone().into_any_element()),
        ];
        let bar = title_bar(&ui, lead.into_iter().flatten(), window);
        let page = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            // Above the sidebar and the page, and above Settings too.
            .child(self.update.clone())
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .when(!settings, |d| d.child(self.sidebar(&ui, window, cx)))
                    .child(page),
            )
            .children(workspace.iter().flat_map(|page| page.read(cx).overlays()))
            .children(self.update.read(cx).overlays())
            .children(self.form.clone())
            .children(self.strip.update(cx, |strip, cx| strip.dialog(&ui, cx)))
            .children(self.leaving.then(|| self.leave_dialog(&ui, cx)));
        div()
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
            .child(bar)
            .child(page)
    }
}

#[cfg(test)]
mod tests {
    // Explicit, not `super::*`: that brings gpui's `test` attribute, which shadows the built-in.
    use super::{AgentKind, Env, PageTab, Route, Shell, Tab, Ui, backend};
    use crate::prefs::{self, Prefs};
    use crate::tabs::{BodyEvent, Draft, TabsEvent};
    use crate::testing::Lab;
    use crate::update::Ready;
    use crate::workspace::RailEvent;
    use fstack_core::Locale;
    use gpui_kit::{
        AppContext as _, Modifiers, MouseButton, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext,
        WindowHandle, point, px,
    };
    use serde_json::json;
    use std::ops::Deref;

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

    /// A workspace of one Claude over `cwd`.
    fn config(cwd: &str) -> fstack_core::WorkspaceConfig {
        fstack_core::WorkspaceConfig {
            name: "Shop".into(),
            cwd: cwd.to_owned(),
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
    fn the_home_page_has_no_tab_on_show_but_keeps_the_open_ones(cx: &mut TestAppContext) {
        let folder_dir = tempfile::tempdir().unwrap();
        let cwd = folder_dir.path().to_string_lossy().into_owned();
        let made = std::cell::RefCell::new(None);
        let rig = rig(cx, |env| {
            let workspace = backend::create(env, &config(&cwd)).unwrap();
            made.replace(Some(workspace.id.clone()));
            Route::Workspace(workspace.id)
        });
        let id = made.take().unwrap();
        rig.window
            .update(cx, |shell, _, cx| {
                shell
                    .tabs()
                    .update(cx, |tabs, cx| tabs.go(PageTab::file(&id, "src/a.rs"), None, cx));
                shell.go(Route::Home, cx);
            })
            .unwrap();
        cx.run_until_parked();
        rig.window
            .read_with(cx, |shell, cx| {
                let tabs = shell.tabs().read(cx);
                assert_eq!(tabs.active(), None, "a route without a tab shows none");
                assert_eq!(
                    tabs.shown(&shell.workspaces).len(),
                    2,
                    "and the workspace and file tabs stay open"
                );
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
        std::fs::write(folder_dir.path().join("keep.txt"), "mine\n").unwrap();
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
        let saved = fstack_core::workspace_file(rig._data.path(), &existing.id);
        rig.window
            .update(cx, |shell, window, cx| {
                shell.open_workspace_form(Some(existing), window, cx);
                shell.ask_delete(cx);
            })
            .unwrap();
        cx.run_until_parked();
        assert_eq!(backend::workspaces(&rig.env).len(), 1, "the first press only asks");
        // The runtime writes a new workspace within a quarter of a second, on a thread of its own.
        for _ in 0..100 {
            if saved.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(saved.exists(), "the workspace is kept as a file in the data folder");
        let file = PageTab::file(saved.file_stem().unwrap().to_str().unwrap(), "keep.txt");
        let tabs = rig.window.read_with(cx, |shell, _| shell.tabs()).unwrap();
        tabs.update(cx, |t, cx| {
            t.go(file.clone(), None, cx);
            let draft = Draft {
                text: "x".into(),
                mtime: 1.,
            };
            t.set_draft(&file, Some(draft), cx);
        });
        rig.window.update(cx, |shell, _, cx| shell.ask_delete(cx)).unwrap();
        cx.run_until_parked();
        assert!(backend::workspaces(&rig.env).is_empty());
        assert!(!saved.exists(), "the workspace's file in the data folder goes");
        assert!(
            folder_dir.path().join("keep.txt").exists(),
            "and nothing in its folder does"
        );
        rig.window
            .read_with(cx, |shell, _| {
                assert_eq!(shell.route, Route::Home);
                assert!(shell.workspaces.is_empty());
            })
            .unwrap();
        assert!(
            !tabs.read_with(cx, |t, _| t.has_drafts()),
            "edits of a workspace that is gone do not stop the window from closing"
        );
    }

    #[gpui_kit::test]
    fn a_file_tab_covers_the_feed_and_a_path_goes_back_to_the_workspaces_own_tab(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("a.ts"), "export {};\n").unwrap();
        let cwd = folder.path().to_string_lossy().into_owned();
        let made = std::cell::RefCell::new(String::new());
        let rig = rig(cx, |env| {
            let config = config(&cwd);
            made.replace(backend::create(env, &config).unwrap().id);
            Route::Workspace(made.borrow().clone())
        });
        let id = made.take();
        // The page and its tabs are made by the first frame.
        let paint = |cx: &mut TestAppContext| {
            cx.update_window(rig.window.into(), |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .unwrap();
            cx.run_until_parked();
        };
        paint(cx);
        let (tabs, mount) = rig
            .window
            .read_with(cx, |shell, _| {
                (shell.tabs(), shell.mounted.clone().expect("the page has its tabs"))
            })
            .unwrap();
        let own = PageTab::workspace(&id);
        assert_eq!(tabs.read_with(cx, |t, _| t.active().cloned()), Some(own.clone()));
        assert!(
            !mount.read_with(cx, |m, _| m.covered()),
            "the workspace's own tab shows the feed"
        );

        // A file or the graph asked for by the rail is a tab, and the rail marks the file on show.
        let rail = rig
            .window
            .read_with(cx, |shell, cx| {
                shell
                    .page
                    .as_ref()
                    .and_then(|(_, page)| page.read(cx).rail())
                    .expect("the page has its rail")
            })
            .unwrap();
        rail.update(cx, |_, cx| cx.emit(RailEvent::OpenGraph));
        assert_eq!(
            tabs.read_with(cx, |t, _| t.active().cloned()),
            Some(PageTab::graph(&id))
        );
        rail.update(cx, |_, cx| cx.emit(RailEvent::OpenFile("a.ts".into())));
        assert_eq!(
            tabs.read_with(cx, |t, _| t.active().cloned()),
            Some(PageTab::file(&id, "a.ts"))
        );
        assert_eq!(
            rail.read_with(cx, |r, _| r.viewing().map(str::to_owned)),
            Some("a.ts".into())
        );
        paint(cx);
        assert!(mount.read_with(cx, |m, _| m.covered()), "a file covers the feed");
        let body = mount.read_with(cx, |m, _| m.body().clone());
        assert!(body.read_with(cx, |b, _| b.file_view().is_some()));

        // The same for a path the rail puts in the message.
        rail.update(cx, |_, cx| cx.emit(RailEvent::ShowWorkspace));
        assert_eq!(tabs.read_with(cx, |t, _| t.active().cloned()), Some(own.clone()));
        rail.update(cx, |_, cx| cx.emit(RailEvent::OpenFile("a.ts".into())));
        paint(cx);

        // "Put path in the message" on the file: back to the workspace's own tab, where the message box is.
        body.update(cx, |_, cx| cx.emit(BodyEvent::Insert("a.ts".into())));
        paint(cx);
        assert_eq!(tabs.read_with(cx, |t, _| t.active().cloned()), Some(own.clone()));
        assert!(!mount.read_with(cx, |m, _| m.covered()));

        // The last tab closed goes home.
        let file = PageTab::file(&id, "a.ts");
        tabs.update(cx, |t, cx| {
            t.close(&file, &[own.clone(), file.clone()], cx);
            t.close(&own, std::slice::from_ref(&own), cx);
        });
        paint(cx);
        rig.window
            .read_with(cx, |shell, _| assert_eq!(shell.route, Route::Home))
            .unwrap();
    }

    #[gpui_kit::test]
    fn saving_a_file_reads_the_rails_changes_again(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
                .args(args)
                .current_dir(folder.path())
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        std::fs::write(folder.path().join("a.ts"), "export {};\n").unwrap();
        git(&["init", "-q"]);
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "first"]);
        let cwd = folder.path().to_string_lossy().into_owned();
        let made = std::cell::RefCell::new(String::new());
        let rig = rig(cx, |env| {
            made.replace(backend::create(env, &config(&cwd)).unwrap().id);
            Route::Workspace(made.borrow().clone())
        });
        let id = made.take();
        cx.update_window(rig.window.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
        let rail = rig
            .window
            .read_with(cx, |shell, cx| {
                shell
                    .page
                    .as_ref()
                    .and_then(|(_, page)| page.read(cx).rail())
                    .expect("the page has its rail")
            })
            .unwrap();
        let changed = |cx: &mut TestAppContext| rail.read_with(cx, |r, _| r.changes().map(|c| c.files.len()));
        crate::testing::pump(cx, "the first read", |cx| changed(cx).is_some());
        assert_eq!(changed(cx), Some(0));

        // What the editor saves is a change of the folder: the rail is told, and reads it.
        std::fs::write(folder.path().join("a.ts"), "export const a = 1;\n").unwrap();
        let tabs = rig.window.read_with(cx, |shell, _| shell.tabs()).unwrap();
        tabs.update(cx, |_, cx| cx.emit(TabsEvent::Saved("another".into())));
        cx.run_until_parked();
        assert_eq!(changed(cx), Some(0), "a save in another workspace is no news here");
        tabs.update(cx, |_, cx| cx.emit(TabsEvent::Saved(id)));
        crate::testing::pump(cx, "the changes read again", |cx| changed(cx) == Some(1));
    }

    #[gpui_kit::test]
    fn closing_the_window_with_edits_not_saved_asks_first(cx: &mut TestAppContext) {
        let rig = rig(cx, |_| Route::Home);
        let shell = rig.window.root(cx).unwrap();
        rig.window
            .update(cx, |_, window, cx| Shell::ask_before_closing(&shell, window, cx))
            .unwrap();
        let mut window = VisualTestContext::from_window(*rig.window.deref(), cx);
        assert!(window.simulate_close(), "with nothing to lose the window closes");

        let file = PageTab::file("w", "a.ts");
        let draft = Draft {
            text: "x".into(),
            mtime: 1.,
        };
        let tabs = shell.read_with(cx, |shell, _| shell.tabs());
        tabs.update(cx, |t, cx| t.set_draft(&file, Some(draft), cx));
        let mut window = VisualTestContext::from_window(*rig.window.deref(), cx);
        assert!(!window.simulate_close(), "edits not saved stop the close");
        assert!(shell.read_with(cx, |shell, _| shell.leaving), "and the question is up");
        // The question draws, and Escape goes back to the edits.
        cx.update_window(rig.window.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
        let mut window = VisualTestContext::from_window(*rig.window.deref(), cx);
        window.simulate_keystrokes("escape");
        assert!(shell.read_with(cx, |shell, _| !shell.leaving));
        assert!(tabs.read_with(cx, |t, _| t.has_drafts()), "going back loses nothing");

        // It covers the window: a press beside its box goes back too.
        assert!(!window.simulate_close());
        window.run_until_parked();
        window.simulate_click(point(px(20.), px(300.)), Modifiers::none());
        assert!(shell.read_with(&window, |shell, _| !shell.leaving));

        // Saved or dropped, the edits no longer stop it.
        tabs.update(cx, |t, cx| t.set_draft(&file, None, cx));
        let mut window = VisualTestContext::from_window(*rig.window.deref(), cx);
        assert!(window.simulate_close());
    }

    #[gpui_kit::test]
    fn closing_a_tab_with_edits_not_saved_asks_over_the_whole_page(cx: &mut TestAppContext) {
        let rig = rig(cx, |_| Route::Home);
        let shell = rig.window.root(cx).unwrap();
        let (tabs, strip) = shell.read_with(cx, |shell, _| (shell.tabs(), shell.strip.clone()));
        let file = PageTab::file("w", "a.ts");
        let draft = Draft {
            text: "x".into(),
            mtime: 1.,
        };
        tabs.update(cx, |t, cx| t.set_draft(&file, Some(draft), cx));
        let mut window = VisualTestContext::from_window(*rig.window.deref(), cx);
        for keep in [true, false] {
            strip.update(&mut window, |strip, cx| strip.close(file.clone(), cx));
            window.run_until_parked();
            assert!(strip.read_with(&window, |strip, _| strip.asks()));
            if keep {
                window.simulate_click(point(px(20.), px(300.)), Modifiers::none());
                assert!(
                    strip.read_with(&window, |strip, _| !strip.asks()),
                    "a press beside the box"
                );
                assert!(tabs.read_with(&window, |t, _| t.has_drafts()));
            }
        }
    }

    #[gpui_kit::test]
    fn an_update_asks_about_edits_not_saved_before_it_restarts(cx: &mut TestAppContext) {
        let rig = rig(cx, |_| Route::Home);
        let shell = rig.window.root(cx).unwrap();
        let (tabs, notice) = shell.read_with(cx, |shell, _| (shell.tabs(), shell.update_notice()));
        let file = PageTab::file("w", "a.ts");
        let draft = Draft {
            text: "x".into(),
            mtime: 1.,
        };
        tabs.update(cx, |t, cx| t.set_draft(&file, Some(draft), cx));
        notice.update(cx, |_, cx| cx.emit(Ready));
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 1, "the window waits for the answer");
        assert!(shell.read_with(cx, |shell, _| shell.leaving));

        tabs.update(cx, |t, cx| t.set_draft(&file, None, cx));
        notice.update(cx, |_, cx| cx.emit(Ready));
        cx.run_until_parked();
        assert!(cx.windows().is_empty(), "with nothing to lose it closes at once");
    }

    /// Presses, moves, scrolls and types at random all over the app, on a team of stand-ins: nothing a person can reach may
    /// panic. `FSTACK_MONKEY` is how many seconds it goes on for, past its first run.
    #[gpui_kit::test]
    fn a_monkey_finds_nothing_that_panics(cx: &mut TestAppContext) {
        crate::testing::init(cx);
        let more = std::env::var("FSTACK_MONKEY").ok().and_then(|s| s.parse().ok());
        let until = std::time::Instant::now() + std::time::Duration::from_secs(more.unwrap_or(0));
        let first = more.map_or(1, |_| std::process::id() as u64 * 1000);
        for seed in first.. {
            monkey(cx, seed, if more.is_some() { 1500 } else { 600 });
            if std::time::Instant::now() >= until {
                break;
            }
        }
    }

    fn monkey(cx: &mut TestAppContext, seed: u64, steps: usize) {
        println!("seed {seed}");
        let reply = "## Done\n\n- [a.ts](a.ts) and `b.md`\n- <https://example.com>\n\n```ts\nexport const a = 1;\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";
        let task = "<dispatch to=\"alpha\" agent=\"codex\" task=\"Write it\">\nWrite it.\n</dispatch>";
        let lab = Lab::new(json!([
            { "for": "claude", "match": ["[from user]\nbuild it"], "reply": format!("{reply}\n{task}") },
            { "for": "claude", "reply": reply },
            { "for": "codex", "reply": reply },
        ]));
        let git = |args: &[&str]| {
            let mut git = std::process::Command::new("git");
            #[cfg(windows)]
            std::os::windows::process::CommandExt::creation_flags(&mut git, 0x0800_0000);
            let who = ["-c", "user.name=t", "-c", "user.email=t@t"];
            assert!(
                git.args(who)
                    .args(args)
                    .current_dir(&lab.work)
                    .output()
                    .unwrap()
                    .status
                    .success()
            );
        };
        std::fs::create_dir(lab.work.join("src")).unwrap();
        std::fs::write(lab.work.join("a.ts"), "export const a = 1;\n").unwrap();
        std::fs::write(lab.work.join("src/b.md"), "# B\n\ntext\n").unwrap();
        let code = "/// Adds.\nfn sum() {}\nstruct Cart;\nimpl Cart {\n    fn total(&self) { sum() }\n}\n";
        std::fs::write(lab.work.join("src/cart.rs"), code).unwrap();
        std::fs::create_dir_all(lab.work.join(".fstack/graph")).unwrap();
        let node = r#"{"knowledge":["Sums"],"spans":[{"file":"src/cart.rs","from":2,"to":2,"head":"fn sum() {}","tail":"fn sum() {}"}],"links":["gone"]}"#;
        std::fs::write(lab.work.join(".fstack/graph/cart.json"), node).unwrap();
        git(&["init", "-q"]);
        git(&["add", "-A"]);
        git(&["commit", "-qm", "one"]);
        std::fs::write(lab.work.join("a.ts"), "export const a = 2;\n").unwrap();
        std::fs::write(lab.work.join("c.svg"), "<svg/>").unwrap();
        let ids = [lab.create(json!({})).id, lab.create(json!({ "review": true })).id];
        for id in &ids {
            lab.env
                .runtime
                .send(id, "orchestrator", "build it", None, false)
                .unwrap();
        }
        let (env, route) = (lab.env.clone(), Route::Workspace(ids[0].clone()));
        let window = cx.add_window(|window, cx| Shell::new(env, route, window, cx));
        let shell = window.root(cx).unwrap();
        let mut vcx = VisualTestContext::from_window(*window.deref(), cx);
        vcx.simulate_resize(gpui_kit::size(px(1280.), px(800.)));

        // splitmix64
        let mut state = seed;
        let mut any = |n: usize| {
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            ((z ^ (z >> 31)) % n as u64) as usize
        };
        for step in 0..steps {
            let at = point(px(any(1280) as f32), px(any(800) as f32));
            let (kind, pick) = (any(24), any(1000));
            println!("{step}: {kind} {pick} at {at:?}");
            vcx.simulate_mouse_move(at, None, Modifiers::none());
            match kind {
                0..=11 => vcx.simulate_click(at, Modifiers::none()),
                12 | 13 => {
                    let button = [MouseButton::Right, MouseButton::Middle][pick % 2];
                    vcx.simulate_mouse_down(at, button, Modifiers::none());
                    vcx.simulate_mouse_up(at, button, Modifiers::none());
                }
                14 | 15 => vcx.simulate_event(ScrollEvent {
                    position: at,
                    delta: ScrollDelta::Pixels(point(px(0.), px(pick as f32 - 500.))),
                    ..Default::default()
                }),
                16 | 17 => vcx.simulate_keystrokes("escape"),
                18 | 19 => {
                    let keys = [
                        "enter",
                        "tab",
                        "shift-tab",
                        "up",
                        "down",
                        "ctrl-s",
                        "ctrl-a",
                        "ctrl-space",
                        "ctrl-enter",
                    ];
                    vcx.simulate_keystrokes(keys[pick % keys.len()]);
                }
                20 | 21 => {
                    let form = shell.read_with(&vcx, |shell, _| shell.form.is_some());
                    // In the form a slash is a folder: the disk's own.
                    vcx.simulate_input(["z", "@", "$", "/"][pick % if form { 3 } else { 4 }]);
                }
                22 => {
                    let id = ids[pick / 10 % 2].clone();
                    let known = shell.read_with(&vcx, |shell, _| shell.workspaces.iter().any(|w| w.id == id));
                    shell.update(&mut vcx, |shell, cx| match pick % 6 {
                        0 => shell.go(Route::Home, cx),
                        1 => shell.go(Route::Settings(Tab::ALL[pick / 10 % Tab::ALL.len()]), cx),
                        2 => drop(shell.may_close(cx)),
                        _ if !known => {}
                        3 => shell.open(&id, cx),
                        4 => shell.tabs.update(cx, |t, cx| t.go(PageTab::graph(&id), None, cx)),
                        _ => shell
                            .tabs
                            .update(cx, |t, cx| t.go(PageTab::file(&id, "a.ts"), None, cx)),
                    });
                }
                _ => {
                    let sizes = [(1280., 800.), (800., 560.), (1600., 900.), (1100., 700.)];
                    let (w, h) = sizes[pick % 4];
                    vcx.simulate_resize(gpui_kit::size(px(w), px(h)));
                }
            }
            // It closed the window.
            if vcx.windows().is_empty() {
                return;
            }
            vcx.update(|window, cx| {
                // The picker shows this computer's own folders, which are no place for a monkey.
                if let Some(form) = shell.read(cx).form.clone() {
                    form.update(cx, |form, cx| form.leave_folders(window, cx));
                }
                // The graph tab does not read by itself in a test.
                let body = shell.read(cx).body(cx);
                if let Some(graph) = body.and_then(|b| b.read(cx).graph_view().cloned()) {
                    graph.update(cx, |g, cx| g.read_now(&lab.work, cx));
                }
            });
            for ws in backend::workspaces(&lab.env) {
                assert!(
                    std::path::Path::new(&ws.config.cwd).starts_with(&lab.work),
                    "{}",
                    ws.config.cwd
                );
            }
            if step % 8 == 0 {
                vcx.executor().advance_clock(std::time::Duration::from_millis(60));
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            vcx.run_until_parked();
            if vcx.windows().is_empty() {
                return;
            }
        }
        vcx.update(|window, _| window.remove_window());
        vcx.run_until_parked();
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

    /// Draws the window: the page of the route, its rail and its tabs are made by a frame.
    fn paint(rig: &Rig, cx: &mut TestAppContext) {
        cx.update_window(rig.window.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn a_rail_goes_with_the_page_it_was_made_for(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().unwrap();
        let cwd = folder.path().to_string_lossy().into_owned();
        let rig = rig(cx, |env| {
            Route::Workspace(backend::create(env, &config(&cwd)).unwrap().id)
        });
        paint(&rig, cx);
        let rail = rig
            .window
            .read_with(cx, |shell, cx| {
                let (_, page) = shell.page.as_ref().expect("the page is open");
                page.read(cx).rail().expect("the page has its rail").downgrade()
            })
            .unwrap();
        rig.window.update(cx, |shell, _, cx| shell.go(Route::Home, cx)).unwrap();
        paint(&rig, cx);
        paint(&rig, cx);
        assert!(rail.upgrade().is_none(), "nothing keeps the rail of a page left");
    }

    #[gpui_kit::test]
    fn a_message_not_sent_waits_in_its_workspace(cx: &mut TestAppContext) {
        let folders = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
        let ids = std::cell::RefCell::new(Vec::new());
        let rig = rig(cx, |env| {
            for folder in &folders {
                let config = config(&folder.path().to_string_lossy());
                ids.borrow_mut().push(backend::create(env, &config).unwrap().id);
            }
            Route::Workspace(ids.borrow()[0].clone())
        });
        let ids = ids.take();
        paint(&rig, cx);
        let page = |cx: &mut TestAppContext| {
            rig.window
                .read_with(cx, |shell, _| shell.page.as_ref().expect("a page").1.clone())
                .unwrap()
        };
        let text = |cx: &mut TestAppContext| page(cx).read_with(cx, |page, cx| page.composer().read(cx).text(cx));
        let first = page(cx);
        rig.window
            .update(cx, |_, window, cx| {
                first.update(cx, |page, cx| page.insert("half a thought", window, cx))
            })
            .unwrap();
        for away in [Route::Workspace(ids[1].clone()), Route::Settings(Tab::General)] {
            rig.window.update(cx, |shell, _, cx| shell.go(away, cx)).unwrap();
            paint(&rig, cx);
            if rig.window.read_with(cx, |shell, _| shell.page.is_some()).unwrap() {
                assert_eq!(text(cx), "", "the other workspace has a box of its own");
            }
            rig.window
                .update(cx, |shell, _, cx| shell.go(Route::Workspace(ids[0].clone()), cx))
                .unwrap();
            paint(&rig, cx);
            assert_eq!(text(cx), "half a thought ");
        }
    }
}

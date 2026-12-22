//! `client/src/components/tabs/graph-view.tsx`: the workspace's code graph in its own tab: the nodes and their links to move
//! around, and one node's details.

use super::file_icon::file_icon;
use super::graph_layout::{filter_nodes, layout};
use super::model::{Tab, Tabs, TabsEvent};
use crate::backend::{Env, Failure};
use crate::fonts;
use crate::ui::{BtnSize, Button, ScrollY, Size, TextField, Tip, Tw, Ui, Variant, icon};
use fstack_core::{GraphNode, Param};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// What the pan and zoom make of the layout's own coordinates: `translate(x y) scale(k)` of the page's `<g>`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Camera {
    x: f32,
    y: f32,
    k: f32,
}

const HOME: Camera = Camera { x: 0., y: 0., k: 1. };

impl Camera {
    /// Every node in view, with room for the labels that run to the right of their node.
    fn fit(pos: &HashMap<String, (f64, f64)>, width: f32, height: f32) -> Camera {
        if pos.is_empty() || width <= 0. || height <= 0. {
            return HOME;
        }
        let (xs, ys): (Vec<f32>, Vec<f32>) = pos.values().map(|&(x, y)| (x as f32, y as f32)).unzip();
        let min = |v: &[f32]| v.iter().copied().fold(f32::INFINITY, f32::min);
        let max = |v: &[f32]| v.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let (x0, x1, y0, y1) = (min(&xs) - 40., max(&xs) + 140., min(&ys) - 40., max(&ys) + 40.);
        let k = (width / (x1 - x0)).min(height / (y1 - y0)).min(1.5);
        Camera {
            k,
            x: (width - (x0 + x1) * k) / 2.,
            y: (height - (y0 + y1) * k) / 2.,
        }
    }

    /// Scales by `factor` about the pointer, which stays over the same spot of the graph.
    fn zoom(self, px: f32, py: f32, factor: f32) -> Camera {
        let k = (self.k * factor).clamp(0.05, 4.);
        Camera {
            k,
            x: px - (px - self.x) * k / self.k,
            y: py - (py - self.y) * k / self.k,
        }
    }
}

fn radius(n: &GraphNode) -> f32 {
    4. + (n.knowledge.len() + n.links.len()).min(6) as f32
}

fn is_stale(n: &GraphNode) -> bool {
    n.spans.iter().any(|s| s.stale == Some(true))
}

pub struct GraphView {
    env: Env,
    ws: String,
    tabs: Entity<Tabs>,
    /// None until the first read answers.
    nodes: Option<Vec<GraphNode>>,
    error: Option<Failure>,
    pos: HashMap<String, (f64, f64)>,
    /// What the layout was made from: names and links, so a change of lines or knowledge does not move the nodes.
    shape: Vec<(String, Vec<String>)>,
    selected: Option<String>,
    query: Entity<InputState>,
    camera: Camera,
    /// Where the graph area sits in the window, set as it paints.
    area: Rc<Cell<Bounds<Pixels>>>,
    /// The layout changed and the view still has to be fitted to it.
    fit_pending: bool,
    drag: Option<Point<Pixels>>,
    /// The newest read: an older one still on its way is dropped when it takes this place.
    _reading: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl GraphView {
    pub fn new(env: Env, ws: &str, tabs: Entity<Tabs>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let find = Ui::new(window, cx).t("graph.find");
        let query = cx.new(|cx| InputState::new(window, cx).placeholder(crate::ui::placeholder(&find)));
        let subscription = cx.subscribe_in(&query, window, |this, _, event: &InputEvent, _, cx| match event {
            InputEvent::PressEnter { .. } => {
                let query = this.query.read(cx).value().to_string();
                let first = this
                    .nodes
                    .as_deref()
                    .and_then(|nodes| filter_nodes(nodes, &query).first().map(|n| n.name.clone()));
                if first.is_some() {
                    this.selected = first;
                }
                cx.notify();
            }
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        // The page invalidates the graph after a save: lines moved, and a node may have gone stale.
        let saved = cx.subscribe(&tabs, |this, _, event: &TabsEvent, cx| {
            if matches!(event, TabsEvent::Saved(ws) if *ws == this.ws) {
                this.reload(cx);
            }
        });
        let mut view = GraphView {
            env,
            ws: ws.to_owned(),
            tabs,
            nodes: None,
            error: None,
            pos: HashMap::new(),
            shape: Vec::new(),
            selected: None,
            query,
            camera: HOME,
            area: Rc::new(Cell::new(Bounds::default())),
            fit_pending: true,
            drag: None,
            _reading: None,
            _subscriptions: vec![subscription, saved],
        };
        view.reload(cx);
        view
    }

    /// Reads the graph again, as the page does when a turn ends.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let (env, ws) = (self.env.clone(), self.ws.clone());
        // The runtime's threads wake this task, which GPUI's test scheduler refuses as not deterministic.
        #[cfg(not(test))]
        {
            self._reading = Some(cx.spawn(async move |this, cx| {
                let answer = crate::backend::graph(&env, &ws).await;
                this.update(cx, |this, cx| this.set_nodes(answer, cx)).ok();
            }));
        }
        #[cfg(test)]
        let _ = (env, ws, cx);
    }

    /// What a read of the graph answered. The nodes stay where they are unless a node or a link came or went.
    pub fn set_nodes(&mut self, answer: Result<Vec<GraphNode>, Failure>, cx: &mut Context<Self>) {
        match answer {
            Ok(nodes) => {
                let shape: Vec<_> = nodes.iter().map(|n| (n.name.clone(), n.links.clone())).collect();
                if shape != self.shape {
                    self.pos = layout(&nodes, 300);
                    self.shape = shape;
                    // Before the first frame the area has no size, and the fit waits for it.
                    self.fit_pending = true;
                    if self.area.get().size.width > px(0.) {
                        self.fit();
                    }
                }
                self.nodes = Some(nodes);
                self.error = None;
            }
            // The page keeps the last graph on screen with the error over it.
            Err(err) => self.error = Some(err),
        }
        cx.notify();
    }

    pub fn select(&mut self, name: Option<&str>, cx: &mut Context<Self>) {
        self.selected = name.map(str::to_owned);
        cx.notify();
    }

    /// Clicks the search box and types `text` in it, as a person does.
    pub fn search(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.query.update(cx, |q, cx| {
            q.focus(window, cx);
            q.set_value(text.to_owned(), window, cx);
        });
        cx.notify();
    }

    fn fit(&mut self) {
        let size = self.area.get().size;
        self.camera = Camera::fit(&self.pos, size.width.into(), size.height.into());
        self.fit_pending = false;
    }

    fn open(&self, file: &str, line: u32, cx: &mut Context<Self>) {
        let tab = Tab::file(&self.ws, file);
        self.tabs.update(cx, |tabs, cx| tabs.go(tab, Some(line), cx));
    }

    /// A node of the graph by name, as a button to select it; a name no node has is plain text.
    fn chip(&self, ui: &Ui, name: &str, known: &HashSet<&str>, cx: &mut Context<Self>) -> AnyElement {
        let tk = ui.tk;
        if !known.contains(name) {
            return div()
                .id(SharedString::from(format!("no-node-{name}")))
                .px(ui.r(0.25))
                .mono(ui, Size::Xs)
                .text_color(tk.muted_foreground)
                .tip(ui.tp("graph.noNode", &[("name", Param::from(name))]))
                .child(format!("{name}?"))
                .into_any_element();
        }
        let pick = name.to_owned();
        Button::new(SharedString::from(format!("chip-{name}")), ui)
            .variant(Variant::Outline)
            .size(BtnSize::Xs)
            .on_click(cx.listener(move |this, _, _, cx| this.select(Some(&pick), cx)))
            .child(div().mono(ui, Size::Xs).child(name.to_owned()))
            .into_any_element()
    }

    fn section(ui: &Ui, title: SharedString, body: impl IntoElement) -> Div {
        div()
            .child(
                div()
                    .mb(ui.r(0.25))
                    .text(ui, Size::Xs)
                    .text_color(ui.tk.muted_foreground)
                    .child(title),
            )
            .child(body)
    }

    fn details(&self, ui: &Ui, node: &GraphNode, nodes: &[GraphNode], cx: &mut Context<Self>) -> Div {
        let tk = ui.tk;
        let known: HashSet<&str> = nodes.iter().map(|n| n.name.as_str()).collect();
        let linked_from: Vec<&GraphNode> = nodes.iter().filter(|n| n.links.contains(&node.name)).collect();
        div()
            .flex()
            .flex_col()
            .gap(ui.r(1.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui.r(0.25))
                    .child(
                        Button::new("graph-all", ui)
                            .variant(Variant::Ghost)
                            .size(BtnSize::IconSm)
                            .tip(ui.t("graph.all"))
                            .on_click(cx.listener(|this, _, _, cx| this.select(None, cx)))
                            .child(icon("arrow-left", ui.r(1.), tk.foreground)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .mono(ui, Size::Sm)
                            .medium()
                            .child(node.name.clone()),
                    ),
            )
            .when(is_stale(node), |d| {
                d.child(div().text(ui, Size::Xs).text_color(tk.warn).child(ui.t("graph.stale")))
            })
            .when(!node.knowledge.is_empty(), |d| {
                d.child(Self::section(
                    ui,
                    ui.t("graph.knows"),
                    div()
                        .flex()
                        .flex_col()
                        .gap(ui.r(0.25))
                        .children(node.knowledge.iter().map(|k| {
                            div()
                                .flex()
                                .relaxed(ui)
                                .child(
                                    // The browser's list-disc: a 4px circle by the text's first line, in the padding.
                                    div().relative().w(ui.r(1.)).flex_none().child(
                                        div()
                                            .absolute()
                                            .left(ui.r(0.0625))
                                            .top(ui.r(0.5))
                                            .size(ui.r(0.25))
                                            .rounded_full()
                                            .bg(tk.foreground),
                                    ),
                                )
                                .child(div().min_w_0().child(k.clone()))
                        })),
                ))
            })
            .when(!node.spans.is_empty(), |d| {
                d.child(Self::section(
                    ui,
                    ui.t("graph.where"),
                    div()
                        .flex()
                        .flex_col()
                        .gap(ui.r(0.125))
                        .children(node.spans.iter().enumerate().map(|(i, s)| {
                            let (file, from) = (s.file.clone(), s.from);
                            let range = if s.to > s.from {
                                format!("{}–{}", s.from, s.to)
                            } else {
                                s.from.to_string()
                            };
                            div()
                                .id(("graph-span", i))
                                .flex()
                                .w_full()
                                .items_center()
                                .gap(ui.r(0.5))
                                .rounded(ui.radius(0.6))
                                .px(ui.r(0.375))
                                .py(ui.r(0.25))
                                .mono(ui, Size::Xs)
                                .cursor_pointer()
                                .hover(|d| d.bg(tk.accent))
                                .when(s.stale == Some(true), |d| d.text_color(tk.warn))
                                .on_click(cx.listener(move |this, _, _, cx| this.open(&file, from, cx)))
                                .child(file_icon(&tk, &s.file, ui.r(0.875)))
                                .child(
                                    div()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .child(s.file.clone()),
                                )
                                .child(div().flex_none().ml_auto().text_color(tk.muted_foreground).child(range))
                        })),
                ))
            })
            .when(!node.links.is_empty(), |d| {
                d.child(Self::section(
                    ui,
                    ui.t("graph.links"),
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(ui.r(0.25))
                        .children(node.links.iter().map(|l| self.chip(ui, l, &known, cx))),
                ))
            })
            .when(!linked_from.is_empty(), |d| {
                d.child(Self::section(
                    ui,
                    ui.t("graph.linkedFrom"),
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(ui.r(0.25))
                        .children(linked_from.iter().map(|n| self.chip(ui, &n.name, &known, cx))),
                ))
            })
    }

    fn list(&self, ui: &Ui, shown: &[&GraphNode], cx: &mut Context<Self>) -> Div {
        let mut down = ui.steps();
        let tk = ui.tk;
        div()
            .child(
                div()
                    .mb(ui.r(0.25))
                    .px(ui.r(0.375))
                    .text(ui, Size::Xs)
                    .text_color(tk.muted_foreground)
                    .child(if shown.is_empty() {
                        ui.t("graph.none")
                    } else {
                        ui.tp("graph.count", &[("count", (shown.len() as u64).into())])
                    }),
            )
            .child(div().flex().flex_col().children(shown.iter().enumerate().map(|(i, n)| {
                let name = n.name.clone();
                // Two lines of text-xs, or one, in py-1, and the gap-0.5 under them.
                let (row, gap) = (
                    down.next(if n.knowledge.is_empty() { 1.5 } else { 2.5 }),
                    down.next(0.125),
                );
                div()
                    .id(("graph-row", i))
                    .flex()
                    .flex_col()
                    .w_full()
                    .h(row)
                    .mb(gap)
                    .rounded(ui.radius(0.6))
                    .px(ui.r(0.375))
                    .py(ui.r(0.25))
                    .cursor_pointer()
                    .hover(|d| d.bg(tk.accent))
                    .on_click(cx.listener(move |this, _, _, cx| this.select(Some(&name), cx)))
                    .child(
                        div()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .mono(ui, Size::Xs)
                            .when(is_stale(n), |d| d.text_color(tk.warn))
                            .child(n.name.clone()),
                    )
                    .children(n.knowledge.first().map(|k| {
                        div()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text(ui, Size::Xs)
                            .text_color(tk.muted_foreground)
                            .child(k.clone())
                    }))
            })))
    }

    /// The graph itself: links under, nodes over, each at its place for the camera.
    fn plot(&self, ui: &Ui, nodes: &[GraphNode], matched: Option<&HashSet<&str>>, cx: &mut Context<Self>) -> Div {
        let tk = ui.tk;
        let Camera { x, y, k } = self.camera;
        let at = |name: &str| {
            self.pos
                .get(name)
                .map(|&(px_, py)| (x + px_ as f32 * k, y + py as f32 * k))
        };
        let selected = self.selected.as_deref();
        let dim = |names: &[&str]| matched.is_some_and(|m| !names.iter().all(|n| m.contains(n)));
        let mut lines = Vec::new();
        for n in nodes {
            for l in n.links.iter().filter(|l| **l != n.name) {
                let (Some(a), Some(b)) = (at(&n.name), at(l)) else {
                    continue;
                };
                let on = selected == Some(n.name.as_str()) || selected == Some(l.as_str());
                let color = if on { tk.foreground } else { tk.border };
                lines.push((a, b, if dim(&[&n.name, l]) { color.opacity(0.3) } else { color }));
            }
        }
        let area = self.area.clone();
        let this = cx.weak_entity();
        let links = canvas(
            move |bounds, window, cx| {
                // The first frame with a size, or a resized window with a fit waiting, fits the view.
                if area.replace(bounds).size != bounds.size {
                    let this = this.clone();
                    window.defer(cx, move |_, cx| {
                        this.update(cx, |this, cx| {
                            if this.fit_pending {
                                this.fit();
                            }
                            cx.notify();
                        })
                        .ok();
                    });
                }
                bounds.origin
            },
            move |_, origin, window, _| {
                for (a, b, color) in lines {
                    let mut path = gpui_kit::PathBuilder::stroke(px(1.));
                    path.move_to(point(px(a.0), px(a.1)) + origin);
                    path.line_to(point(px(b.0), px(b.1)) + origin);
                    if let Ok(path) = path.build() {
                        window.paint_path(path, color);
                    }
                }
            },
        )
        .absolute()
        .size_full();
        div()
            .absolute()
            .size_full()
            .child(links)
            .children(nodes.iter().enumerate().filter_map(|(i, n)| {
                let (sx, sy) = at(&n.name)?;
                let on = selected == Some(n.name.as_str());
                let (r, stroke) = (radius(n) + if on { 2. } else { 0. }, if on { 2. } else { 1. });
                let outer = r * k + stroke / 2.;
                let fill = if is_stale(n) {
                    tk.warn
                } else if on {
                    tk.foreground
                } else {
                    tk.muted_foreground
                };
                let font = 10. * k;
                let name = n.name.clone();
                let toggle = cx.listener(move |this, _, _, cx| {
                    this.selected = if this.selected.as_deref() == Some(&name) {
                        None
                    } else {
                        Some(name.clone())
                    };
                    cx.notify();
                });
                let toggle = Rc::new(toggle);
                let click = toggle.clone();
                let press = |_: &MouseDownEvent, _: &mut Window, cx: &mut App| cx.stop_propagation();
                Some(
                    div()
                        .id(("graph-node", i))
                        .absolute()
                        .left(px(sx))
                        .top(px(sy))
                        .when(matched.is_some_and(|m| !m.contains(n.name.as_str())), |d| {
                            d.opacity(0.25)
                        })
                        .child(
                            div()
                                .id(("graph-node-dot", i))
                                .absolute()
                                .left(px(-outer))
                                .top(px(-outer))
                                .size(px(outer * 2.))
                                .rounded_full()
                                .border(px(stroke))
                                .border_color(if on { tk.foreground } else { tk.background })
                                .bg(fill)
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, press)
                                .on_click(move |e, w, cx| toggle(e, w, cx)),
                        )
                        .child(
                            div()
                                .id(("graph-node-name", i))
                                .absolute()
                                .left(px((radius(n) + 4.) * k))
                                .top(px(-0.585 * font))
                                .whitespace_nowrap()
                                .font_family(fonts::MONO)
                                .text_size(px(font))
                                .line_height(px(font))
                                .text_color(if on { tk.foreground } else { tk.muted_foreground })
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, press)
                                .on_click(move |e, w, cx| click(e, w, cx))
                                .child(n.name.clone()),
                        ),
                )
            }))
    }
}

impl Render for GraphView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Ui::new(window, cx);
        let tk = ui.tk;
        let query = self.query.read(cx).value().to_string();
        let nodes = self.nodes.clone().unwrap_or_default();
        let shown = filter_nodes(&nodes, &query);
        let matched: Option<HashSet<&str>> =
            (!query.is_empty()).then(|| shown.iter().map(|n| n.name.as_str()).collect());
        let node = self
            .selected
            .as_deref()
            .and_then(|s| nodes.iter().find(|n| n.name == s));
        let note =
            |text: SharedString, color: Hsla| div().p(ui.r(1.)).text(&ui, Size::Xs).text_color(color).child(text);
        let main = div()
            .id("graph-area")
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .on_scroll(cx.listener(|this, e: &ScrollEvent, window, cx| {
                let at = e.position - this.area.get().origin;
                let dy: f32 = e.delta.pixel_delta(window.line_height()).y.into();
                this.camera = this.camera.zoom(at.x.into(), at.y.into(), (dy * 0.0015).exp());
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, _| this.drag = Some(e.position)),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                let Some(from) = this.drag else { return };
                if e.pressed_button != Some(MouseButton::Left) {
                    this.drag = None;
                    return;
                }
                this.drag = Some(e.position);
                let by = e.position - from;
                this.camera.x += f32::from(by.x);
                this.camera.y += f32::from(by.y);
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.drag = None))
            .when(self.nodes.is_none() && self.error.is_none(), |d| {
                d.child(note(ui.t("files.loading"), tk.muted_foreground))
            })
            .children(self.error.as_ref().map(|err| note(err.text(ui.locale).into(), tk.bad)))
            .when(self.nodes.as_ref().is_some_and(Vec::is_empty), |d| {
                d.child(
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .p(ui.r(2.))
                        .child(
                            div()
                                .max_w(ui.r(28.))
                                .flex()
                                .flex_col()
                                .items_center()
                                .text_center()
                                .text(&ui, Size::Sm)
                                .text_color(tk.muted_foreground)
                                .child(
                                    div()
                                        .mb(ui.r(0.75))
                                        .child(icon("network", ui.r(1.5), tk.muted_foreground)),
                                )
                                .child(ui.t("graph.empty"))
                                .child(
                                    div()
                                        .mt(ui.r(0.75))
                                        .w_full()
                                        .rounded(ui.radius(0.8))
                                        .border_1()
                                        .border_color(tk.border)
                                        .bg(tk.surface)
                                        .px(ui.r(0.75))
                                        .py(ui.r(0.5))
                                        .text_left()
                                        .mono(&ui, Size::Xs)
                                        .text_color(tk.foreground)
                                        .child("fgraph add cart-total --file src/cart.ts --lines 5-20 --know \"...\""),
                                ),
                        ),
                )
            })
            .when(!nodes.is_empty(), |d| {
                d.child(self.plot(&ui, &nodes, matched.as_ref(), cx)).child(
                    div().absolute().top(ui.r(0.75)).left(ui.r(0.75)).child(
                        Button::new("graph-fit", &ui)
                            .variant(Variant::Outline)
                            .size(BtnSize::Icon)
                            .tip(ui.t("graph.fit"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.fit();
                                cx.notify();
                            }))
                            .child(icon("scan", ui.r(1.), tk.foreground)),
                    ),
                )
            });
        let side = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(ui.r(20.))
            .h_full()
            .border_l_1()
            .border_color(tk.border)
            .child(
                div()
                    .flex_none()
                    .border_b_1()
                    .border_color(tk.border)
                    .p(ui.r(0.75))
                    .child(TextField::new(&ui, "graph-find", &self.query)),
            )
            .child(
                div().min_h_0().flex_1().child(
                    ScrollY::new(
                        &ui,
                        "graph-side",
                        div()
                            .p(ui.r(0.75))
                            .text(&ui, Size::Sm)
                            .when_some(node, |d, node| d.child(self.details(&ui, node, &nodes, cx)))
                            .when(node.is_none() && !nodes.is_empty(), |d| {
                                d.child(self.list(&ui, &shown, cx))
                            }),
                    )
                    .fill(),
                ),
            );
        div()
            .id("graph-view")
            .absolute()
            .inset_0()
            .flex()
            .min_h_0()
            .bg(tk.background)
            .child(main)
            .child(side)
    }
}

#[cfg(test)]
mod tests {
    use super::{Camera, GraphView};
    use gpui_kit::{AppContext as _, TestAppContext};
    use std::collections::HashMap;

    #[test]
    fn fit_puts_every_node_and_its_label_in_view_and_never_zooms_past_one_and_a_half() {
        let pos: HashMap<String, (f64, f64)> = [("a".into(), (0., 0.)), ("b".into(), (300., 100.))].into();
        // 300 + 40 + 140 across, so 240px takes half of it.
        let c = Camera::fit(&pos, 240., 600.);
        assert_eq!(c.k, 0.5);
        for &(x, y) in pos.values() {
            let (sx, sy) = (c.x + x as f32 * c.k, c.y + y as f32 * c.k);
            assert!((0. ..=240.).contains(&sx) && (0. ..=600.).contains(&sy), "{sx} {sy}");
        }
        let small: HashMap<String, (f64, f64)> = [("a".into(), (0., 0.))].into();
        assert_eq!(Camera::fit(&small, 2000., 2000.).k, 1.5);
        assert_eq!(Camera::fit(&HashMap::new(), 800., 600.), super::HOME);
    }

    #[test]
    fn zoom_keeps_the_point_under_the_pointer_in_place_within_the_limits() {
        let c = Camera { x: 10., y: 20., k: 1. };
        let z = c.zoom(100., 50., 2.);
        // The graph point under (100, 50) before and after.
        assert!(((100. - c.x) / c.k - (100. - z.x) / z.k).abs() < 1e-4);
        assert!(((50. - c.y) / c.k - (50. - z.y) / z.k).abs() < 1e-4);
        assert_eq!(c.zoom(0., 0., 1000.).k, 4.);
        assert_eq!(c.zoom(0., 0., 0.0001).k, 0.05);
    }

    #[gpui_kit::test]
    fn a_node_that_comes_after_the_graph_is_on_screen_is_brought_into_view(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::init(cx);
            crate::prefs::init(crate::prefs::Prefs::default(), None, cx);
        });
        let data = tempfile::tempdir().unwrap();
        let env = crate::backend::Env::offline(data.path().to_path_buf(), data.path().join("home")).unwrap();
        let tabs = cx.new(|_| crate::tabs::Tabs::new(None));
        let window = cx.add_window(|window, cx| GraphView::new(env, "w", tabs, window, cx));
        let nodes = |n: usize| -> Vec<fstack_core::GraphNode> {
            (0..n)
                .map(|i| fstack_core::GraphNode {
                    name: format!("node-{i}"),
                    knowledge: Vec::new(),
                    spans: Vec::new(),
                    links: Vec::new(),
                })
                .collect()
        };
        let read = |cx: &mut TestAppContext, n: usize| {
            window.update(cx, |v, _, cx| v.set_nodes(Ok(nodes(n)), cx)).unwrap();
            cx.update_window(window.into(), |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .unwrap();
            cx.run_until_parked();
            window
                .read_with(cx, |v, _| {
                    let size = v.area.get().size;
                    (v.camera, Camera::fit(&v.pos, size.width.into(), size.height.into()))
                })
                .unwrap()
        };
        let (camera, fitted) = read(cx, 2);
        assert_eq!(camera, fitted);
        let (camera, fitted) = read(cx, 40);
        assert_eq!(camera, fitted);

        // Read again as it was, the graph stays where the user moved it.
        window.update(cx, |v, _, _| v.camera.x += 50.).unwrap();
        let (camera, fitted) = read(cx, 40);
        assert_eq!(camera.x, fitted.x + 50.);
    }
}

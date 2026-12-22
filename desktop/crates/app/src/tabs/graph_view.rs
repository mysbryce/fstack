//! The workspace's code graph in its own tab: the picture of its symbols and nodes to move around, and one's details.

use super::file_icon::file_icon;
use super::graph_layout::{Dot, Item, Plan, filter_nodes, plan, short_file};
use super::model::{Tab, Tabs, TabsEvent};
use crate::backend::{Env, Failure};
use crate::fonts;
use crate::theme::Tokens;
use crate::ui::{BtnSize, Button, ScrollY, Size, TextField, Tip, Tw, Ui, Variant, icon};
use fstack_core::GraphNode;
use fstack_folder::symbols::{CodeMap, Link, Symbol};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

/// What the pan and zoom make of the layout's own coordinates: `translate(x y) scale(k)` of the page's `<g>`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Camera {
    x: f32,
    y: f32,
    k: f32,
}

const HOME: Camera = Camera { x: 0., y: 0., k: 1. };
const ROOM: f32 = 24.;
/// The most edges and names painted at once: more is a gray mass, and slow.
const MAX_EDGES: usize = 3000;
const MAX_NAMES: usize = 90;
/// Lines between groups; past the strongest ones they cover each other.
const MAX_TIES: usize = 80;
/// From this zoom on, each link between groups is a line of its own.
const NEAR: f32 = 1.2;
/// The longest list in the side panel; the rest is a number.
const MAX_ROWS: usize = 60;
const NAME_PX: f32 = 11.;

impl Camera {
    /// The box from `(x0, y0)` to `(x1, y1)` in view, with some room around it.
    fn fit([x0, y0, x1, y1]: [f32; 4], width: f32, height: f32) -> Camera {
        if x1 <= x0 || width <= 0. || height <= 0. {
            return HOME;
        }
        let k = (width / (x1 - x0 + 2. * ROOM))
            .min(height / (y1 - y0 + 2. * ROOM))
            .min(1.5);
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

fn is_stale(n: &GraphNode) -> bool {
    n.spans.iter().any(|s| s.stale == Some(true))
}

fn is_code_type(kind: &str) -> bool {
    matches!(kind, "class" | "interface" | "type")
}

/// The code graph as it was read, with its picture.
#[derive(Default)]
pub struct Graph {
    nodes: Vec<GraphNode>,
    map: CodeMap,
    used_by: Vec<Vec<Link>>,
    plan: Plan,
}

impl Graph {
    pub fn new((nodes, map): (Vec<GraphNode>, CodeMap)) -> Graph {
        Graph {
            plan: plan(&nodes, &map),
            used_by: map.used_by(),
            nodes,
            map,
        }
    }

    fn name(&self, item: Item) -> String {
        match item {
            Item::Node(i) => self.nodes[i].name.clone(),
            Item::Symbol(i) => self.map.symbols[i].full(),
        }
    }

    /// The item of `old` in this newer graph: the same node, or the symbol of that name nearest to where it was.
    fn again(&self, old: &Graph, item: Item) -> Option<Item> {
        match item {
            Item::Node(i) => {
                let same = |n: &GraphNode| n.name == old.nodes[i].name;
                self.nodes.iter().position(same).map(Item::Node)
            }
            Item::Symbol(i) => {
                let was = &old.map.symbols[i];
                let named = self.map.named(&was.full()).into_iter();
                named
                    .filter(|&i| self.map.symbols[i].file == was.file)
                    .min_by_key(|&i| self.map.symbols[i].from.abs_diff(was.from))
                    .map(Item::Symbol)
            }
        }
    }

    /// The nodes that say something of a symbol.
    fn known(&self, i: usize) -> Vec<usize> {
        let s = &self.map.symbols[i];
        let over = |n: &GraphNode| {
            n.spans
                .iter()
                .any(|x| x.file == s.file && x.from <= s.to && s.from <= x.to)
        };
        (0..self.nodes.len()).filter(|&n| over(&self.nodes[n])).collect()
    }

    /// The dots within the picture, as a box.
    fn extent(&self) -> [f32; 4] {
        let start = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
        self.plan.groups.iter().fold(start, |[x0, y0, x1, y1], g| {
            [
                x0.min(g.x - g.r),
                y0.min(g.y - g.r),
                x1.max(g.x + g.r),
                y1.max(g.y + g.r),
            ]
        })
    }
}

/// What the picture paints, worked out before the paint: places are in px from the area's corner.
#[derive(Default)]
struct Scene {
    circles: Vec<(f32, f32, f32)>,
    /// Between the middles of two groups, with the width.
    ties: Vec<([(f32, f32); 2], f32)>,
    lines: Vec<[(f32, f32); 2]>,
    lit_lines: Vec<[(f32, f32); 2]>,
    /// Place, radius, fill and ring.
    dots: Vec<(f32, f32, f32, Hsla, Hsla)>,
    /// Left middle, words, color, and whether it stands over the rest.
    names: Vec<(f32, f32, String, Hsla, bool)>,
}

pub struct GraphView {
    env: Env,
    ws: String,
    tabs: Entity<Tabs>,
    /// None until the first read answers.
    graph: Option<Rc<Graph>>,
    error: Option<Failure>,
    selected: Option<Item>,
    query: Entity<InputState>,
    camera: Camera,
    /// Where the graph area sits in the window, set as it paints.
    area: Rc<Cell<Bounds<Pixels>>>,
    /// The picture changed and the view still has to be fitted to it.
    fit_pending: bool,
    /// The person moved the view, so a new read of the graph leaves it there.
    moved: bool,
    /// Where the pointer went down, where it last was, and whether it has dragged.
    drag: Option<(Point<Pixels>, bool)>,
    hovered: Option<usize>,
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
                if let Some(first) = this.found(cx).0.first().copied() {
                    this.show(first, cx);
                }
            }
            InputEvent::Change => {
                // What is typed asks for the list.
                this.selected = None;
                cx.notify();
            }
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
            graph: None,
            error: None,
            selected: None,
            query,
            camera: HOME,
            area: Rc::new(Cell::new(Bounds::default())),
            fit_pending: true,
            moved: false,
            drag: None,
            hovered: None,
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
                let drawn = cx.background_spawn(async move { answer.map(Graph::new) }).await;
                this.update(cx, |this, cx| this.set_graph(drawn, cx)).ok();
            }));
        }
        #[cfg(test)]
        let _ = (env, ws, cx);
    }

    /// Reads the graph of a folder on the spot, once.
    #[cfg(test)]
    pub fn read_now(&mut self, folder: &std::path::Path, cx: &mut Context<Self>) {
        if self.graph.is_none() {
            let nodes = fstack_folder::graph::load_graph(folder, false).unwrap();
            self.set_graph(Ok(Graph::new((nodes, fstack_folder::symbols::read(folder)))), cx);
        }
    }

    /// What a read of the graph answered. A view the person moved stays where it is.
    pub fn set_graph(&mut self, answer: Result<Graph, Failure>, cx: &mut Context<Self>) {
        match answer {
            Ok(graph) => {
                let old = self.graph.take();
                self.selected = match (self.selected, &old) {
                    (Some(item), Some(old)) => graph.again(old, item),
                    _ => None,
                };
                self.hovered = None;
                self.graph = Some(Rc::new(graph));
                self.error = None;
                if !self.moved {
                    // Before the first frame the area has no size, and the fit waits for it.
                    self.fit_pending = true;
                    if self.area.get().size.width > px(0.) {
                        self.fit();
                    }
                }
            }
            // The page keeps the last graph on screen with the error over it.
            Err(err) => self.error = Some(err),
        }
        cx.notify();
    }

    /// Selects the node or symbol of that name, as a click on its dot does.
    pub fn select(&mut self, name: Option<&str>, cx: &mut Context<Self>) {
        let of = |g: &Rc<Graph>, name: &str| {
            let node = g.nodes.iter().position(|n| n.name == name).map(Item::Node);
            node.or_else(|| g.map.named(name).first().map(|&i| Item::Symbol(i)))
        };
        self.selected = name.and_then(|name| self.graph.as_ref().and_then(|g| of(g, name)));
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

    fn size(&self) -> (f32, f32) {
        let size = self.area.get().size;
        (size.width.into(), size.height.into())
    }

    fn fit(&mut self) {
        let (width, height) = self.size();
        let extent = self.graph.as_ref().map_or([0.; 4], |g| g.extent());
        self.camera = Camera::fit(extent, width, height);
        self.fit_pending = false;
        self.moved = false;
    }

    /// Selects an item from a list, and brings its dot into view.
    fn show(&mut self, item: Item, cx: &mut Context<Self>) {
        self.selected = Some(item);
        let dot = self
            .graph
            .as_ref()
            .and_then(|g| g.plan.of.get(&item).map(|&d| g.plan.dots[d].clone()));
        if let Some(d) = dot {
            let (width, height) = self.size();
            let k = self.camera.k.max(1.);
            self.camera = Camera {
                k,
                x: width / 2. - d.x * k,
                y: height / 2. - d.y * k,
            };
            self.moved = true;
        }
        cx.notify();
    }

    fn open(&self, file: &str, line: u32, cx: &mut Context<Self>) {
        let tab = Tab::file(&self.ws, file);
        self.tabs.update(cx, |tabs, cx| tabs.go(tab, Some(line), cx));
    }

    /// What the search finds, nodes first.
    fn found(&self, cx: &App) -> (Vec<Item>, bool) {
        let query = self.query.read(cx).value().to_string();
        let asked = !query.trim().is_empty();
        let Some(g) = self.graph.as_ref().filter(|_| asked) else {
            return (vec![], asked);
        };
        let nodes = filter_nodes(&g.nodes, &query).into_iter().map(Item::Node);
        // The list is for a name in mind: only what holds every word, where a session's find also gives what holds some.
        let symbols = g.map.find(&query, true).into_iter().map(Item::Symbol);
        (nodes.chain(symbols).collect(), true)
    }

    /// The dot under a place in the area, or close enough to press.
    fn dot_at(&self, at: Point<Pixels>) -> Option<usize> {
        let at = at - self.area.get().origin;
        let c = self.camera;
        let (x, y) = ((f32::from(at.x) - c.x) / c.k, (f32::from(at.y) - c.y) / c.k);
        let dots = &self.graph.as_ref()?.plan.dots;
        let far = |d: &Dot| (d.x - x).hypot(d.y - y) - d.r;
        (0..dots.len())
            .filter(|&i| far(&dots[i]) * c.k <= 4.)
            .min_by(|&a, &b| far(&dots[a]).total_cmp(&far(&dots[b])))
    }

    /// The dots that stand out: the selected one with those it is tied to, or what the search found.
    fn lit(&self, g: &Graph, found: Option<&[Item]>) -> Option<HashSet<usize>> {
        if let Some(d) = self.selected.and_then(|item| g.plan.of.get(&item)) {
            let ties = g.plan.edges.iter().filter(|(a, b)| a == d || b == d);
            return Some(ties.flat_map(|&(a, b)| [a, b]).chain([*d]).collect());
        }
        found.map(|f| f.iter().filter_map(|item| g.plan.of.get(item)).copied().collect())
    }

    fn scene(&self, tk: &Tokens, g: &Graph, found: Option<&[Item]>) -> Scene {
        let (width, height) = self.size();
        let Camera { x, y, k } = self.camera;
        let at = |d: &Dot| (x + d.x * k, y + d.y * k);
        let seen = |(sx, sy): (f32, f32), r: f32| sx + r > 0. && sx - r < width && sy + r > 0. && sy - r < height;
        let lit = self.lit(g, found);
        let is_lit = |d: usize| lit.as_ref().is_none_or(|l| l.contains(&d));
        let selected = self.selected.and_then(|item| g.plan.of.get(&item).copied());
        let mut scene = Scene::default();

        for c in &g.plan.groups {
            let (sx, sy, r) = (x + c.x * k, y + c.y * k, c.r * k);
            if seen((sx, sy), r) {
                scene.circles.push((sx, sy, r));
            }
        }
        for &(a, b, w) in g.plan.ties.iter().take(if k < NEAR { MAX_TIES } else { 0 }) {
            let middle = |i: usize| (x + g.plan.groups[i].x * k, y + g.plan.groups[i].y * k);
            scene
                .ties
                .push(([middle(a), middle(b)], (w.sqrt() * 0.4).clamp(0.6, 3.)));
        }
        for &(a, b) in &g.plan.edges {
            let (from, to) = (at(&g.plan.dots[a]), at(&g.plan.dots[b]));
            let on = selected == Some(a) || selected == Some(b) || self.hovered == Some(a) || self.hovered == Some(b);
            if !on && k < NEAR && g.plan.group_of[a] != g.plan.group_of[b] {
                continue;
            }
            let list = if on { &mut scene.lit_lines } else { &mut scene.lines };
            let both_out = |p: fn((f32, f32)) -> f32, most: f32| p(from).max(p(to)) < 0. || p(from).min(p(to)) > most;
            if list.len() < MAX_EDGES && !both_out(|p| p.0, width) && !both_out(|p| p.1, height) {
                list.push([from, to]);
            }
        }
        let color = |item: Item| match item {
            Item::Node(i) if is_stale(&g.nodes[i]) => tk.warn,
            Item::Node(_) => tk.foreground,
            Item::Symbol(i) => match g.map.symbols[i].kind.as_str() {
                "file" => tk.muted_foreground,
                kind if is_code_type(kind) => tk.code_type,
                _ => tk.code_title,
            },
        };
        for (i, d) in g.plan.dots.iter().enumerate() {
            let (place, r) = (at(d), (d.r * k).max(1.5));
            if seen(place, r) {
                let (fill, on) = (color(d.item), selected == Some(i) || self.hovered == Some(i));
                let fill = if is_lit(i) || on { fill } else { fill.opacity(0.15) };
                scene.dots.push((
                    place.0,
                    place.1,
                    r,
                    fill,
                    if on { tk.foreground } else { tk.background },
                ));
            }
        }
        self.name_dots(tk, g, &is_lit, lit.is_some(), &mut scene);
        scene
    }

    /// The names that fit: the one pointed at, the groups, then the largest dots, each where it covers no other.
    fn name_dots(&self, tk: &Tokens, g: &Graph, is_lit: &dyn Fn(usize) -> bool, some_lit: bool, scene: &mut Scene) {
        let (width, height) = self.size();
        let Camera { x, y, k } = self.camera;
        let mut taken: Vec<[f32; 4]> = Vec::new();
        // The dots that stand out: a name covers only those much smaller than its own dot.
        let dots: Vec<([f32; 4], f32)> = (g.plan.dots.iter().enumerate())
            .filter(|(i, _)| is_lit(*i))
            .map(|(_, d)| (x + d.x * k, y + d.y * k, d.r * k))
            .filter(|(x, y, r)| x + r > 0. && x - r < width && y + r > 0. && y - r < height)
            .map(|(x, y, r)| ([x - r, y - r, x + r, y + r], r))
            .collect();
        let mut put = |left: f32, middle: f32, name: String, color: Hsla, over: bool, own: f32, names: &mut Vec<_>| {
            let wide = name.chars().count() as f32 * NAME_PX * 0.62;
            let b = [
                left - 2.,
                middle - NAME_PX * 0.7,
                left + wide + 2.,
                middle + NAME_PX * 0.7,
            ];
            let out = b[2] < 0. || b[0] > width || b[3] < 0. || b[1] > height;
            let hit = |t: &[f32; 4]| b[0] < t[2] && t[0] < b[2] && b[1] < t[3] && t[1] < b[3];
            let covers = || dots.iter().any(|(t, r)| *r > own * 0.6 && hit(t));
            if !out && (over || !taken.iter().any(hit) && !covers()) {
                taken.push(b);
                names.push((left, middle, name, color, over));
            }
        };
        let beside = |d: &Dot| (x + (d.x + d.r) * k + 5., y + d.y * k);
        let selected = self.selected.and_then(|item| g.plan.of.get(&item).copied());
        let pointed: Vec<usize> = self.hovered.into_iter().chain(selected).collect();
        for &i in &pointed {
            let (left, middle) = beside(&g.plan.dots[i]);
            put(
                left,
                middle,
                g.name(g.plan.dots[i].item),
                tk.foreground,
                true,
                f32::MAX,
                &mut scene.names,
            );
        }
        // A group's name sits on top of its circle, once the circle has room for it.
        for c in g.plan.groups.iter().filter(|c| c.dots > 1 && !some_lit) {
            let half = c.name.chars().count() as f32 * NAME_PX * 0.31;
            if c.r * k > half.min(34.) {
                let (left, middle) = (x + c.x * k - half, y + (c.y - c.r) * k);
                put(
                    left,
                    middle,
                    c.name.clone(),
                    tk.foreground,
                    false,
                    f32::MAX,
                    &mut scene.names,
                );
            }
        }
        let mut order: Vec<usize> = (0..g.plan.dots.len())
            .filter(|&i| is_lit(i) && !pointed.contains(&i))
            .collect();
        let is_node = |i: usize| matches!(g.plan.dots[i].item, Item::Node(_));
        order.sort_by(|&a, &b| {
            let by = |i: usize| (is_node(i), g.plan.dots[i].r);
            by(b).0.cmp(&by(a).0).then(by(b).1.total_cmp(&by(a).1))
        });
        for i in order {
            if scene.names.len() >= MAX_NAMES {
                break;
            }
            let d = &g.plan.dots[i];
            if some_lit || is_node(i) || d.r * k >= 4.5 {
                let (left, middle) = beside(d);
                let (color, own) = if is_node(i) {
                    (tk.foreground, f32::MAX)
                } else {
                    (tk.muted_foreground, d.r * k)
                };
                put(left, middle, g.name(d.item), color, false, own, &mut scene.names);
            }
        }
    }

    /// The picture: circles under, then links, dots and names.
    fn plot(&self, ui: &Ui, g: &Graph, found: Option<&[Item]>, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = ui.tk;
        let scene = self.scene(&tk, g, found);
        let faint = self.selected.is_some() || found.is_some();
        let area = self.area.clone();
        let this = cx.weak_entity();
        canvas(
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
            move |_, origin, window, cx| {
                let round = |x: f32, y: f32, r: f32| {
                    Bounds::new(origin + point(px(x - r), px(y - r)), size(px(r * 2.), px(r * 2.)))
                };
                for &([a, b], wide) in &scene.ties {
                    let mut path = gpui_kit::PathBuilder::stroke(px(wide));
                    path.move_to(origin + point(px(a.0), px(a.1)));
                    path.line_to(origin + point(px(b.0), px(b.1)));
                    if let Ok(path) = path.build() {
                        window.paint_path(path, tk.border);
                    }
                }
                for &(x, y, r) in &scene.circles {
                    let edge = BorderStyle::Solid;
                    window.paint_quad(quad(round(x, y, r), px(r), tk.surface, px(1.), tk.border, edge));
                }
                let quiet = tk.muted_foreground.opacity(if faint { 0.1 } else { 0.3 });
                for (lines, color) in [(&scene.lines, quiet), (&scene.lit_lines, tk.foreground.opacity(0.7))] {
                    // One path for all: a path each is slow, and where they cross they would add up.
                    let mut path = gpui_kit::PathBuilder::stroke(px(1.));
                    for [a, b] in lines {
                        path.move_to(origin + point(px(a.0), px(a.1)));
                        path.line_to(origin + point(px(b.0), px(b.1)));
                    }
                    if let Some(path) = path.build().ok().filter(|_| !lines.is_empty()) {
                        window.paint_path(path, color);
                    }
                }
                for &(x, y, r, fill, ring) in &scene.dots {
                    let edge = BorderStyle::Solid;
                    let r = r + 1.;
                    window.paint_quad(quad(round(x, y, r), px(r), fill, px(1.), ring, edge));
                }
                for (left, middle, name, color, over) in scene.names.iter().rev() {
                    let run = TextRun {
                        len: name.len(),
                        font: font(fonts::MONO),
                        color: *color,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let line = window
                        .text_system()
                        .shape_line(name.clone().into(), px(NAME_PX), &[run], None);
                    let high = px(NAME_PX * 1.4);
                    let at = origin + point(px(*left), px(*middle) - high / 2.);
                    let back = Bounds::new(at - point(px(3.), px(1.)), size(line.width + px(6.), high + px(2.)));
                    let shade = if *over { tk.popover } else { tk.background.opacity(0.8) };
                    window.paint_quad(fill(back, shade).corner_radii(px(4.)));
                    line.paint(at, high, TextAlign::Left, None, window, cx).ok();
                }
            },
        )
        .absolute()
        .size_full()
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

    /// One line of a list: a name, and what is quieter at its end.
    fn row(ui: &Ui, id: impl Into<ElementId>, name: String, end: String) -> Stateful<Div> {
        let tk = ui.tk;
        div()
            .id(id)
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
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(name),
            )
            .child(
                div()
                    .flex_none()
                    .ml_auto()
                    .max_w(ui.r(11.))
                    .overflow_hidden()
                    // The line is at the end of a long place.
                    .text_ellipsis_start()
                    .whitespace_nowrap()
                    .text_color(tk.muted_foreground)
                    .child(end),
            )
    }

    /// The mark of what an item is, in the color of its dot.
    fn swatch(ui: &Ui, color: Hsla) -> Div {
        div().flex_none().size(ui.r(0.5)).rounded_full().bg(color)
    }

    fn items(&self, ui: &Ui, id: &'static str, rows: Vec<(Item, String)>, cx: &mut Context<Self>) -> Div {
        let Some(g) = self.graph.clone() else { return div() };
        let more = rows.len().saturating_sub(MAX_ROWS);
        let rows = rows.into_iter().take(MAX_ROWS).enumerate().map(|(i, (item, end))| {
            let stale = matches!(item, Item::Node(n) if is_stale(&g.nodes[n]));
            Self::row(ui, (id, i), g.name(item), end)
                .when(stale, |d| d.text_color(ui.tk.warn))
                .on_click(cx.listener(move |this, _, _, cx| this.show(item, cx)))
        });
        div().flex().flex_col().children(rows).when(more > 0, |d| {
            let text = ui.tp("graph.more", &[("count", (more as u64).into())]);
            let line = div().px(ui.r(0.375)).py(ui.r(0.25)).text(ui, Size::Xs);
            d.child(line.text_color(ui.tk.muted_foreground).child(text))
        })
    }

    fn place(
        &self,
        ui: &Ui,
        i: usize,
        file: &str,
        (from, to): (u32, u32),
        stale: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let tk = ui.tk;
        let range = if to > from {
            format!("{from}–{to}")
        } else {
            from.to_string()
        };
        let path = file.to_owned();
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
            .when(stale, |d| d.text_color(tk.warn))
            .tip(file.to_owned())
            .on_click(cx.listener(move |this, _, _, cx| this.open(&path, from, cx)))
            .child(file_icon(&tk, file, ui.r(0.875)))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    // The file's own name is at the end of a long path.
                    .text_ellipsis_start()
                    .child(file.to_owned()),
            )
            .child(div().flex_none().ml_auto().text_color(tk.muted_foreground).child(range))
    }

    fn knowledge(ui: &Ui, node: &GraphNode) -> Div {
        let tk = ui.tk;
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
            }))
    }

    fn head(&self, ui: &Ui, name: String, cx: &mut Context<Self>) -> Div {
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
                    .child(icon("arrow-left", ui.r(1.), ui.tk.foreground)),
            )
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .mono(ui, Size::Sm)
                    .medium()
                    .child(name),
            )
    }

    fn node_details(&self, ui: &Ui, g: &Graph, i: usize, cx: &mut Context<Self>) -> Div {
        let node = &g.nodes[i];
        let tk = ui.tk;
        let to: Vec<(Item, String)> = node
            .links
            .iter()
            .filter_map(|l| g.nodes.iter().position(|n| n.name == *l))
            .map(|n| (Item::Node(n), String::new()))
            .collect();
        let gone: Vec<&String> = node
            .links
            .iter()
            .filter(|l| !g.nodes.iter().any(|n| n.name == **l))
            .collect();
        let from: Vec<(Item, String)> = (0..g.nodes.len())
            .filter(|&n| g.nodes[n].links.contains(&node.name))
            .map(|n| (Item::Node(n), String::new()))
            .collect();
        let held: Vec<(Item, String)> = g
            .map
            .covered(node)
            .into_iter()
            .map(|s| (Item::Symbol(s), line_of(g, s)))
            .collect();
        div()
            .flex()
            .flex_col()
            .gap(ui.r(1.))
            .child(self.head(ui, node.name.clone(), cx))
            .when(is_stale(node), |d| {
                d.child(div().text(ui, Size::Xs).text_color(tk.warn).child(ui.t("graph.stale")))
            })
            .when(!node.knowledge.is_empty(), |d| {
                d.child(Self::section(ui, ui.t("graph.knows"), Self::knowledge(ui, node)))
            })
            .when(!node.spans.is_empty(), |d| {
                let spans = node.spans.iter().enumerate();
                let spans: Vec<_> = spans
                    .map(|(n, s)| self.place(ui, n, &s.file, (s.from, s.to), s.stale == Some(true), cx))
                    .collect();
                d.child(Self::section(
                    ui,
                    ui.t("graph.where"),
                    div().flex().flex_col().children(spans),
                ))
            })
            .when(!held.is_empty(), |d| {
                d.child(Self::section(
                    ui,
                    ui.t("graph.symbols"),
                    self.items(ui, "graph-held", held, cx),
                ))
            })
            .when(!node.links.is_empty(), |d| {
                let gone = gone.into_iter().map(|name| {
                    let id = SharedString::from(format!("no-node-{name}"));
                    let tip = ui.tp("graph.noNode", &[("name", name.as_str().into())]);
                    Self::row(ui, id, format!("{name}?"), String::new())
                        .cursor_default()
                        .text_color(tk.muted_foreground)
                        .tip(tip)
                });
                let gone: Vec<_> = gone.collect();
                d.child(Self::section(
                    ui,
                    ui.t("graph.links"),
                    self.items(ui, "graph-to", to, cx).children(gone),
                ))
            })
            .when(!from.is_empty(), |d| {
                d.child(Self::section(
                    ui,
                    ui.t("graph.linkedFrom"),
                    self.items(ui, "graph-from", from, cx),
                ))
            })
    }

    fn symbol_details(&self, ui: &Ui, g: &Graph, i: usize, cx: &mut Context<Self>) -> Div {
        let s: &Symbol = &g.map.symbols[i];
        let tk = ui.tk;
        // What it calls is told by where that is defined, and what calls it by where the call is.
        let defined = |links: &[Link]| -> Vec<(Item, String)> {
            links.iter().map(|l| (Item::Symbol(l.to), line_of(g, l.to))).collect()
        };
        let by = |test: bool| -> Vec<(Item, String)> {
            let from = g.used_by[i].iter().filter(|l| g.map.symbols[l.to].test == test);
            from.map(|l| {
                (
                    Item::Symbol(l.to),
                    format!("{}:{}", short_file(&g.map.symbols[l.to].file), l.line),
                )
            })
            .collect()
        };
        // A file says nothing itself: what is in it does.
        let holds = |p: usize| g.map.symbols[p].parent == Some(i) && g.map.symbols[p].kind != "module";
        let inside: Vec<(Item, String)> = (0..g.map.symbols.len())
            .filter(|&p| holds(p))
            .map(|p| (Item::Symbol(p), g.map.symbols[p].from.to_string()))
            .collect();
        let lists = [
            ("graph.inside", "graph-inside", inside),
            ("graph.usedBy", "graph-used-by", by(false)),
            ("graph.calls", "graph-calls", defined(&s.calls)),
            ("graph.uses", "graph-uses", defined(&s.uses)),
            ("graph.inTests", "graph-in-tests", by(true)),
        ];
        let lists: Vec<Div> = lists
            .into_iter()
            .filter(|(_, _, rows)| !rows.is_empty())
            .map(|(title, id, rows)| {
                let title = format!("{} · {}", ui.t(title), rows.len());
                Self::section(ui, title.into(), self.items(ui, id, rows, cx))
            })
            .collect();
        let known: Vec<Div> = g
            .known(i)
            .into_iter()
            .map(|n| {
                let link = self.items(ui, "graph-known", vec![(Item::Node(n), String::new())], cx);
                div()
                    .child(link)
                    .child(div().px(ui.r(0.375)).child(Self::knowledge(ui, &g.nodes[n])))
            })
            .collect();
        let place = self.place(ui, 0, &s.file, (s.from, s.to), false, cx);
        div()
            .flex()
            .flex_col()
            .gap(ui.r(1.))
            .child(self.head(ui, s.full(), cx))
            .when(!s.sig.is_empty(), |d| {
                d.child(
                    div()
                        .rounded(ui.radius(0.8))
                        .border_1()
                        .border_color(tk.border)
                        .bg(tk.surface)
                        .px(ui.r(0.625))
                        .py(ui.r(0.5))
                        .mono(ui, Size::Xs)
                        .child(s.sig.clone()),
                )
            })
            .when(!s.doc.is_empty(), |d| d.child(div().relaxed(ui).child(s.doc.clone())))
            .child(Self::section(ui, ui.t("graph.where"), place))
            .when(!known.is_empty(), |d| {
                d.child(Self::section(
                    ui,
                    ui.t("graph.known"),
                    div().flex().flex_col().gap(ui.r(0.5)).children(known),
                ))
            })
            .children(lists)
            .children(g.map.unsure.get(&s.name).map(|n| {
                let text = ui.tp(
                    "graph.unsure",
                    &[("count", u64::from(*n).into()), ("name", s.name.as_str().into())],
                );
                div().text(ui, Size::Xs).text_color(tk.muted_foreground).child(text)
            }))
    }

    /// With nothing picked or searched: how much there is, the nodes, and the groups to go to.
    fn overview(&self, ui: &Ui, g: &Graph, cx: &mut Context<Self>) -> Div {
        let tk = ui.tk;
        let files = g.map.symbols.iter().filter(|s| s.kind == "file").count();
        let count = |n: usize| fstack_core::Param::from(n as u64);
        let total = ui.tp(
            "graph.total",
            &[("symbols", count(g.map.symbols.len() - files)), ("files", count(files))],
        );
        let nodes: Vec<(Item, String)> = (0..g.nodes.len()).map(|n| (Item::Node(n), String::new())).collect();
        let groups = g.plan.groups.iter().filter(|c| c.dots > 1).take(MAX_ROWS).enumerate();
        let groups: Vec<_> = groups
            .map(|(i, c)| {
                let (x, y, r) = (c.x, c.y, c.r);
                Self::row(ui, ("graph-group", i), c.name.clone(), c.dots.to_string()).on_click(cx.listener(
                    move |this, _, _, cx| {
                        let (width, height) = this.size();
                        this.camera = Camera::fit([x - r, y - r, x + r, y + r], width, height);
                        this.moved = true;
                        cx.notify();
                    },
                ))
            })
            .collect();
        let quiet = |text: SharedString| {
            div()
                .px(ui.r(0.375))
                .text(ui, Size::Xs)
                .text_color(tk.muted_foreground)
                .child(text)
        };
        div()
            .flex()
            .flex_col()
            .gap(ui.r(1.))
            .child(div().child(quiet(total)).when(g.plan.left_out > 0, |d| {
                d.child(quiet(ui.tp("graph.leftOut", &[("count", count(g.plan.left_out))])))
            }))
            .child(if nodes.is_empty() {
                Self::section(ui, ui.t("graph.nodes"), quiet(ui.t("graph.noNodes")))
            } else {
                let title = format!("{} · {}", ui.t("graph.nodes"), nodes.len());
                Self::section(ui, title.into(), self.items(ui, "graph-row", nodes, cx))
            })
            .when(!groups.is_empty(), |d| {
                d.child(Self::section(
                    ui,
                    ui.t("graph.groups"),
                    div().flex().flex_col().children(groups),
                ))
            })
    }

    fn results(&self, ui: &Ui, g: &Graph, found: &[Item], cx: &mut Context<Self>) -> Div {
        let rows: Vec<(Item, String)> = found
            .iter()
            .map(|&item| match item {
                Item::Symbol(i) => (item, line_of(g, i)),
                Item::Node(_) => (item, ui.t("graph.node").to_string()),
            })
            .collect();
        let title = if rows.is_empty() {
            ui.t("graph.none")
        } else {
            ui.tp("graph.count", &[("count", (rows.len() as u64).into())])
        };
        Self::section(ui, title, self.items(ui, "graph-found", rows, cx))
    }

    /// What the colors of the dots say.
    fn legend(ui: &Ui) -> Div {
        let tk = ui.tk;
        let marks = [
            ("graph.function", tk.code_title),
            ("graph.type", tk.code_type),
            ("graph.file", tk.muted_foreground),
            ("graph.node", tk.foreground),
        ];
        let card = div()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(ui.r(0.75))
            .gap_y(ui.r(0.25))
            .rounded(ui.radius(0.8))
            .border_1()
            .border_color(tk.border)
            .bg(tk.background)
            .px(ui.r(0.625))
            .py(ui.r(0.375))
            .text(ui, Size::Xs)
            .text_color(tk.muted_foreground)
            .children(marks.map(|(key, color)| {
                let mark = Self::swatch(ui, color);
                div()
                    .flex()
                    .items_center()
                    .gap(ui.r(0.375))
                    .child(mark)
                    .child(ui.t(key))
            }));
        div()
            .absolute()
            .bottom(ui.r(0.75))
            .left(ui.r(0.75))
            .right(ui.r(0.75))
            .flex()
            .child(card)
    }
}

fn line_of(g: &Graph, i: usize) -> String {
    let s = &g.map.symbols[i];
    format!("{}:{}", short_file(&s.file), s.from)
}

impl Render for GraphView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Ui::new(window, cx);
        let tk = ui.tk;
        let (found, asked) = self.found(cx);
        let found = asked.then_some(found);
        let graph = self.graph.clone();
        let empty = graph.as_ref().is_some_and(|g| g.plan.dots.is_empty());
        let note =
            |text: SharedString, color: Hsla| div().p(ui.r(1.)).text(&ui, Size::Xs).text_color(color).child(text);
        let main = div()
            .id("graph-area")
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .when(self.hovered.is_some(), |d| d.cursor_pointer())
            .on_scroll(cx.listener(|this, e: &ScrollEvent, window, cx| {
                let at = e.position - this.area.get().origin;
                let dy: f32 = e.delta.pixel_delta(window.line_height()).y.into();
                this.camera = this.camera.zoom(at.x.into(), at.y.into(), (dy * 0.0015).exp());
                this.moved = true;
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, _| this.drag = Some((e.position, false))),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                let Some((from, dragged)) = this.drag.filter(|_| e.pressed_button == Some(MouseButton::Left)) else {
                    this.drag = None;
                    let over = this.dot_at(e.position);
                    if over != this.hovered {
                        this.hovered = over;
                        cx.notify();
                    }
                    return;
                };
                let by = e.position - from;
                // A hand that shakes on a click does not drag.
                if !dragged && f32::from(by.x).hypot(by.y.into()) < 4. {
                    return;
                }
                this.drag = Some((e.position, true));
                this.camera.x += f32::from(by.x);
                this.camera.y += f32::from(by.y);
                this.moved = true;
                cx.notify();
            }))
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                if !over && this.hovered.take().is_some() {
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, e: &MouseUpEvent, _, cx| {
                    if matches!(this.drag.take(), Some((_, false))) {
                        let picked = this.dot_at(e.position);
                        let item = this.graph.as_ref().and_then(|g| picked.map(|d| g.plan.dots[d].item));
                        this.selected = item.filter(|item| this.selected != Some(*item));
                        cx.notify();
                    }
                }),
            )
            .when(graph.is_none() && self.error.is_none(), |d| {
                d.child(note(ui.t("files.loading"), tk.muted_foreground))
            })
            .children(self.error.as_ref().map(|err| note(err.text(ui.locale).into(), tk.bad)))
            .when(empty, |d| {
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
                                .child(ui.t("graph.empty")),
                        ),
                )
            })
            .when_some(graph.clone().filter(|_| !empty), |d, g| {
                d.child(self.plot(&ui, &g, found.as_deref(), cx))
                    .child(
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
                    .child(Self::legend(&ui))
            });
        let panel = graph.filter(|_| !empty).map(|g| match (self.selected, &found) {
            (Some(Item::Node(i)), _) => self.node_details(&ui, &g, i, cx),
            (Some(Item::Symbol(i)), _) => self.symbol_details(&ui, &g, i, cx),
            (None, Some(found)) => self.results(&ui, &g, found, cx),
            (None, None) => self.overview(&ui, &g, cx),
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
                        div().p(ui.r(0.75)).text(&ui, Size::Sm).children(panel),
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
    use super::{Camera, Graph, GraphView, HOME, Item};
    use fstack_core::GraphNode;
    use fstack_folder::symbols::CodeMap;
    use gpui_kit::{
        AppContext as _, Modifiers, MouseButton, TestAppContext, VisualTestContext, WindowHandle, point, px,
    };

    #[test]
    fn fit_puts_the_whole_picture_in_view_and_never_zooms_past_one_and_a_half() {
        // 452 across and 24 on each side, so 250px takes half of it.
        let c = Camera::fit([0., 0., 452., 100.], 250., 600.);
        assert_eq!(c.k, 0.5);
        for x in [0., 452.] {
            assert!((0. ..=250.).contains(&(c.x + x * c.k)));
        }
        assert_eq!(Camera::fit([0., 0., 1., 1.], 2000., 2000.).k, 1.5);
        assert_eq!(Camera::fit([0.; 4], 800., 600.), HOME);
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

    fn view(cx: &mut TestAppContext) -> WindowHandle<GraphView> {
        cx.update(|cx| {
            crate::init(cx);
            crate::prefs::init(crate::prefs::Prefs::default(), None, cx);
        });
        let data = tempfile::tempdir().unwrap();
        let env = crate::backend::Env::offline(data.path().to_path_buf(), data.path().join("home")).unwrap();
        let tabs = cx.new(|_| crate::tabs::Tabs::new(None));
        cx.add_window(|window, cx| GraphView::new(env, "w", tabs, window, cx))
    }

    fn read(window: WindowHandle<GraphView>, cx: &mut TestAppContext, nodes: Vec<GraphNode>, map: CodeMap) {
        window
            .update(cx, |v, _, cx| v.set_graph(Ok(Graph::new((nodes, map))), cx))
            .unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    fn some(n: usize) -> Vec<GraphNode> {
        let node = |i| GraphNode {
            name: format!("node-{i}"),
            knowledge: Vec::new(),
            spans: Vec::new(),
            links: Vec::new(),
        };
        (0..n).map(node).collect()
    }

    #[gpui_kit::test]
    fn a_new_picture_is_fitted_to_the_view_until_the_person_moves_it(cx: &mut TestAppContext) {
        let window = view(cx);
        let cameras = |cx: &mut TestAppContext| {
            let both = |v: &GraphView| {
                let (width, height) = v.size();
                (v.camera, Camera::fit(v.graph.as_ref().unwrap().extent(), width, height))
            };
            window.read_with(cx, |v, _| both(v)).unwrap()
        };
        for n in [2, 40] {
            read(window, cx, some(n), CodeMap::default());
            let (camera, fitted) = cameras(cx);
            assert_eq!(camera, fitted);
            assert_ne!(camera, HOME);
        }
        window
            .update(cx, |v, _, _| {
                v.camera.x += 50.;
                v.moved = true;
            })
            .unwrap();
        read(window, cx, some(40), CodeMap::default());
        let (camera, fitted) = cameras(cx);
        assert_eq!(camera.x, fitted.x + 50.);
    }

    #[gpui_kit::test]
    fn a_dot_is_picked_by_a_click_and_stays_picked_when_the_code_moves(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("cart.ts");
        std::fs::write(&file, "function sum() {}\nfunction total() { sum(); }\n").unwrap();
        let window = view(cx);
        read(window, cx, some(1), fstack_folder::symbols::read(folder.path()));
        let place = window
            .read_with(cx, |v, _| {
                let g = v.graph.as_ref().unwrap();
                let d = &g.plan.dots[g.plan.of[&Item::Symbol(g.map.named("total")[0])]];
                v.area.get().origin + point(px(v.camera.x + d.x * v.camera.k), px(v.camera.y + d.y * v.camera.k))
            })
            .unwrap();
        let mut on = VisualTestContext::from_window(window.into(), cx);
        let hovered = |on: &VisualTestContext| window.read_with(on, |v, _| v.hovered.is_some()).unwrap();
        on.simulate_mouse_move(place, None, Modifiers::default());
        assert!(hovered(&on));
        let panel = window.read_with(&on, |v, _| v.area.get().top_right()).unwrap() + point(px(20.), px(200.));
        on.simulate_mouse_move(panel, None, Modifiers::default());
        assert!(!hovered(&on), "off the picture");
        on.simulate_click(place, Modifiers::default());
        let picked = |cx: &mut TestAppContext| {
            let name = |v: &GraphView| v.selected.map(|item| v.graph.as_ref().unwrap().name(item));
            window.read_with(cx, |v, _| name(v)).unwrap()
        };
        assert_eq!(picked(cx).as_deref(), Some("total"));

        std::fs::write(
            &file,
            "// note\nfunction first() {}\nfunction sum() {}\nfunction total() { sum(); }\n",
        )
        .unwrap();
        read(window, cx, some(1), fstack_folder::symbols::read(folder.path()));
        assert_eq!(picked(cx).as_deref(), Some("total"));

        // A drag moves the picture and picks nothing.
        let camera = window.read_with(cx, |v, _| v.camera).unwrap();
        let mut on = VisualTestContext::from_window(window.into(), cx);
        on.simulate_mouse_down(place, MouseButton::Left, Modifiers::default());
        on.simulate_mouse_move(place + point(px(30.), px(0.)), MouseButton::Left, Modifiers::default());
        on.simulate_mouse_up(place + point(px(30.), px(0.)), MouseButton::Left, Modifiers::default());
        assert_eq!(window.read_with(cx, |v, _| v.camera.x).unwrap(), camera.x + 30.);
        assert_eq!(picked(cx).as_deref(), Some("total"));
    }
}

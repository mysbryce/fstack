//! The picture of the code graph: which symbols and nodes are dots, the groups they fall into, and where each one sits.

use fstack_core::GraphNode;
use fstack_folder::symbols::CodeMap;
use std::collections::{BTreeMap, HashMap, HashSet};

/// A larger picture says less, and drags.
const MAX_DOTS: usize = 2500;
/// The room between the circles of two groups.
const GAP: f32 = 14.;

/// What a dot stands for, by its place in the graph's own list.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Item {
    Node(usize),
    Symbol(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Dot {
    pub item: Item,
    pub x: f32,
    pub y: f32,
    pub r: f32,
}

/// Code that calls itself more than it calls the rest, drawn as a circle.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub name: String,
    pub dots: usize,
    pub x: f32,
    pub y: f32,
    pub r: f32,
}

#[derive(Debug, Default, PartialEq)]
pub struct Plan {
    pub dots: Vec<Dot>,
    /// Pairs of dots, those between the largest first.
    pub edges: Vec<(usize, usize)>,
    pub groups: Vec<Group>,
    /// Groups that use each other, with how many links there are, the most first.
    pub ties: Vec<(usize, usize, f32)>,
    pub of: HashMap<Item, usize>,
    /// The group of each dot.
    pub group_of: Vec<usize>,
    /// Symbols that would be dots if there were room.
    pub left_out: usize,
}

/// Places the files, types and functions of the code with the nodes sessions keep. Tests are left out: they call
/// everything, and would pull it all into one heap.
pub fn plan(nodes: &[GraphNode], map: &CodeMap) -> Plan {
    let symbols = &map.symbols;
    let mut degree: Vec<usize> = map.used_by().iter().map(Vec::len).collect();
    for (i, s) in symbols.iter().enumerate() {
        degree[i] += s.calls.len();
    }
    let drawn = |i: usize| !symbols[i].test && !matches!(symbols[i].kind.as_str(), "module" | "constant" | "field");
    let mut chosen: Vec<usize> = (0..symbols.len())
        .filter(|&i| drawn(i) && symbols[i].kind != "file")
        .collect();
    let left_out = chosen.len().saturating_sub(MAX_DOTS);
    chosen.sort_by_key(|&i| (std::cmp::Reverse(degree[i]), i));
    chosen.truncate(MAX_DOTS);
    // The file of each one is there too, and holds it.
    let files: HashSet<&str> = chosen.iter().map(|&i| symbols[i].file.as_str()).collect();
    chosen
        .extend((0..symbols.len()).filter(|&i| symbols[i].kind == "file" && files.contains(symbols[i].file.as_str())));
    chosen.sort_unstable();

    let items: Vec<Item> = (0..nodes.len())
        .map(Item::Node)
        .chain(chosen.into_iter().map(Item::Symbol))
        .collect();
    let of: HashMap<Item, usize> = items.iter().enumerate().map(|(d, i)| (*i, d)).collect();
    let named: HashMap<&str, usize> = nodes.iter().enumerate().map(|(i, n)| (n.name.as_str(), i)).collect();
    let mut edges: HashSet<(usize, usize)> = HashSet::new();
    let mut join = |a: usize, to: Item| {
        if let Some(&b) = of.get(&to).filter(|b| **b != a) {
            edges.insert((a.min(b), a.max(b)));
        }
    };
    for (d, item) in items.iter().enumerate() {
        match *item {
            Item::Node(i) => {
                for l in nodes[i].links.iter().filter_map(|l| named.get(l.as_str())) {
                    join(d, Item::Node(*l));
                }
                for s in map.covered(&nodes[i]) {
                    join(d, Item::Symbol(s));
                }
            }
            Item::Symbol(i) => {
                // What holds it, past a module that is no dot.
                let mut up = symbols[i].parent;
                while let Some(p) = up.filter(|&p| !of.contains_key(&Item::Symbol(p))) {
                    up = symbols[p].parent.filter(|&next| next != p);
                }
                for to in up
                    .into_iter()
                    .chain(symbols[i].calls.iter().chain(&symbols[i].uses).map(|l| l.to))
                {
                    join(d, Item::Symbol(to));
                }
            }
        }
    }
    let mut edges: Vec<(usize, usize)> = edges.into_iter().collect();
    edges.sort_unstable();

    let radius = |item: &Item| match *item {
        Item::Node(i) => 5. + (nodes[i].knowledge.len() + nodes[i].links.len()).min(6) as f32 * 0.6,
        Item::Symbol(i) => (2.5 + (degree[i] as f32).sqrt() * 0.9).min(12.),
    };
    let mut dots: Vec<Dot> = items
        .iter()
        .map(|item| Dot {
            item: *item,
            x: 0.,
            y: 0.,
            r: radius(item),
        })
        .collect();
    let member = communities(dots.len(), &edges);
    let mut members: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (d, g) in member.iter().enumerate() {
        members.entry(*g).or_default().push(d);
    }
    let mut members: Vec<Vec<usize>> = members.into_values().collect();
    members.sort_by_key(|m| (std::cmp::Reverse(m.len()), m[0]));
    let mut at = vec![0; dots.len()];
    for (g, m) in members.iter().enumerate() {
        m.iter().for_each(|&d| at[d] = g);
    }

    // Each group is laid out alone, and its circle then takes the free place nearest to the groups it is tied to.
    let mut ties: Vec<BTreeMap<usize, f32>> = vec![BTreeMap::new(); members.len()];
    let mut inner: Vec<Vec<(usize, usize)>> = vec![Vec::new(); members.len()];
    let mut place = vec![0; dots.len()];
    members
        .iter()
        .for_each(|m| m.iter().enumerate().for_each(|(p, &d)| place[d] = p));
    for &(a, b) in &edges {
        if at[a] == at[b] {
            inner[at[a]].push((place[a], place[b]));
        } else {
            *ties[at[a]].entry(at[b]).or_default() += 1.;
            *ties[at[b]].entry(at[a]).or_default() += 1.;
        }
    }
    let mut groups: Vec<Group> = Vec::new();
    for (g, m) in members.iter().enumerate() {
        let steps = if m.len() > 300 { 120 } else { 300 };
        let pos = force(m.len(), &inner[g], steps);
        let sizes: Vec<f32> = m.iter().map(|&d| dots[d].r).collect();
        let mut r: f32 = 0.;
        for (&d, (x, y)) in m.iter().zip(fill_circle(&pos, &sizes)) {
            (dots[d].x, dots[d].y) = (x, y);
            r = r.max(x.hypot(y) + dots[d].r);
        }
        let r = r + 8.;
        let (x, y) = free_place(&groups, &ties[g], r);
        for &d in m {
            dots[d].x += x;
            dots[d].y += y;
        }
        groups.push(Group {
            name: name_of(m, &dots, nodes, map, &groups),
            dots: m.len(),
            x,
            y,
            r,
        });
    }
    edges.sort_by(|a, b| {
        let small = |e: &(usize, usize)| dots[e.0].r.min(dots[e.1].r);
        small(b).total_cmp(&small(a)).then(a.cmp(b))
    });
    let mut ties: Vec<(usize, usize, f32)> = ties
        .iter()
        .enumerate()
        .flat_map(|(a, to)| to.iter().filter(move |(b, _)| a < **b).map(move |(&b, &w)| (a, b, w)))
        .collect();
    ties.sort_by(|a, b| b.2.total_cmp(&a.2).then((a.0, a.1).cmp(&(b.0, b.1))));
    let group_of = at;
    Plan {
        dots,
        edges,
        groups,
        ties,
        group_of,
        of,
        left_out,
    }
}

/// `rail/mod.rs`, `core/src/lib.rs`: a file's name, with the folders before it while what there is says nothing.
pub fn short_file(file: &str) -> &str {
    let mut from = file.rfind('/').map_or(0, |i| i + 1);
    let plain = |part: &str| {
        let stem = part.split('.').next().unwrap_or("");
        matches!(stem, "mod" | "lib" | "main" | "index" | "__init__" | "init" | "src")
    };
    while from > 0 && plain(file[from..].split('/').next().unwrap_or("")) {
        from = file[..from - 1].rfind('/').map_or(0, |i| i + 1);
    }
    &file[from..]
}

/// A group goes by the file most of it is in, or the folder when no file has a good part of it. A name another group has
/// gives way to the file, then to the symbol with the most links.
fn name_of(group: &[usize], dots: &[Dot], nodes: &[GraphNode], map: &CodeMap, others: &[Group]) -> String {
    let mut files: BTreeMap<&str, usize> = BTreeMap::new();
    let mut folders: BTreeMap<&str, usize> = BTreeMap::new();
    let mut first = "";
    for &d in group {
        match dots[d].item {
            Item::Node(i) if first.is_empty() => first = &nodes[i].name,
            Item::Node(_) => {}
            Item::Symbol(i) => {
                let file = map.symbols[i].file.as_str();
                *files.entry(file).or_default() += 1;
                *folders
                    .entry(file.rsplit_once('/').map_or(file, |(d, _)| d))
                    .or_default() += 1;
            }
        }
    }
    let most = |of: &BTreeMap<&str, usize>| {
        of.iter()
            .max_by_key(|(name, n)| (**n, std::cmp::Reverse(**name)))
            .map(|(f, n)| (f.to_string(), *n))
    };
    match (most(&files), most(&folders)) {
        (Some((file, n)), Some((folder, _))) => {
            let taken = |name: &str| others.iter().any(|g| g.name == name);
            let name = if n * 3 >= group.len() || folder == file {
                short_file(&file).to_owned()
            } else {
                // `app/src/ui`: a folder's name with the one before it, or it and the one before that for `src`.
                let cut = folder
                    .rfind('/')
                    .map_or(0, |i| folder[..i].rfind('/').map_or(0, |i| i + 1));
                let cut = if folder[cut..].starts_with("src/") {
                    folder[..cut.saturating_sub(1)].rfind('/').map_or(0, |i| i + 1)
                } else {
                    cut
                };
                folder[cut..].to_owned()
            };
            let hub = || {
                let symbols = group.iter().filter_map(|&d| match dots[d].item {
                    Item::Symbol(i) => Some((dots[d].r, map.symbols[i].full())),
                    Item::Node(_) => None,
                });
                symbols.max_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, name)| name)
            };
            [name.clone(), short_file(&file).to_owned()]
                .into_iter()
                .find(|n| !taken(n))
                .or_else(hub)
                .unwrap_or(name)
        }
        _ => first.to_owned(),
    }
}

/// Spreads the dots of a force layout evenly over a circle, each in the direction it had: the force alone leaves strands,
/// and a circle around strands is mostly empty.
fn fill_circle(pos: &[(f64, f64)], sizes: &[f32]) -> Vec<(f32, f32)> {
    let n = pos.len();
    let mean = sizes.iter().sum::<f32>() / n.max(1) as f32;
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| {
        pos[a]
            .0
            .hypot(pos[a].1)
            .total_cmp(&pos[b].0.hypot(pos[b].1))
            .then(a.cmp(&b))
    });
    let mut at = vec![(0., 0.); n];
    for (rank, &i) in order.iter().enumerate() {
        let (angle, out) = (
            pos[i].1.atan2(pos[i].0) as f32,
            (mean * 1.5 + 5.) * (rank as f32).sqrt(),
        );
        at[i] = (out * angle.cos(), out * angle.sin());
    }
    for _ in 0..60 {
        for i in 0..n {
            for j in i + 1..n {
                let (ex, ey) = (at[i].0 - at[j].0, at[i].1 - at[j].1);
                let (far, room) = (ex.hypot(ey).max(0.01), sizes[i] + sizes[j] + 6.);
                if far < room {
                    let by = (room - far) / far / 2.;
                    at[i] = (at[i].0 + ex * by, at[i].1 + ey * by);
                    at[j] = (at[j].0 - ex * by, at[j].1 - ey * by);
                }
            }
        }
    }
    at
}

/// The free place for a circle of radius `r`, nearest to the middle of the circles it is tied to.
fn free_place(taken: &[Group], ties: &BTreeMap<usize, f32>, r: f32) -> (f32, f32) {
    let (mut x, mut y, mut all) = (0., 0., 0.);
    for (g, w) in ties.iter().filter(|(g, _)| **g < taken.len()) {
        x += taken[*g].x * w;
        y += taken[*g].y * w;
        all += w;
    }
    if all > 0. {
        (x, y) = (x / all, y / all);
    }
    let free = |x: f32, y: f32| taken.iter().all(|t| (t.x - x).hypot(t.y - y) >= t.r + r + GAP);
    // A spiral out from there, whose turns are closer than the smallest circle.
    (0..)
        .map(|i| {
            let i = i as f32;
            let out = 9. * i.sqrt();
            (x + out * (i * 2.39996).cos(), y + out * (i * 2.39996).sin())
        })
        .find(|&(x, y)| free(x, y))
        .unwrap_or((x, y))
}

/// Which group each of `n` dots is in, by Louvain's method: each dot moves to the group that holds more of its links than
/// chance would, then the groups do the same as dots, until none moves. The same links always give the same groups.
fn communities(n: usize, edges: &[(usize, usize)]) -> Vec<usize> {
    let mut group: Vec<usize> = (0..n).collect();
    let mut links: Vec<BTreeMap<usize, f64>> = vec![BTreeMap::new(); n];
    for &(a, b) in edges {
        *links[a].entry(b).or_default() += 1.;
        *links[b].entry(a).or_default() += 1.;
    }
    loop {
        let n = links.len();
        let weight: Vec<f64> = links.iter().map(|l| l.values().sum()).collect();
        let all: f64 = weight.iter().sum::<f64>().max(1.);
        let mut at: Vec<usize> = (0..n).collect();
        let mut total = weight.clone();
        for _ in 0..20 {
            let mut moved = false;
            for i in 0..n {
                let mut to: BTreeMap<usize, f64> = BTreeMap::new();
                for (&j, w) in links[i].iter().filter(|(j, _)| **j != i) {
                    *to.entry(at[j]).or_default() += w;
                }
                total[at[i]] -= weight[i];
                let gain = |g: usize| to.get(&g).unwrap_or(&0.) - total[g] * weight[i] / all;
                let (mut best, mut most) = (at[i], gain(at[i]));
                for &g in to.keys() {
                    if gain(g) > most + 1e-9 {
                        (best, most) = (g, gain(g));
                    }
                }
                total[best] += weight[i];
                moved |= best != at[i];
                at[i] = best;
            }
            if !moved {
                break;
            }
        }
        let mut names: BTreeMap<usize, usize> = BTreeMap::new();
        for g in &at {
            let next = names.len();
            names.entry(*g).or_insert(next);
        }
        if names.len() == n {
            return group;
        }
        for g in &mut group {
            *g = names[&at[*g]];
        }
        let mut merged: Vec<BTreeMap<usize, f64>> = vec![BTreeMap::new(); names.len()];
        for (i, l) in links.iter().enumerate() {
            for (&j, w) in l {
                *merged[names[&at[i]]].entry(names[&at[j]]).or_default() += w;
            }
        }
        links = merged;
    }
}

/// Places dots with a force layout: every dot pushes the others away, links pull theirs together, and a weak pull to the
/// middle keeps loose dots near. It starts from a spiral, so the same graph always lands the same way.
// shortcut: every pair is compared each step, quick for a group of some hundred dots; past that, use a Barnes-Hut quadtree.
fn force(n: usize, edges: &[(usize, usize)], steps: u32) -> Vec<(f64, f64)> {
    let (mut x, mut y) = (vec![0.; n], vec![0.; n]);
    for i in 0..n {
        let r = 30. * (i as f64 + 0.5).sqrt();
        x[i] = r * (i as f64 * 2.39996).cos();
        y[i] = r * (i as f64 * 2.39996).sin();
    }
    // The length a link settles at.
    let k = 70.;
    for step in 0..steps {
        let cap = 12. * (1. - f64::from(step) / f64::from(steps)) + 0.3;
        let (mut dx, mut dy) = (vec![0.; n], vec![0.; n]);
        for i in 0..n {
            for j in i + 1..n {
                let (ex, ey) = (x[i] - x[j], y[i] - y[j]);
                let f = (k * k) / (ex * ex + ey * ey).max(1.);
                dx[i] += ex * f;
                dy[i] += ey * f;
                dx[j] -= ex * f;
                dy[j] -= ey * f;
            }
        }
        for &(i, j) in edges {
            let (ex, ey) = (x[i] - x[j], y[i] - y[j]);
            let f = ex.hypot(ey) / k;
            dx[i] -= ex * f;
            dy[i] -= ey * f;
            dx[j] += ex * f;
            dy[j] += ey * f;
        }
        for i in 0..n {
            dx[i] -= x[i] * 0.05;
            dy[i] -= y[i] * 0.05;
            let d = dx[i].hypot(dy[i]);
            let s = if d > cap { cap / d } else { 1. };
            x[i] += dx[i] * s;
            y[i] += dy[i] * s;
        }
    }
    x.into_iter().zip(y).collect()
}

/// Nodes whose name, files or knowledge hold every word.
pub fn filter_nodes(nodes: &[GraphNode], query: &str) -> Vec<usize> {
    let query = query.to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    (0..nodes.len())
        .filter(|&i| {
            let n = &nodes[i];
            let files = n.spans.iter().map(|s| s.file.as_str());
            let text = std::iter::once(n.name.as_str())
                .chain(files)
                .chain(n.knowledge.iter().map(String::as_str))
                .collect::<Vec<_>>()
                .join("\n")
                .to_lowercase();
            words.iter().all(|w| text.contains(w))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fstack_core::GraphSpan;

    fn node(name: &str, links: &[&str], file: &str, know: &str) -> GraphNode {
        GraphNode {
            name: name.into(),
            knowledge: if know.is_empty() { vec![] } else { vec![know.into()] },
            spans: vec![GraphSpan {
                file: file.into(),
                from: 1,
                to: 2,
                head: String::new(),
                tail: String::new(),
                stale: None,
            }],
            links: links.iter().map(|l| (*l).into()).collect(),
        }
    }

    #[test]
    fn linked_dots_settle_closer_than_unlinked_ones_the_same_way_every_time() {
        let pos = force(4, &[(0, 1)], 300);
        let gap = |p: usize, q: usize| (pos[p].0 - pos[q].0).hypot(pos[p].1 - pos[q].1);
        assert!(gap(0, 1) < gap(0, 2));
        assert!(pos.iter().all(|p| p.0.is_finite() && p.1.is_finite()));
        assert_eq!(force(4, &[(0, 1)], 300), pos);
        assert!(force(0, &[], 300).is_empty());
    }

    #[test]
    fn code_that_calls_itself_is_a_group_apart_from_the_rest_with_the_nodes_that_cover_it() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("rail")).unwrap();
        let cart = "function sum() {}\nfunction tax() { sum(); }\nfunction total() { sum(); tax(); }\n";
        let rail = "class Rail {\n  draw() { this.row(); }\n  row() {}\n}\n";
        std::fs::write(dir.path().join("cart.ts"), cart).unwrap();
        std::fs::write(dir.path().join("rail/index.ts"), rail).unwrap();
        std::fs::write(dir.path().join("cart.test.ts"), "function works() { total(); }\n").unwrap();
        let map = fstack_folder::symbols::read(dir.path());
        let nodes = [
            node("cart-total", &["gone"], "cart.ts", "Sums"),
            node("alone", &[], "none.ts", ""),
        ];
        let p = plan(&nodes, &map);

        // Three functions and a class with two methods in two files, and the two nodes; no test.
        assert_eq!(p.dots.len(), 10);
        let names: Vec<(&str, usize)> = p.groups.iter().map(|g| (g.name.as_str(), g.dots)).collect();
        assert_eq!(names, [("cart.ts", 5), ("rail/index.ts", 4), ("alone", 1)]);
        let first: Vec<usize> = (0..p.dots.len()).filter(|&d| p.group_of[d] == 0).collect();
        let second = name_of(&first, &p.dots, &nodes, &map, &p.groups);
        assert_eq!(second, "total", "with its file's name taken");
        for (i, a) in p.groups.iter().enumerate() {
            for b in &p.groups[..i] {
                assert!((a.x - b.x).hypot(a.y - b.y) >= a.r + b.r, "{a:?} {b:?}");
            }
        }
        // Every dot is in a circle, and the same code gives the same picture.
        let held = |d: &Dot| p.groups.iter().any(|g| (g.x - d.x).hypot(g.y - d.y) + d.r <= g.r);
        assert!(p.dots.iter().all(held));
        assert_eq!(plan(&nodes, &map), p);
        assert_eq!(plan(&[], &CodeMap::default()), Plan::default());
    }

    #[test]
    fn the_filter_keeps_nodes_that_hold_every_word_in_their_name_files_or_knowledge() {
        let nodes = [
            node("cart-total", &[], "src/cart.ts", "Sums the cart"),
            node("pay", &[], "src/pay.ts", "Charges"),
        ];
        assert_eq!(filter_nodes(&nodes, "CART sums"), [0]);
        assert_eq!(filter_nodes(&nodes, "src/"), [0, 1]);
        assert_eq!(filter_nodes(&nodes, "").len(), 2);
    }
}

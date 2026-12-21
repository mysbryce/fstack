//! `client/src/components/tabs/graph-layout.ts`: where the code graph's nodes sit, and which of them a search finds.

use fstack_core::GraphNode;
use std::collections::HashMap;

/// Places nodes with a force layout: every node pushes the others away, links pull theirs together, and a weak pull to the
/// middle keeps loose nodes near. It starts from a spiral, so the same graph always lands the same way.
// shortcut: every pair is compared each step, smooth to a few hundred nodes; past that, use a Barnes-Hut quadtree.
pub fn layout(nodes: &[GraphNode], steps: u32) -> HashMap<String, (f64, f64)> {
    let n = nodes.len();
    let index: HashMap<&str, usize> = nodes.iter().enumerate().map(|(i, d)| (d.name.as_str(), i)).collect();
    let edges: Vec<(usize, usize)> = nodes
        .iter()
        .enumerate()
        .flat_map(|(i, d)| {
            let index = &index;
            d.links
                .iter()
                .filter_map(move |l| index.get(l.as_str()).copied().filter(|&j| j != i).map(|j| (i, j)))
        })
        .collect();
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
        for &(i, j) in &edges {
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
    nodes
        .iter()
        .enumerate()
        .map(|(i, d)| (d.name.clone(), (x[i], y[i])))
        .collect()
}

/// Nodes whose name, files or knowledge hold every word.
pub fn filter_nodes<'a>(nodes: &'a [GraphNode], query: &str) -> Vec<&'a GraphNode> {
    let query = query.to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    nodes
        .iter()
        .filter(|n| {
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
    use super::{filter_nodes, layout};
    use fstack_core::{GraphNode, GraphSpan};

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
    fn linked_nodes_settle_closer_than_unlinked_ones_the_same_way_every_time() {
        let nodes = [
            node("a", &["b"], "a.ts", ""),
            node("b", &[], "a.ts", ""),
            node("c", &[], "a.ts", ""),
            node("d", &["missing", "d"], "a.ts", ""),
        ];
        let pos = layout(&nodes, 300);
        let gap = |p: &str, q: &str| (pos[p].0 - pos[q].0).hypot(pos[p].1 - pos[q].1);
        assert!(gap("a", "b") < gap("a", "c"));
        assert!(pos.values().all(|p| p.0.is_finite() && p.1.is_finite()));
        assert_eq!(layout(&nodes, 300), pos);
        assert!(layout(&[], 300).is_empty());
    }

    #[test]
    fn the_filter_keeps_nodes_that_hold_every_word_in_their_name_files_or_knowledge() {
        let nodes = [
            node("cart-total", &[], "src/cart.ts", "Sums the cart"),
            node("pay", &[], "src/pay.ts", "Charges"),
        ];
        let names = |q| {
            filter_nodes(&nodes, q)
                .into_iter()
                .map(|n| n.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names("CART sums"), ["cart-total"]);
        assert_eq!(names("src/"), ["cart-total", "pay"]);
        assert_eq!(names("").len(), 2);
    }
}

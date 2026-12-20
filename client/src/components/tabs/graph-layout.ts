import type { GraphNode } from "@shared/types";

export type Point = { x: number; y: number };

/**
 * Places nodes with a force layout: every node pushes the others away, links pull theirs together, and a weak pull
 * to the middle keeps loose nodes near. It starts from a spiral, so the same graph always lands the same way.
 */
// shortcut: every pair is compared each step, smooth to a few hundred nodes; past that, use a Barnes-Hut quadtree.
export function layout(nodes: Pick<GraphNode, "name" | "links">[], steps = 300): Map<string, Point> {
  const n = nodes.length;
  const index = new Map(nodes.map((d, i) => [d.name, i]));
  const edges: [number, number][] = [];
  nodes.forEach((d, i) => {
    for (const l of d.links) {
      const j = index.get(l);
      if (j !== undefined && j !== i) edges.push([i, j]);
    }
  });
  const x = new Float64Array(n);
  const y = new Float64Array(n);
  for (let i = 0; i < n; i++) {
    const r = 30 * Math.sqrt(i + 0.5);
    x[i] = r * Math.cos(i * 2.39996);
    y[i] = r * Math.sin(i * 2.39996);
  }
  const k = 70; // The length a link settles at.
  for (let step = 0; step < steps; step++) {
    const cap = 12 * (1 - step / steps) + 0.3;
    const dx = new Float64Array(n);
    const dy = new Float64Array(n);
    for (let i = 0; i < n; i++) {
      for (let j = i + 1; j < n; j++) {
        const ex = x[i] - x[j];
        const ey = y[i] - y[j];
        const f = (k * k) / Math.max(ex * ex + ey * ey, 1);
        dx[i] += ex * f;
        dy[i] += ey * f;
        dx[j] -= ex * f;
        dy[j] -= ey * f;
      }
    }
    for (const [i, j] of edges) {
      const ex = x[i] - x[j];
      const ey = y[i] - y[j];
      const f = Math.hypot(ex, ey) / k;
      dx[i] -= ex * f;
      dy[i] -= ey * f;
      dx[j] += ex * f;
      dy[j] += ey * f;
    }
    for (let i = 0; i < n; i++) {
      dx[i] -= x[i] * 0.05;
      dy[i] -= y[i] * 0.05;
      const d = Math.hypot(dx[i], dy[i]);
      const s = d > cap ? cap / d : 1;
      x[i] += dx[i] * s;
      y[i] += dy[i] * s;
    }
  }
  return new Map(nodes.map((d, i) => [d.name, { x: x[i], y: y[i] }]));
}

/** Nodes whose name, files or knowledge hold every word. */
export function filterNodes(nodes: GraphNode[], query: string): GraphNode[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  return nodes.filter((n) => {
    const text = [n.name, ...n.spans.map((s) => s.file), ...n.knowledge].join("\n").toLowerCase();
    return words.every((w) => text.includes(w));
  });
}

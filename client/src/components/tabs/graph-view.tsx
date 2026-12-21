import { useCallback, useDeferredValue, useLayoutEffect, useMemo, useRef, useState } from "react";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { ArrowLeft, Network, Scan } from "lucide-react";
import type { GraphNode } from "@shared/types";
import { FileIcon } from "@/components/common/file-icon";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { api } from "@/lib/api";
import { useT } from "@/lib/prefs";
import { cn } from "@/lib/utils";
import { filterNodes, layout } from "./graph-layout";

const radius = (n: GraphNode) => 4 + Math.min(n.knowledge.length + n.links.length, 6);

/** The workspace's code graph in its own tab: the nodes and their links to move around, and one node's details. */
export function GraphView({ workspaceId, at }: { workspaceId: string; at: number }) {
  const t = useT();
  const navigate = useNavigate();
  const { data, error, isPending } = useQuery({
    queryKey: ["graph", workspaceId, at],
    queryFn: () => api.graph(workspaceId),
    placeholderData: keepPreviousData,
  });
  const [selected, setSelected] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const q = useDeferredValue(query);
  // Laid out again only when nodes or links change, not when only lines or knowledge do.
  const shape = JSON.stringify(data?.map(({ name, links }) => ({ name, links })) ?? []);
  const pos = useMemo(() => layout(JSON.parse(shape) as Pick<GraphNode, "name" | "links">[]), [shape]);
  const nodes = useMemo(() => data ?? [], [data]);
  const shown = useMemo(() => filterNodes(nodes, q), [nodes, q]);
  const matched = new Set(shown.map((n) => n.name));
  const node = nodes.find((n) => n.name === selected);
  const names = new Set(nodes.map((n) => n.name));

  const svg = useRef<SVGSVGElement>(null);
  const [view, setView] = useState({ x: 0, y: 0, k: 1 });
  const fit = useCallback(() => {
    const el = svg.current;
    if (!el || !pos.size) return;
    const r = el.getBoundingClientRect();
    const xs = [...pos.values()].map((p) => p.x);
    const ys = [...pos.values()].map((p) => p.y);
    // Labels run to the right of their node.
    const [x0, x1, y0, y1] = [Math.min(...xs) - 40, Math.max(...xs) + 140, Math.min(...ys) - 40, Math.max(...ys) + 40];
    const k = Math.min(r.width / (x1 - x0), r.height / (y1 - y0), 1.5);
    setView({ k, x: (r.width - (x0 + x1) * k) / 2, y: (r.height - (y0 + y1) * k) / 2 });
  }, [pos]);
  useLayoutEffect(fit, [fit]);
  const drag = useRef<{ x: number; y: number } | null>(null);

  const open = (file: string, line: number) =>
    void navigate({ to: "/w/$id", params: { id: workspaceId }, search: { file, line } });
  const chip = (name: string) =>
    names.has(name) ? (
      <Button
        key={name}
        variant="outline"
        size="sm"
        className="h-6 px-2 font-mono text-xs"
        onClick={() => setSelected(name)}
      >
        {name}
      </Button>
    ) : (
      <span key={name} className="px-1 font-mono text-xs text-muted-foreground" title={t("graph.noNode", { name })}>
        {name}?
      </span>
    );

  return (
    <section aria-label={t("graph.title")} className="absolute inset-0 flex min-h-0 bg-background">
      <div className="relative min-w-0 flex-1">
        {isPending && <p className="p-4 text-xs text-muted-foreground">{t("files.loading")}</p>}
        {error && <p className="p-4 text-xs text-bad">{error.message}</p>}
        {data && !data.length && (
          <div className="grid h-full place-items-center p-8">
            <div className="max-w-md text-center text-sm text-muted-foreground">
              <Network className="mx-auto mb-3 size-6" />
              <p>{t("graph.empty")}</p>
              <pre className="mt-3 rounded-md border bg-surface px-3 py-2 text-left font-mono text-xs text-foreground">
                fgraph add cart-total --file src/cart.ts --lines 5-20 --know "..."
              </pre>
            </div>
          </div>
        )}
        <svg
          ref={svg}
          role="img"
          aria-label={t("graph.label", { count: nodes.length })}
          className={cn("size-full touch-none select-none", !nodes.length && "hidden")}
          onWheel={(e) => {
            const r = e.currentTarget.getBoundingClientRect();
            const [px, py, f] = [e.clientX - r.left, e.clientY - r.top, Math.exp(-e.deltaY * 0.0015)];
            setView((v) => {
              const k = Math.min(4, Math.max(0.05, v.k * f));
              return { k, x: px - ((px - v.x) * k) / v.k, y: py - ((py - v.y) * k) / v.k };
            });
          }}
          onPointerDown={(e) => {
            if (e.target !== e.currentTarget) return;
            drag.current = { x: e.clientX, y: e.clientY };
            e.currentTarget.setPointerCapture(e.pointerId);
          }}
          onPointerMove={(e) => {
            const d = drag.current;
            if (!d) return;
            drag.current = { x: e.clientX, y: e.clientY };
            setView((v) => ({ ...v, x: v.x + e.clientX - d.x, y: v.y + e.clientY - d.y }));
          }}
          onPointerUp={() => (drag.current = null)}
        >
          <g transform={`translate(${view.x} ${view.y}) scale(${view.k})`}>
            {nodes.flatMap((n) =>
              n.links
                .filter((l) => pos.has(l) && l !== n.name)
                .map((l) => {
                  const [a, b] = [pos.get(n.name)!, pos.get(l)!];
                  const on = selected === n.name || selected === l;
                  return (
                    <line
                      key={`${n.name}>${l}`}
                      x1={a.x}
                      y1={a.y}
                      x2={b.x}
                      y2={b.y}
                      vectorEffect="non-scaling-stroke"
                      className={cn(
                        "pointer-events-none",
                        on ? "stroke-foreground" : "stroke-border",
                        q && !(matched.has(n.name) && matched.has(l)) && "opacity-30",
                      )}
                    />
                  );
                }),
            )}
            {nodes.map((n) => {
              const p = pos.get(n.name)!;
              const on = selected === n.name;
              const stale = n.spans.some((s) => s.stale);
              return (
                // An SVG node cannot be a <button>; the list beside the graph holds the same nodes as buttons.
                <g
                  key={n.name}
                  role="button"
                  tabIndex={0}
                  aria-label={n.name}
                  aria-pressed={on}
                  className={cn("cursor-pointer outline-none", q && !matched.has(n.name) && "opacity-25")}
                  onClick={() => setSelected(on ? null : n.name)}
                  onKeyDown={(e) => {
                    if (e.key !== "Enter" && e.key !== " ") return;
                    e.preventDefault();
                    setSelected(on ? null : n.name);
                  }}
                >
                  <circle
                    cx={p.x}
                    cy={p.y}
                    r={radius(n) + (on ? 2 : 0)}
                    vectorEffect="non-scaling-stroke"
                    className={cn(
                      stale ? "fill-warn" : on ? "fill-foreground" : "fill-muted-foreground",
                      on ? "stroke-foreground stroke-2" : "stroke-background",
                    )}
                  />
                  <text
                    x={p.x + radius(n) + 4}
                    y={p.y}
                    dominantBaseline="middle"
                    className={cn("font-mono text-[10px]", on ? "fill-foreground" : "fill-muted-foreground")}
                  >
                    {n.name}
                  </text>
                </g>
              );
            })}
          </g>
        </svg>
        {!!nodes.length && (
          <Button
            variant="outline"
            size="icon"
            className="absolute top-3 left-3 size-8"
            aria-label={t("graph.fit")}
            title={t("graph.fit")}
            onClick={fit}
          >
            <Scan className="size-4" />
          </Button>
        )}
      </div>

      <aside className="flex w-80 shrink-0 flex-col border-l">
        <div className="border-b p-3">
          <Input
            type="search"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && shown[0] && setSelected(shown[0].name)}
            placeholder={t("graph.find")}
            aria-label={t("graph.find")}
            className="h-8 text-xs"
          />
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto p-3 text-sm">
          {node ? (
            <div className="grid grid-cols-1 gap-4">
              <div className="flex items-center gap-1">
                <Button
                  variant="ghost"
                  size="icon"
                  className="size-7 shrink-0"
                  aria-label={t("graph.all")}
                  title={t("graph.all")}
                  onClick={() => setSelected(null)}
                >
                  <ArrowLeft className="size-4" />
                </Button>
                <h2 className="min-w-0 truncate font-mono font-medium">{node.name}</h2>
              </div>
              {node.spans.some((s) => s.stale) && <p className="text-xs text-warn">{t("graph.stale")}</p>}
              {!!node.knowledge.length && (
                <div>
                  <h3 className="mb-1 text-xs text-muted-foreground">{t("graph.knows")}</h3>
                  <ul className="grid list-disc gap-1 pl-4 text-xs leading-relaxed">
                    {node.knowledge.map((k) => (
                      <li key={k}>{k}</li>
                    ))}
                  </ul>
                </div>
              )}
              {!!node.spans.length && (
                <div>
                  <h3 className="mb-1 text-xs text-muted-foreground">{t("graph.where")}</h3>
                  <ul className="grid grid-cols-1 gap-0.5">
                    {node.spans.map((s) => (
                      <li key={s.file}>
                        <button
                          type="button"
                          onClick={() => open(s.file, s.from)}
                          className={cn(
                            "flex w-full items-center gap-2 rounded-sm px-1.5 py-1 text-left font-mono text-xs hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none",
                            s.stale && "text-warn",
                          )}
                        >
                          <FileIcon name={s.file} className="size-3.5 shrink-0" />
                          <span className="min-w-0 truncate">{s.file}</span>
                          <span className="ml-auto shrink-0 text-muted-foreground">
                            {s.from}
                            {s.to > s.from && `–${s.to}`}
                          </span>
                        </button>
                      </li>
                    ))}
                  </ul>
                </div>
              )}
              {!!node.links.length && (
                <div>
                  <h3 className="mb-1 text-xs text-muted-foreground">{t("graph.links")}</h3>
                  <div className="flex flex-wrap gap-1">{node.links.map(chip)}</div>
                </div>
              )}
              {nodes.some((n) => n.links.includes(node.name)) && (
                <div>
                  <h3 className="mb-1 text-xs text-muted-foreground">{t("graph.linkedFrom")}</h3>
                  <div className="flex flex-wrap gap-1">
                    {nodes.filter((n) => n.links.includes(node.name)).map((n) => chip(n.name))}
                  </div>
                </div>
              )}
            </div>
          ) : (
            !!nodes.length && (
              <>
                <h2 className="mb-1 px-1.5 text-xs text-muted-foreground">
                  {shown.length ? t("graph.count", { count: shown.length }) : t("graph.none")}
                </h2>
                <ul className="grid gap-0.5">
                  {shown.map((n) => (
                    <li key={n.name}>
                      <button
                        type="button"
                        onClick={() => setSelected(n.name)}
                        className="grid w-full rounded-sm px-1.5 py-1 text-left hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
                      >
                        <span className={cn("truncate font-mono text-xs", n.spans.some((s) => s.stale) && "text-warn")}>
                          {n.name}
                        </span>
                        {n.knowledge[0] && (
                          <span className="truncate text-xs text-muted-foreground">{n.knowledge[0]}</span>
                        )}
                      </button>
                    </li>
                  ))}
                </ul>
              </>
            )
          )}
        </div>
      </aside>
    </section>
  );
}

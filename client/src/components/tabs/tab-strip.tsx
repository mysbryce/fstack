import { useEffect, useRef } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import { Network, X } from "lucide-react";
import { AgentMark } from "@/components/common/agent-mark";
import { FileIcon } from "@/components/common/file-icon";
import { api } from "@/lib/api";
import { useT } from "@/lib/prefs";
import { closeTab, getDraft, sameTab, useDrafts, useTabs, type Tab } from "@/lib/tabs";
import { cn } from "@/lib/utils";

/** The open workspaces, files and code graphs, like an editor's tabs. The cross or a middle click closes one; a dot marks unsaved edits. */
export function TabStrip({ active }: { active?: Tab }) {
  const t = useT();
  const navigate = useNavigate();
  const tabs = useTabs();
  useDrafts(); // The unsaved marks follow typing.
  const { data: workspaces } = useQuery({ queryKey: ["workspaces"], queryFn: api.workspaces });
  const current = useRef<HTMLAnchorElement>(null);
  useEffect(() => {
    current.current?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [active?.ws, active?.file, active?.graph]);
  // A deleted workspace's tabs drop out.
  const shown = tabs.filter((tab) => workspaces?.some((w) => w.id === tab.ws) ?? true);
  if (!shown.length) return null;

  function close(tab: Tab, name: string) {
    if (getDraft(tab) && !confirm(t("tabs.unsavedClose", { name }))) return;
    closeTab(tab);
    if (!active || !sameTab(tab, active)) return;
    const i = shown.findIndex((x) => sameTab(x, tab));
    const next = shown[i + 1] ?? shown[i - 1];
    void (next
      ? navigate({ to: "/w/$id", params: { id: next.ws }, search: { file: next.file, graph: next.graph } })
      : navigate({ to: "/" }));
  }

  return (
    <nav
      aria-label={t("tabs.label")}
      className="flex h-9 shrink-0 overflow-x-auto border-b bg-surface [scrollbar-width:none]"
    >
      {shown.map((tab) => {
        const w = workspaces?.find((x) => x.id === tab.ws);
        const name = tab.file
          ? (tab.file.split("/").at(-1) ?? tab.file)
          : tab.graph
            ? t("graph.title")
            : (w?.name ?? "");
        const on = !!active && sameTab(tab, active);
        const dirty = !!getDraft(tab);
        return (
          <div
            key={`${tab.ws}:${tab.graph ? ":graph" : (tab.file ?? "")}`}
            className={cn(
              "group flex max-w-60 shrink-0 items-center border-r text-xs",
              on
                ? "bg-background text-foreground shadow-[inset_0_2px_0_var(--foreground)]"
                : "text-muted-foreground hover:bg-accent/60 hover:text-foreground",
            )}
          >
            <Link
              ref={on ? current : undefined}
              to="/w/$id"
              params={{ id: tab.ws }}
              search={{ file: tab.file, graph: tab.graph }}
              title={tab.file || tab.graph ? `${tab.file ?? name} · ${w?.name ?? ""}` : w?.cwd}
              aria-current={on ? "page" : undefined}
              onMouseDown={(e) => e.button === 1 && e.preventDefault()}
              onAuxClick={(e) => {
                if (e.button !== 1) return;
                e.preventDefault();
                close(tab, name);
              }}
              className="flex h-full min-w-0 items-center gap-2 pl-3 outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset"
            >
              {tab.file ? (
                <FileIcon name={tab.file} className="size-3.5" />
              ) : tab.graph ? (
                <Network className="size-3.5" />
              ) : (
                w && <AgentMark agent={w.orchestrator.agent} className="size-3.5" />
              )}
              <span className={cn("truncate", !tab.file && !tab.graph && "font-medium")}>{name}</span>
              {dirty && <span className="sr-only">{t("file.unsaved")}</span>}
            </Link>
            <button
              type="button"
              onClick={() => close(tab, name)}
              aria-label={t("tabs.close", { name })}
              title={t("tabs.close", { name })}
              className={cn(
                "mx-1.5 grid size-5 shrink-0 place-items-center rounded-sm text-muted-foreground opacity-0 outline-none group-hover:opacity-100 hover:bg-accent hover:text-foreground focus-visible:opacity-100 focus-visible:ring-2 focus-visible:ring-ring",
                (on || dirty) && "opacity-100",
              )}
            >
              {dirty && (
                <span className="size-2 rounded-full bg-current group-focus-within:hidden group-hover:hidden" />
              )}
              <X className={cn("size-3", dirty && "hidden group-focus-within:block group-hover:block")} />
            </button>
          </div>
        );
      })}
    </nav>
  );
}

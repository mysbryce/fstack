import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  createRootRoute,
  createRoute,
  createRouter,
  Link,
  Outlet,
  redirect,
  useRouterState,
} from "@tanstack/react-router";
import { Plus, Settings } from "lucide-react";
import { AgentAvatar, AgentMark } from "@/components/common/agent-mark";
import { NotFound, PageError, useTitle } from "@/components/common/page";
import { UpdateNotice } from "@/components/common/update-notice";
import { Button, buttonVariants } from "@/components/ui/button";
import { WorkspaceDialog } from "@/components/settings/workspace-form";
import { TabStrip } from "@/components/tabs/tab-strip";
import { api } from "@/lib/api";
import { useT } from "@/lib/prefs";
import { isSettingsTab, SettingsView } from "@/routes/settings";
import { WorkspaceView } from "@/routes/workspace";

function Shell() {
  const t = useT();
  const { data: workspaces } = useQuery({ queryKey: ["workspaces"], queryFn: api.workspaces });
  const [creating, setCreating] = useState(false);
  // Settings is a page of its own, with its own sidebar.
  const settings = useRouterState({ select: (s) => s.location.pathname.startsWith("/settings") });
  // The update notice sits above the sidebar and the page, and above Settings too.
  return (
    <div className="flex h-dvh flex-col">
      <UpdateNotice />
      {settings ? (
        <Outlet />
      ) : (
        <div className="grid min-h-0 flex-1 grid-cols-[15rem_1fr] grid-rows-[minmax(0,1fr)]">
          <nav aria-label={t("nav.label")} className="flex min-h-0 flex-col border-r bg-surface">
            <Link
              to="/"
              className="flex h-16 shrink-0 items-center gap-2.5 px-5 outline-none focus-visible:ring-2 focus-visible:ring-ring"
            >
              <span className="flex gap-1.5" aria-hidden>
                <AgentMark agent="claude" className="size-3.5" />
                <AgentMark agent="codex" className="size-3.5" />
                <AgentMark agent="agy" className="size-3.5" />
              </span>
              <span className="text-[0.9375rem] font-semibold tracking-tight">fstack</span>
            </Link>
            <div className="px-3 pb-3">
              <Button
                variant="outline"
                className="w-full justify-start rounded-full bg-background"
                onClick={() => setCreating(true)}
              >
                <Plus /> {t("nav.new")}
              </Button>
            </div>
            <ul className="min-h-0 flex-1 space-y-0.5 overflow-y-auto px-3">
              {workspaces?.length === 0 && (
                <li className="px-3 py-2 text-xs text-muted-foreground">{t("nav.empty")}</li>
              )}
              {workspaces?.map((w) => (
                <li key={w.id}>
                  <Link
                    to="/w/$id"
                    params={{ id: w.id }}
                    className="flex items-center gap-2.5 rounded-xl px-3 py-2 text-sm text-muted-foreground transition-colors outline-none hover:bg-accent hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring data-[status=active]:bg-background data-[status=active]:font-medium data-[status=active]:text-foreground data-[status=active]:shadow-sm data-[status=active]:ring-1 data-[status=active]:ring-border"
                  >
                    <AgentMark agent={w.orchestrator.agent} className="size-4" />
                    <span className="truncate">{w.name}</span>
                  </Link>
                </li>
              ))}
            </ul>
            <div className="p-3">
              <Link
                to="/settings/$tab"
                params={{ tab: "general" }}
                className={buttonVariants({
                  variant: "ghost",
                  size: "sm",
                  className:
                    "w-full justify-start rounded-full text-muted-foreground data-[status=active]:text-foreground",
                })}
              >
                <Settings /> {t("nav.prefs")}
              </Link>
            </div>
          </nav>
          <Outlet />
          {creating && <WorkspaceDialog open onOpenChange={setCreating} />}
        </div>
      )}
    </div>
  );
}

function Home() {
  const t = useT();
  const { data: workspaces } = useQuery({ queryKey: ["workspaces"], queryFn: api.workspaces });
  const [creating, setCreating] = useState(false);
  useTitle();
  if (!workspaces) return <main />;
  return (
    <main className="flex min-h-0 min-w-0 flex-col">
      <TabStrip />
      <div className="m-auto max-w-md px-6 py-10 text-center">
        <span className="flex justify-center gap-2" aria-hidden>
          <AgentAvatar agent="claude" className="size-11" />
          <AgentAvatar agent="codex" className="size-11" />
          <AgentAvatar agent="agy" className="size-11" />
        </span>
        <h1 className="mt-6 text-2xl font-semibold tracking-tight">
          {workspaces.length ? t("home.pick") : t("home.start")}
        </h1>
        <p className="mt-3 text-sm leading-relaxed text-muted-foreground">{t("home.body")}</p>
        <Button className="mt-6 rounded-full px-5" onClick={() => setCreating(true)}>
          <Plus /> {t("home.create")}
        </Button>
        <p className="mt-8 text-xs text-muted-foreground">{t("home.local")}</p>
      </div>
      {creating && <WorkspaceDialog open onOpenChange={setCreating} />}
    </main>
  );
}

const rootRoute = createRootRoute({
  component: Shell,
  notFoundComponent: () => <NotFound />,
  errorComponent: PageError,
});
const homeRoute = createRoute({ getParentRoute: () => rootRoute, path: "/", component: Home });
type Search = { file?: string; line?: number; graph?: true };
const workspaceRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/w/$id",
  // The file or code graph open in a tab, or neither for the workspace's own tab. `line`: where to show the file.
  validateSearch: (s: { file?: unknown; line?: unknown; graph?: unknown }): Search =>
    typeof s.file === "string" && s.file
      ? { file: s.file, ...(typeof s.line === "number" && Number.isInteger(s.line) && s.line > 0 && { line: s.line }) }
      : s.graph === true
        ? { graph: true }
        : {},
  component: function WorkspaceRoute() {
    const { id } = workspaceRoute.useParams();
    const { file, line, graph } = workspaceRoute.useSearch();
    return <WorkspaceView key={id} id={id} file={file} line={line} graph={graph} />;
  },
});

const settingsIndexRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/settings",
  beforeLoad: () => {
    // eslint-disable-next-line @typescript-eslint/only-throw-error -- TanStack Router redirects by throwing its redirect object.
    throw redirect({ to: "/settings/$tab", params: { tab: "general" } });
  },
});
const settingsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/settings/$tab",
  component: function SettingsRoute() {
    const { tab } = settingsRoute.useParams();
    return isSettingsTab(tab) ? <SettingsView tab={tab} /> : <NotFound />;
  },
});

export const router = createRouter({
  routeTree: rootRoute.addChildren([homeRoute, workspaceRoute, settingsIndexRoute, settingsRoute]),
  defaultErrorComponent: PageError,
});

declare module "@tanstack/react-router" {
  interface Register {
    router: typeof router;
  }
}

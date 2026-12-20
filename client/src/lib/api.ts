import { currentLocale } from "./prefs";
import type {
  AgentKind,
  BoardEdit,
  Catalog,
  CliCommand,
  FileDiff,
  FileEntry,
  FileView,
  FolderList,
  GitOp,
  GitOverview,
  GraphNode,
  Provider,
  ProviderInput,
  SkillInfo,
  Suggestions,
  UpdateInfo,
  Workspace,
  WorkspaceChanges,
  WorkspaceConfig,
} from "@shared/types";

async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
  const res = await fetch(`/api${path}`, {
    method,
    // The server rejects any non-GET without content-type (CSRF guard), even with no body.
    headers: {
      "x-fstack-locale": currentLocale(),
      ...(method === "GET" ? {} : { "content-type": "application/json" }),
    },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const data = await res.json().catch(() => null);
  if (!res.ok) throw Object.assign(new Error(data?.error ?? `${res.status} ${res.statusText}`), { status: res.status });
  return data as T;
}

export const api = {
  catalog: () => request<Catalog>("GET", "/catalog"),
  checkUpdate: () => request<UpdateInfo>("GET", "/update"),
  /** Returns once the new version is in place and the restart is set; the server then goes away for a moment. */
  applyUpdate: () => request<{ version: string }>("POST", "/update", {}),
  providers: () => request<Provider[]>("GET", "/providers"),
  addProvider: (p: ProviderInput) => request<Provider>("POST", "/providers", p),
  updateProvider: (id: string, p: ProviderInput) => request<Provider>("PUT", `/providers/${id}`, p),
  removeProvider: (id: string) => request<void>("DELETE", `/providers/${id}`),
  folders: (path: string) => request<FolderList>("GET", `/folders?path=${encodeURIComponent(path)}`),
  workspaces: () => request<Workspace[]>("GET", "/workspaces"),
  create: (cfg: WorkspaceConfig) => request<Workspace>("POST", "/workspaces", cfg),
  update: (id: string, cfg: WorkspaceConfig) => request<Workspace>("PUT", `/workspaces/${id}`, cfg),
  remove: (id: string) => request<void>("DELETE", `/workspaces/${id}`),
  /** `agent`: the CLI the composer showed the session on, so a slash command picked for it never reaches another. */
  /** `agent`: the CLI the message was written for. `bound`: it names a skill or plugin in that CLI's own syntax. */
  send: (id: string, to: string, text: string, agent?: string, bound?: boolean) =>
    request<void>("POST", `/workspaces/${id}/messages`, { to, text, agent, bound }),
  stop: (id: string, name?: string) => request<void>("POST", `/workspaces/${id}/stop`, { name }),
  resume: (id: string) => request<void>("POST", `/workspaces/${id}/resume`, {}),
  learn: (id: string, to: string, focus: string) => request<void>("POST", `/workspaces/${id}/learn`, { to, focus }),
  interrogate: (id: string, focus: string) => request<void>("POST", `/workspaces/${id}/interrogate`, { focus }),
  setShared: (id: string, text: string) => request<void>("PUT", `/workspaces/${id}/shared`, { text }),
  editBoard: (id: string, edit: BoardEdit) => request<void>("POST", `/workspaces/${id}/board`, edit),
  usePrimary: (id: string) => request<void>("POST", `/workspaces/${id}/primary`, {}),
  removeWorker: (id: string, name: string) => request<void>("POST", `/workspaces/${id}/remove`, { name }),
  commands: (id: string, agent: AgentKind) => request<CliCommand[]>("GET", `/workspaces/${id}/commands?agent=${agent}`),
  attach: (id: string, name: string, data: string) =>
    request<{ path: string }>("POST", `/workspaces/${id}/files`, { name, data }),
  review: (id: string, reviewId: number, approve: boolean, note = "") =>
    request<{ done: boolean }>("POST", `/workspaces/${id}/review`, { id: reviewId, approve, note }),
  changes: (id: string) => request<WorkspaceChanges>("GET", `/workspaces/${id}/changes`),
  diff: (id: string, path: string) =>
    request<FileDiff>("GET", `/workspaces/${id}/diff?path=${encodeURIComponent(path)}`),
  resetBaseline: (id: string) => request<void>("POST", `/workspaces/${id}/baseline`, {}),
  skills: (id: string) => request<SkillInfo[]>("GET", `/workspaces/${id}/skills`),
  installSkill: (id: string, name: string, everywhere = false) =>
    request<SkillInfo>("POST", `/workspaces/${id}/skills`, { name, everywhere }),
  tree: (id: string, dir: string) =>
    request<{ entries: FileEntry[]; truncated: boolean }>(
      "GET",
      `/workspaces/${id}/tree?dir=${encodeURIComponent(dir)}`,
    ),
  file: (id: string, path: string) =>
    request<FileView>("GET", `/workspaces/${id}/file?path=${encodeURIComponent(path)}`),
  /** `mtime`: the file as it was opened; left out to save over a change made since. */
  saveFile: (id: string, path: string, text: string, mtime?: number) =>
    request<FileView>("PUT", `/workspaces/${id}/file`, { path, text, mtime }),
  graph: (id: string) => request<GraphNode[]>("GET", `/workspaces/${id}/graph`),
  /** Null when no language server answers for this kind of file. */
  complete: (id: string, body: { path: string; text: string; line: number; character: number }) =>
    request<Suggestions | null>("POST", `/workspaces/${id}/complete`, body),
  /** An image's own URL, for <img>. */
  rawUrl: (id: string, path: string, at: number) =>
    `/api/workspaces/${id}/raw?path=${encodeURIComponent(path)}&at=${at}`,
  git: (id: string) => request<GitOverview>("GET", `/workspaces/${id}/git`),
  gitShow: (id: string, ref: string) =>
    request<{ text: string; truncated: boolean }>("GET", `/workspaces/${id}/git/show?ref=${encodeURIComponent(ref)}`),
  gitOp: (id: string, op: GitOp) => request<void>("POST", `/workspaces/${id}/git`, op),
};

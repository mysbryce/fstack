import { useSyncExternalStore } from "react";

/** A tab in the middle of the page: a workspace, one of its files, or its code graph. */
export interface Tab {
  ws: string;
  file?: string;
  graph?: true;
}

const KEY = "fstack-tabs";

function load(): Tab[] {
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(KEY) ?? "[]");
    if (!Array.isArray(saved)) return [];
    return saved.filter(
      (t: Partial<Tab> | null) =>
        typeof t?.ws === "string" &&
        (t.file === undefined || (typeof t.file === "string" && t.file !== "")) &&
        (t.graph === undefined || (t.graph === true && t.file === undefined)),
    ) as Tab[];
  } catch {
    // A hand-edited or corrupt value starts with no tabs.
    return [];
  }
}

let tabs = load();
const listeners = new Set<() => void>();

function save(next: Tab[]) {
  tabs = next;
  localStorage.setItem(KEY, JSON.stringify(tabs));
  for (const fn of listeners) fn();
}

export const sameTab = (a: Tab, b: Tab) => a.ws === b.ws && a.file === b.file && !!a.graph === !!b.graph;

export function openTab(tab: Tab) {
  if (!tabs.some((t) => sameTab(t, tab))) save([...tabs, tab]);
}

export function closeTab(tab: Tab) {
  setDraft(tab);
  save(tabs.filter((t) => !sameTab(t, tab)));
}

/** A file's edits not saved yet. `mtime`: the file as the edits began from it, so a save never overwrites a later change. */
export interface Draft {
  text: string;
  mtime: number;
}

// Kept while the page is open: leaving it with any left, the browser asks first.
let drafts: Record<string, Draft> = {};
const draftKey = (tab: Tab) => `${tab.ws}\n${tab.file ?? ""}`;
addEventListener("beforeunload", (e) => {
  if (Object.keys(drafts).length) e.preventDefault();
});

/** No `draft`: the edits are saved or dropped. */
export function setDraft(tab: Tab, draft?: Draft) {
  const next = { ...drafts };
  if (draft) next[draftKey(tab)] = draft;
  else if (!Object.hasOwn(next, draftKey(tab))) return;
  else delete next[draftKey(tab)];
  drafts = next;
  for (const fn of listeners) fn();
}

export const getDraft = (tab: Tab): Draft | undefined => drafts[draftKey(tab)];

function subscribe(fn: () => void) {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

/** Open tabs, kept across reloads. */
export function useTabs(): Tab[] {
  return useSyncExternalStore(subscribe, () => tabs);
}

export function useDraft(tab: Tab): Draft | undefined {
  return useSyncExternalStore(subscribe, () => getDraft(tab));
}

/** Every file's edits not saved yet, keyed by tab: read them with `getDraft`. */
export function useDrafts(): Record<string, Draft> {
  return useSyncExternalStore(subscribe, () => drafts);
}

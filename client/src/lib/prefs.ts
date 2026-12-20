import { useCallback, useSyncExternalStore } from "react";
import { isLocale, LOCALE_TAGS, translate, type Locale, type MessageKey, type Params } from "@shared/i18n";
import type { WorkspaceDefaults } from "@shared/types";

export type ThemePref = "light" | "dark" | "system";
export const TEXT_SIZES = ["s", "m", "l", "xl"] as const;
export type TextSize = (typeof TEXT_SIZES)[number];
/** Root font size. Sizes in the UI are rem, so everything scales with it. */
const TEXT_PX: Record<TextSize, number> = { s: 14, m: 16, l: 18, xl: 20 };

export interface Prefs {
  locale: Locale;
  theme: ThemePref;
  textSize: TextSize;
  /** Desktop notifications when the team needs the user. Only set after the browser granted permission. */
  notify: boolean;
  /** Ask the server for the newest fstack release: when the page opens, then every 24 hours. */
  updates: boolean;
  /** The release whose notice the user closed; a newer one shows again. */
  dismissedUpdate: string;
  /** What a new workspace starts with. The server checks every value when the workspace is created. */
  workspace: Partial<WorkspaceDefaults>;
}

const KEY = "fstack-prefs";
const dark = window.matchMedia("(prefers-color-scheme: dark)");

function load(): Prefs {
  let saved: Partial<Prefs> = {};
  try {
    saved = JSON.parse(localStorage.getItem(KEY) ?? "{}");
  } catch {
    // A hand-edited or corrupt value falls back to defaults.
  }
  const oldTheme = localStorage.getItem("fstack-theme"); // before prefs existed
  return {
    locale: isLocale(saved.locale) ? saved.locale : navigator.language.toLowerCase().startsWith("th") ? "th" : "en",
    theme:
      saved.theme && ["light", "dark", "system"].includes(saved.theme)
        ? saved.theme
        : oldTheme === "light"
          ? "light"
          : "dark",
    textSize: saved.textSize && TEXT_SIZES.includes(saved.textSize) ? saved.textSize : "m",
    notify: saved.notify === true,
    updates: saved.updates !== false,
    dismissedUpdate: typeof saved.dismissedUpdate === "string" ? saved.dismissedUpdate : "",
    workspace: saved.workspace && typeof saved.workspace === "object" ? saved.workspace : {},
  };
}

let prefs = load();
const listeners = new Set<() => void>();

export function applyPrefs() {
  const html = document.documentElement;
  html.classList.toggle("dark", prefs.theme === "dark" || (prefs.theme === "system" && dark.matches));
  html.style.fontSize = `${TEXT_PX[prefs.textSize]}px`;
  html.lang = prefs.locale;
}
dark.addEventListener("change", applyPrefs);

export function setPrefs(patch: Partial<Prefs>) {
  prefs = { ...prefs, ...patch };
  localStorage.setItem(KEY, JSON.stringify(prefs));
  applyPrefs();
  for (const fn of listeners) fn();
}

function subscribe(fn: () => void) {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

export function usePrefs(): Prefs {
  return useSyncExternalStore(subscribe, () => prefs);
}

/** For code outside React, such as the API client. */
export function currentLocale(): Locale {
  return prefs.locale;
}

export type T = (key: MessageKey, params?: Params) => string;

export function useT(): T {
  const { locale } = usePrefs();
  return useCallback((key, params) => translate(locale, key, params), [locale]);
}

export function useFormat() {
  const { locale } = usePrefs();
  const tag = LOCALE_TAGS[locale];
  return {
    time: new Intl.DateTimeFormat(tag, { hour: "2-digit", minute: "2-digit" }),
    date: new Intl.DateTimeFormat(tag, { dateStyle: "medium", timeStyle: "short" }),
    count: new Intl.NumberFormat(tag, { notation: "compact", maximumFractionDigits: 1 }),
  };
}

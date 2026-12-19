// UI text for every language. The server imports this too, so its notices and errors share the same keys.
// To add a language: copy locales/en.ts, translate the values, and add it to `messages` and LOCALES.
import { en } from "./locales/en.ts";
import { th } from "./locales/th.ts";

export type MessageKey = keyof typeof th;
type Messages = Record<MessageKey, string>;

export const LOCALES = ["th", "en"] as const;
export type Locale = (typeof LOCALES)[number];
export const LOCALE_NAMES: Record<Locale, string> = { th: "ไทย", en: "English" };
/** BCP 47 tags for Intl formatting. */
export const LOCALE_TAGS: Record<Locale, string> = { th: "th-TH", en: "en-US" };

const messages: Record<Locale, Messages> = { th, en };

export type Params = Record<string, string | number>;

export function isLocale(v: unknown): v is Locale {
  return LOCALES.includes(v as Locale);
}

export function translate(locale: Locale, key: MessageKey, params?: Params): string {
  const text = messages[locale][key] ?? messages.en[key] ?? key;
  return params ? text.replace(/\{(\w+)\}/g, (m, name: string) => (name in params ? String(params[name]) : m)) : text;
}

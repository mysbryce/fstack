import type { Suggestion } from "@shared/types";

/** Where the line holding position `i` starts. */
export const lineStart = (text: string, i: number) => i && text.lastIndexOf("\n", i - 1) + 1;

/** The lines a selection covers, from 1; null when nothing is selected. Ending at a line's very start leaves it out. */
export function selectedLines(text: string, start: number, end: number): [number, number] | null {
  if (start === end) return null;
  const lineAt = (i: number) => text.slice(0, i).split("\n").length;
  return [lineAt(start), lineAt(text[end - 1] === "\n" ? end - 1 : end)];
}

/** The file's own indent: a tab, or the spaces its first indented line uses. */
export const indentUnit = (text: string) => (/^\t/m.test(text) ? "\t" : (/^( {2,4})\S/m.exec(text)?.[1] ?? "  "));

/**
 * Tab over a selection of several lines, or Shift+Tab: every line it touches moves one indent in or out. Null when Tab
 * should type the indent at the caret instead.
 */
export function reindent(
  text: string,
  start: number,
  end: number,
  unit: string,
  out: boolean,
): { from: number; to: number; text: string } | null {
  if (!out && !text.slice(start, end).includes("\n")) return null;
  const from = lineStart(text, start);
  const block = text.slice(from, end);
  const lead = new RegExp(`^(\\t| {1,${unit === "\t" ? 4 : unit.length}})`, "gm");
  return { from, to: end, text: out ? block.replace(lead, "") : block.replace(/^(?=.)/gm, unit) };
}

/** Words of the file that go on from `prefix`: those in its case first, then shorter ones; at most 8. */
export function complete(words: Iterable<string>, prefix: string): string[] {
  const low = prefix.toLowerCase();
  const other = (w: string) => Number(!w.startsWith(prefix));
  return [...words]
    .filter((w) => w !== prefix && w.toLowerCase().startsWith(low))
    .sort((a, b) => other(a) - other(b) || a.length - b.length || a.localeCompare(b))
    .slice(0, 8);
}

/** A server's suggestions for a word, cut down as the word grows: those in its case first, the server's order kept. */
export function narrow(items: Suggestion[], prefix: string): Suggestion[] {
  const low = prefix.toLowerCase();
  const key = (s: Suggestion) => s.label.replace(/^[^\w$]+/, "");
  const other = (s: Suggestion) => Number(!key(s).startsWith(prefix));
  const kept = items.filter((s) => key(s).toLowerCase().startsWith(low));
  // The word typed out in full needs no menu.
  if (kept.length === 1 && kept[0].insert === prefix) return [];
  return kept.sort((a, b) => other(a) - other(b));
}

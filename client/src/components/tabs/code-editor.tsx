import {
  useDeferredValue,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type ReactNode,
} from "react";
import { all, createLowlight } from "lowlight";
import { Box, Code, Package, SquareFunction, Variable, WholeWord, type LucideIcon } from "lucide-react";
import type { Suggestion, Suggestions } from "@shared/types";
import { useT } from "@/lib/prefs";
import { complete, indentUnit, lineStart, narrow, reindent } from "./edit";

const lowlight = createLowlight(all);

/** A file's grammar by extension, then by whole name (Dockerfile, Makefile); none for kinds highlight.js lacks. */
function grammar(file: string): string | undefined {
  const name = (file.split("/").at(-1) ?? "").toLowerCase();
  return [name.split(".").at(-1), name].find((x) => x && lowlight.registered(x));
}

type Hast = ReturnType<typeof lowlight.highlight>["children"][number];
/** lowlight's tree holds only spans with classes and text. */
function render(nodes: readonly Hast[]): ReactNode[] {
  return nodes.map((n, i) =>
    n.type === "text" ? (
      n.value
    ) : n.type === "element" ? (
      <span key={i} className={n.properties.className?.join(" ")}>
        {render(n.children)}
      </span>
    ) : null,
  );
}

/** Types `s` over the selection as a key press would, so the browser's own undo takes it back. */
function type(el: HTMLTextAreaElement, s: string) {
  if (document.execCommand("insertText", false, s)) return;
  el.setRangeText(s, el.selectionStart, el.selectionEnd, "end");
  el.dispatchEvent(new Event("input", { bubbles: true }));
}

/** How many columns `line` takes, a tab four. */
const columns = (line: string) => line.length + 3 * (line.split("\t").length - 1);

/** An icon for each of LSP's kinds of completion that matter here; the rest, and the file's own words, get WholeWord. */
const KIND_ICON: Record<number, LucideIcon> = {
  2: SquareFunction,
  3: SquareFunction,
  4: SquareFunction,
  5: Variable,
  6: Variable,
  10: Variable,
  12: Variable,
  20: Variable,
  21: Variable,
  7: Box,
  8: Box,
  13: Box,
  22: Box,
  25: Box,
  9: Package,
  17: Package,
  19: Package,
  14: Code,
  15: Code,
  24: Code,
};

/** Asks the language server for completion at a line and column; null when none answers for this file. */
export type Ask = (text: string, line: number, character: number) => Promise<Suggestions | null>;

interface Menu {
  /** Where the word starts, and the line holding it. */
  from: number;
  start: number;
  items: Suggestion[];
  active: number;
  line: number;
  col: number;
}

/** The word before the caret, and the text before it on its line. */
function wordAt(el: HTMLTextAreaElement) {
  const at = el.selectionStart;
  const start = lineStart(el.value, at);
  const before = el.value.slice(start, at);
  const prefix = /[\w$]*$/.exec(before)?.[0] ?? "";
  const head = before.slice(0, before.length - prefix.length);
  return { at, start, prefix, head, from: at - prefix.length, line: el.value.slice(0, start).split("\n").length - 1 };
}
type Word = ReturnType<typeof wordAt>;
/** Whether a server's answer for one word still holds for another: the same spot, and the word grown from it. */
const sameSpot = (a: Word, b: Word) => a.line === b.line && a.head === b.head && b.prefix.startsWith(a.prefix);

/**
 * A code editor: a see-through textarea over the highlighted text, with line numbers, indenting and completion from
 * the language server for the file's kind, or from the file's own words. Ctrl+S saves; Escape then Tab leaves it.
 */
export function CodeEditor({
  file,
  value,
  readOnly,
  onChange,
  onSave,
  ask,
}: {
  file: string;
  value: string;
  readOnly: boolean;
  onChange: (text: string) => void;
  onSave: () => void;
  ask?: Ask;
}) {
  const t = useT();
  const id = useId();
  const area = useRef<HTMLTextAreaElement>(null);
  const escaped = useRef(false);
  const [menu, setMenu] = useState<Menu | null>(null);
  // The last answer and the one on its way: typing on in the same word filters the answer instead of asking again.
  const answer = useRef<{ word: Word; res: Suggestions } | null>(null);
  const waiting = useRef<Word | null>(null);
  const asking = useRef(0);
  const noServer = useRef(false);
  const accepting = useRef(false);
  useEffect(() => {
    if (menu) document.getElementById(`${id}-${menu.active}`)?.scrollIntoView({ block: "nearest" });
  }, [id, menu]);
  // Highlighting a big file takes a moment: typing does not wait for it.
  const shown = useDeferredValue(value);
  const code = useMemo(() => {
    const lang = grammar(file);
    return lang ? render(lowlight.highlight(lang, shown).children) : shown;
  }, [file, shown]);
  const words = useMemo(() => new Set(shown.match(/[A-Za-z_$][\w$]{2,}/g)), [shown]);
  const unit = useMemo(() => indentUnit(shown), [shown]);
  const lines = value.split("\n");
  const numbers = useMemo(() => Array.from({ length: lines.length }, (_, i) => i + 1).join("\n"), [lines.length]);
  // shortcut: one column per character, so a line of wide CJK or emoji can outrun the box; measure text if that shows.
  const cols = lines.reduce((n, l) => Math.max(n, columns(l)), 0);

  const ownWords = (prefix: string): Suggestion[] =>
    /^[A-Za-z_$]/.test(prefix) ? complete(words, prefix).map((w) => ({ label: w, insert: w })) : [];

  function show(el: HTMLTextAreaElement, w: Word, items: Suggestion[]) {
    if (!items.length) return setMenu(null);
    setMenu({
      from: w.from,
      start: w.start,
      items,
      active: 0,
      line: w.line,
      col: columns(el.value.slice(w.start, w.from)),
    });
  }

  /** Closes the menu, and drops an answer still on its way. */
  function close() {
    asking.current++;
    waiting.current = null;
    setMenu(null);
  }

  /** Opens the menu on a word, after `.`, `::` or `->`, or on Ctrl+Space. */
  function suggest(el: HTMLTextAreaElement, forced = false) {
    const w = wordAt(el);
    if (!forced && !w.prefix && !/(\.|::|->)$/.test(w.head)) return close();
    if (!ask || noServer.current) return show(el, w, ownWords(w.prefix));
    const got = answer.current;
    if (got && sameSpot(got.word, w) && (!got.res.incomplete || got.word.prefix === w.prefix))
      return show(el, w, narrow(got.res.items, w.prefix));
    if (waiting.current && sameSpot(waiting.current, w)) return;
    const seq = ++asking.current;
    waiting.current = w;
    ask(el.value, w.line, w.at - w.start).then(
      (res) => {
        if (seq !== asking.current) return;
        waiting.current = null;
        const now = area.current;
        if (!now || document.activeElement !== now) return;
        const n = wordAt(now);
        if (!sameSpot(w, n)) return;
        if (!res) noServer.current = true;
        else answer.current = { word: w, res };
        const items = res ? narrow(res.items, n.prefix) : [];
        show(now, n, items.length ? items : ownWords(n.prefix));
      },
      () => {
        if (seq === asking.current) waiting.current = null;
      },
    );
  }

  function accept(el: HTMLTextAreaElement, s: Suggestion) {
    if (!menu) return;
    el.setSelectionRange(s.from === undefined ? menu.from : menu.start + s.from, el.selectionStart);
    accepting.current = true;
    type(el, s.insert);
    accepting.current = false;
    close();
  }

  function onKeyDown(e: KeyboardEvent<HTMLTextAreaElement>) {
    const el = e.currentTarget;
    if (e.nativeEvent.isComposing) return;
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
      e.preventDefault();
      onSave();
      return;
    }
    if (menu) {
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        const n = menu.items.length;
        setMenu({ ...menu, active: (menu.active + (e.key === "ArrowDown" ? 1 : n - 1)) % n });
        return;
      }
      if (e.key === "Enter" || e.key === "Tab") {
        e.preventDefault();
        accept(el, menu.items[menu.active]);
        return;
      }
      // Typing on keeps an answer on its way; anything else drops it.
      if (e.key.length === 1) setMenu(null);
      else close();
      if (e.key === "Escape") return;
    }
    if (!readOnly && e.ctrlKey && e.code === "Space") {
      e.preventDefault();
      suggest(el, true);
      return;
    }
    const leaving = escaped.current;
    escaped.current = e.key === "Escape";
    if (readOnly || e.altKey || e.ctrlKey || e.metaKey) return;
    if (e.key === "Tab" && !leaving) {
      e.preventDefault();
      const [s, end] = [el.selectionStart, el.selectionEnd];
      const r = reindent(el.value, s, end, unit, e.shiftKey);
      if (!r) return type(el, unit);
      el.setSelectionRange(r.from, r.to);
      type(el, r.text);
      const caret = Math.max(r.from, s + r.text.length - (r.to - r.from));
      if (s === end) el.setSelectionRange(caret, caret);
      else el.setSelectionRange(r.from, r.from + r.text.length);
    } else if (e.key === "Enter") {
      // A new line keeps the indent of the one it breaks.
      e.preventDefault();
      type(el, `\n${/^[\t ]*/.exec(el.value.slice(lineStart(el.value, el.selectionStart), el.selectionStart))?.[0]}`);
    }
  }

  return (
    <div className="flex w-max min-w-full py-3 font-mono text-xs leading-5 [tab-size:4]">
      <pre
        aria-hidden
        className="sticky left-0 z-10 w-14 shrink-0 bg-background pr-4 text-right text-muted-foreground/70 select-none"
      >
        {numbers}
      </pre>
      <div className="relative mr-4" style={{ width: `${cols + 2}ch`, height: `${lines.length * 1.25}rem` }}>
        <pre aria-hidden className="hljs pointer-events-none absolute inset-0">
          {code}
        </pre>
        <textarea
          ref={area}
          aria-label={readOnly ? file : t("file.edit", { path: file })}
          aria-autocomplete="list"
          aria-controls={menu ? id : undefined}
          aria-activedescendant={menu ? `${id}-${menu.active}` : undefined}
          value={value}
          readOnly={readOnly}
          wrap="off"
          spellCheck={false}
          autoCapitalize="off"
          autoCorrect="off"
          onChange={(e) => {
            onChange(e.target.value);
            if (accepting.current) return;
            if ((e.nativeEvent as InputEvent).inputType === "insertText") suggest(e.target);
            else close();
          }}
          onKeyDown={onKeyDown}
          onFocus={(e) => {
            // The server starts, and reads the folder, before the first word is typed.
            if (ask && !readOnly && !answer.current && !noServer.current)
              ask(e.currentTarget.value, 0, 0).then(
                (r) => (noServer.current = !r),
                () => {},
              );
          }}
          onBlur={close}
          onMouseDown={close}
          // The page around it scrolls, never the textarea itself: its text stays over the highlighting.
          onScroll={(e) => e.currentTarget.scrollTo(0, 0)}
          className="absolute inset-0 resize-none overflow-hidden bg-transparent whitespace-pre text-transparent caret-foreground outline-none selection:bg-foreground/20 selection:text-transparent"
        />
        {menu && (
          <ul
            id={id}
            role="listbox"
            aria-label={t("file.suggestions")}
            className="absolute z-20 max-h-60 max-w-xl min-w-48 overflow-y-auto rounded-md border bg-popover py-1 text-popover-foreground shadow-md"
            style={{ left: `${menu.col}ch`, top: `${(menu.line + 1) * 1.25}rem` }}
          >
            {menu.items.map((s, i) => {
              const Icon = (s.kind && KIND_ICON[s.kind]) || WholeWord;
              return (
                <li
                  key={`${i}:${s.label}`}
                  id={`${id}-${i}`}
                  role="option"
                  aria-selected={i === menu.active}
                  onMouseDown={(e) => {
                    e.preventDefault();
                    e.stopPropagation();
                    if (area.current) accept(area.current, s);
                  }}
                  className="flex cursor-pointer items-center gap-2 px-2 aria-selected:bg-accent aria-selected:text-accent-foreground"
                >
                  <Icon aria-hidden className="size-3.5 shrink-0 text-muted-foreground" />
                  <span className="shrink-0">{s.label}</span>
                  {s.detail && <span className="min-w-0 truncate text-muted-foreground">{s.detail}</span>}
                </li>
              );
            })}
          </ul>
        )}
      </div>
    </div>
  );
}

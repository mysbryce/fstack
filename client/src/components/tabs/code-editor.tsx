import { useDeferredValue, useId, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { all, createLowlight } from "lowlight";
import { useT } from "@/lib/prefs";
import { complete, indentUnit, lineStart, reindent } from "./edit";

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

interface Menu {
  from: number;
  items: string[];
  active: number;
  line: number;
  col: number;
}

/**
 * A code editor: a see-through textarea over the highlighted text, with line numbers, indenting and completion from
 * the file's own words. Ctrl+S saves; Escape then Tab leaves it.
 */
export function CodeEditor({
  file,
  value,
  readOnly,
  onChange,
  onSave,
}: {
  file: string;
  value: string;
  readOnly: boolean;
  onChange: (text: string) => void;
  onSave: () => void;
}) {
  const t = useT();
  const id = useId();
  const area = useRef<HTMLTextAreaElement>(null);
  const escaped = useRef(false);
  const [menu, setMenu] = useState<Menu | null>(null);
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

  function suggest(el: HTMLTextAreaElement) {
    const at = el.selectionStart;
    const before = el.value.slice(0, at);
    const prefix = /[A-Za-z_$][\w$]*$/.exec(before)?.[0] ?? "";
    const items = prefix ? complete(words, prefix) : [];
    if (!items.length) return setMenu(null);
    const from = at - prefix.length;
    const line = before.split("\n").length - 1;
    setMenu({ from, items, active: 0, line, col: columns(el.value.slice(lineStart(el.value, from), from)) });
  }

  function accept(el: HTMLTextAreaElement, word: string) {
    if (!menu) return;
    el.setSelectionRange(menu.from, el.selectionStart);
    type(el, word);
    setMenu(null);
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
      setMenu(null);
      if (e.key === "Escape") return;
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
            if ((e.nativeEvent as InputEvent).inputType === "insertText") suggest(e.target);
            else setMenu(null);
          }}
          onKeyDown={onKeyDown}
          onBlur={() => setMenu(null)}
          onMouseDown={() => setMenu(null)}
          // The page around it scrolls, never the textarea itself: its text stays over the highlighting.
          onScroll={(e) => e.currentTarget.scrollTo(0, 0)}
          className="absolute inset-0 resize-none overflow-hidden bg-transparent whitespace-pre text-transparent caret-foreground outline-none selection:bg-foreground/20 selection:text-transparent"
        />
        {menu && (
          <ul
            id={id}
            role="listbox"
            aria-label={t("file.suggestions")}
            className="absolute z-20 min-w-40 rounded-md border bg-popover py-1 text-popover-foreground shadow-md"
            style={{ left: `${menu.col}ch`, top: `${(menu.line + 1) * 1.25}rem` }}
          >
            {menu.items.map((w, i) => (
              <li
                key={w}
                id={`${id}-${i}`}
                role="option"
                aria-selected={i === menu.active}
                onMouseDown={(e) => {
                  e.preventDefault();
                  if (area.current) accept(area.current, w);
                }}
                className="cursor-pointer px-2 aria-selected:bg-accent aria-selected:text-accent-foreground"
              >
                {w}
              </li>
            ))}
          </ul>
        )}
      </div>
    </div>
  );
}

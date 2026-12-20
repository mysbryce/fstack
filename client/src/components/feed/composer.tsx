import { useEffect, useImperativeHandle, useRef, useState, type Ref } from "react";
import { useMutation } from "@tanstack/react-query";
import { ArrowUp, FileText, LoaderCircle, Paperclip, X } from "lucide-react";
import { AgentMark } from "@/components/common/agent-mark";
import {
  APP_COMMANDS,
  CommandMenu,
  triggerAt,
  useMenuItems,
  type AppCommand,
  type MenuItem,
} from "@/components/feed/command-menu";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import { api } from "@/lib/api";
import { useT } from "@/lib/prefs";
import { parseTaskLine, type AgentKind, type Session } from "@shared/types";
import { cn } from "@/lib/utils";

const MAX_FILE = 20 * 1024 * 1024;

interface Attachment {
  id: number;
  name: string;
  path?: string;
  error?: string;
}

function base64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve((reader.result as string).replace(/^data:[^,]*,/, ""));
    reader.onerror = () => reject(new Error(reader.error?.message ?? file.name));
    reader.readAsDataURL(file);
  });
}

let nextId = 1;

/** A CLI command picked from the menu, and the CLI it was listed for. */
type Route = { name: string; agent: AgentKind };

/** What other panels may do to the message being written. */
export interface ComposerHandle {
  /** Puts `s` at the caret (replacing a selection), spaced from the words around it, and focuses the box. */
  insert: (s: string) => void;
}

export function Composer({
  workspaceId,
  cwd,
  sessions,
  to,
  onToChange,
  ref,
}: {
  ref?: Ref<ComposerHandle>;
  workspaceId: string;
  /** The workspace folder: project commands and skills depend on it. */
  cwd: string;
  sessions: Session[];
  to: string;
  onToChange: (name: string) => void;
}) {
  const t = useT();
  const [text, setText] = useState("");
  const [caret, setCaret] = useState(0);
  const [active, setActive] = useState(0);
  const [menuClosed, setMenuClosed] = useState(false);
  const [files, setFiles] = useState<Attachment[]>([]);
  const [dragging, setDragging] = useState(false);
  /** A CLI command picked from the "/" menu whose name is also an fstack command: it goes to the CLI. */
  const [viaCli, setViaCli] = useState<Route | null>(null);
  // Skills and plugins put in by a CLI's own syntax ($name for codex): the message is for that CLI while they are in it.
  const [tied, setTied] = useState<Route[]>([]);
  /** Moved through the menu with the arrow keys since the last edit: Enter then sends what is highlighted. */
  const [navigated, setNavigated] = useState(false);
  /** The text as of the last render, for a send that finishes after more was typed. */
  const textNow = useRef(text);
  textNow.current = text;
  const area = useRef<HTMLTextAreaElement>(null);
  useImperativeHandle(ref, () => ({
    insert(s) {
      const el = area.current;
      const now = textNow.current;
      const start = el?.selectionStart ?? now.length;
      const before = now.slice(0, start);
      const after = now.slice(el?.selectionEnd ?? start);
      const piece = `${before && !/\s$/.test(before) ? " " : ""}${s}${/^\s/.test(after) ? "" : " "}`;
      const at = before.length + piece.length;
      setText(before + piece + after);
      setCaret(at);
      requestAnimationFrame(() => {
        el?.focus();
        el?.setSelectionRange(at, at);
      });
    },
  }));
  const picker = useRef<HTMLInputElement>(null);

  const agent = sessions.find((s) => s.name === to)?.agent;
  const trigger = menuClosed ? null : triggerAt(text, caret);
  const items = useMenuItems(workspaceId, cwd, agent, trigger);
  const pending = files.some((f) => !f.path && !f.error);
  const ready = files.filter((f) => f.path);
  // Attachment paths are relative to the folder they were saved in: another folder has no such files.
  useEffect(() => setFiles((fs) => (fs.length ? [] : fs)), [cwd]);

  const runApp = async (cmd: AppCommand, arg: string) => {
    if (cmd === "stop") return api.stop(workspaceId, to);
    if (cmd === "stop-all") return api.stop(workspaceId);
    if (cmd === "resume") return api.resume(workspaceId);
    if (cmd === "goal") return api.editBoard(workspaceId, { op: "goal", goal: arg });
    if (cmd === "learn-my-flow") return api.learn(workspaceId, to, arg);
    if (cmd === "interrogate") return api.interrogate(workspaceId, arg);
    const task = parseTaskLine(arg);
    if (!task) throw new Error(t("cmd.taskUsage"));
    return api.editBoard(workspaceId, { op: "add", ...task });
  };
  const send = useMutation({
    // What was sent is fixed at submit: files attached or text typed while the request runs stay for the next one.
    mutationFn: async ({
      text,
      sent,
      via,
      tied,
    }: {
      text: string;
      sent: Attachment[];
      via: Route | null;
      tied: Route[];
    }) => {
      const app = /^\/([\w-]+)(?:\s+([\s\S]*))?$/.exec(text.trim());
      if (app && (APP_COMMANDS as readonly string[]).includes(app[1]) && via?.name !== app[1]) {
        await runApp(app[1] as AppCommand, app[2]?.trim() ?? "");
        return "app" as const;
      }
      // Full paths from the server: the message may wait in a queue while the workspace moves to another folder.
      const attached = sent.length ? `\n\nAttached files:\n${sent.map((f) => `- ${f.path}`).join("\n")}` : "";
      // The CLI the command was picked for, not whatever the session shows now: the server refuses it if they differ.
      const head = /^\/(\S+)/.exec(text.trim())?.[1];
      const mentions = tied.filter((x) => text.includes(x.name));
      const routes = [...(via && via.name === head ? [via] : []), ...mentions];
      const claim = routes[0]?.agent ?? agent;
      // One message goes to one CLI: commands and skills picked for two cannot both be read.
      if (routes.some((r) => r.agent !== claim)) throw new Error(t("err.mixedCli"));
      await api.send(
        workspaceId,
        to,
        (text.trim() || "(see the attached files)") + attached,
        claim,
        mentions.length > 0,
      );
      return "sent" as const;
    },
    onSuccess: (done, { text: was, sent }) => {
      // Text typed (and a command picked) while this was sending belongs to the next message.
      if (textNow.current === was) {
        setText("");
        setViaCli(null);
        setTied([]);
      }
      // An fstack command sends nothing to a CLI: the attachments wait for the next message.
      if (done === "sent") setFiles((fs) => fs.filter((f) => !sent.some((x) => x.id === f.id)));
    },
  });
  const submit = (via = viaCli, bind = tied) =>
    (text.trim() || ready.length) && !pending && !send.isPending && send.mutate({ text, sent: ready, via, tied: bind });
  /** The route a "/" menu entry stands for: a CLI command's name, or null for fstack's own. */
  const routeOf = (item: MenuItem): Route | null =>
    item.key.startsWith("cli:") && agent ? { name: item.key.split(":").slice(2).join(":"), agent } : null;

  const attach = (list: FileList) => {
    for (const file of Array.from(list)) {
      const id = nextId++;
      const name = file.name || "pasted";
      const done = (patch: Partial<Attachment>) =>
        setFiles((fs) => fs.map((f) => (f.id === id ? { ...f, ...patch } : f)));
      setFiles((fs) => [...fs, { id, name }]);
      if (file.size > MAX_FILE) {
        done({ error: t("composer.fileTooBig") });
        continue;
      }
      base64(file)
        .then((data) => api.attach(workspaceId, name, data))
        .then((r) => done({ path: r.path }))
        .catch((err: Error) => done({ error: err.message }));
    }
  };

  /** A codex skill mentioned by "$": the message is bound to the CLI it was listed for. */
  const tieOf = (item: MenuItem): Route | null =>
    trigger?.char === "$" && !item.lead && agent && item.key.startsWith("cli:")
      ? { name: item.insert.trim(), agent }
      : null;
  const pick = (item: MenuItem) => {
    if (!trigger) return;
    const byName =
      !!item.lead &&
      !!text.slice(0, trigger.start).trim() &&
      /^\/\w/.test((text.slice(0, trigger.start) + text.slice(caret)).trimStart());
    // A "/" pick says which command the message is, and so does a "$" skill that goes in as the leading command; one
    // added by name inside another command's arguments does not change it.
    if (trigger.char === "/" || (item.lead && !byName)) setViaCli(routeOf(item));
    const tie = tieOf(item);
    if (tie) setTied((x) => [...x, tie]);
    let next = text.slice(0, trigger.start) + item.insert + text.slice(caret);
    let at = trigger.start + item.insert.length;
    if (item.lead && text.slice(0, trigger.start).trim()) {
      const rest = (text.slice(0, trigger.start) + text.slice(caret)).trimStart();
      // One command per message: with one already at the start, the skill goes in by name for the model to load.
      next = /^\/\w/.test(rest)
        ? text.slice(0, trigger.start) + `${item.label.slice(1)} ` + text.slice(caret)
        : item.insert + rest;
      at = /^\/\w/.test(rest) ? trigger.start + item.label.length : next.length;
    }
    setText(next);
    setCaret(at);
    setActive(0);
    requestAnimationFrame(() => area.current?.setSelectionRange(at, at));
  };
  const shown = Math.min(active, items.length - 1);

  return (
    <form
      className="px-6 pt-2 pb-5"
      onSubmit={(e) => {
        e.preventDefault();
        submit();
      }}
      onDragOver={(e) => {
        if (!e.dataTransfer.types.includes("Files")) return;
        e.preventDefault();
        setDragging(true);
      }}
      onDragLeave={(e) => !e.currentTarget.contains(e.relatedTarget as Node) && setDragging(false)}
      onDrop={(e) => {
        setDragging(false);
        if (!e.dataTransfer.files.length) return;
        e.preventDefault();
        attach(e.dataTransfer.files);
      }}
    >
      <div
        className={cn(
          "relative mx-auto max-w-3xl rounded-2xl border bg-background shadow-sm transition-colors focus-within:border-foreground/30",
          dragging && "border-dashed border-foreground",
        )}
      >
        {trigger && (
          <CommandMenu
            items={items}
            active={shown}
            note={trigger.char === "/" && agent === "codex" ? t("cmd.codexSlash") : undefined}
            onPick={pick}
            onHover={setActive}
          />
        )}
        {files.length > 0 && (
          <ul className="flex flex-wrap gap-1.5 px-3 pt-3" aria-label={t("composer.files")}>
            {files.map((f) => (
              <li
                key={f.id}
                title={f.error ?? f.path}
                className={cn(
                  "inline-flex h-7 max-w-64 items-center gap-1.5 rounded-full border pr-1 pl-2.5 text-xs",
                  f.error && "border-dashed text-muted-foreground",
                )}
              >
                {f.path || f.error ? (
                  <FileText className="size-3.5 shrink-0" />
                ) : (
                  <LoaderCircle className="size-3.5 shrink-0 animate-spin" />
                )}
                <span className={cn("truncate", f.error && "line-through")}>{f.name}</span>
                <button
                  type="button"
                  aria-label={t("composer.removeFile", { name: f.name })}
                  onClick={() => setFiles((fs) => fs.filter((x) => x.id !== f.id))}
                  className="grid size-5 shrink-0 place-items-center rounded-full hover:bg-accent"
                >
                  <X className="size-3" />
                </button>
              </li>
            ))}
          </ul>
        )}
        <Textarea
          ref={area}
          aria-label={t("composer.label", { name: to })}
          role="combobox"
          aria-expanded={!!trigger}
          aria-controls={trigger ? "composer-menu" : undefined}
          aria-activedescendant={trigger && items.length ? `composer-opt-${shown}` : undefined}
          aria-autocomplete="list"
          value={text}
          onChange={(e) => {
            setText(e.target.value);
            setNavigated(false);
            if (!e.target.value.trim()) {
              setViaCli(null);
              setTied([]);
            }
            setCaret(e.target.selectionStart);
            setMenuClosed(false);
            setActive(0);
          }}
          onSelect={(e) => setCaret(e.currentTarget.selectionStart)}
          onBlur={() => setMenuClosed(true)}
          onFocus={() => setMenuClosed(false)}
          onPaste={(e) => {
            if (!e.clipboardData.files.length) return;
            e.preventDefault();
            attach(e.clipboardData.files);
          }}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing) return;
            if (trigger && items.length) {
              const n = items.length;
              if (e.key === "ArrowDown" || e.key === "ArrowUp") {
                e.preventDefault();
                setNavigated(true);
                setActive((shown + (e.key === "ArrowDown" ? 1 : n - 1)) % n);
                return;
              }
              // Enter on a command already typed in full sends it instead of picking it again.
              const typed = text.slice(trigger.start, caret).trim() === items[shown].insert.trim();
              if (e.key === "Tab" || (e.key === "Enter" && !e.shiftKey && !typed)) {
                e.preventDefault();
                pick(items[shown]);
                return;
              }
              // Sent as the entry chosen with the arrow keys, else as the one picked before (the CLI's or fstack's).
              if (e.key === "Enter" && !e.shiftKey && trigger.char === "/") {
                e.preventDefault();
                submit(navigated ? routeOf(items[shown]) : (viaCli ?? routeOf(items[shown])));
                return;
              }
              // A skill typed in full is sent bound like a picked one.
              const tie = e.key === "Enter" && !e.shiftKey ? tieOf(items[shown]) : null;
              if (tie) {
                e.preventDefault();
                submit(viaCli, [...tied, tie]);
                return;
              }
            }
            if (trigger && e.key === "Escape") {
              e.preventDefault();
              setMenuClosed(true);
              return;
            }
            if (e.key === "Enter" && !e.shiftKey) {
              e.preventDefault();
              submit();
            }
          }}
          placeholder={to === "orchestrator" ? t("composer.lead") : t("composer.direct", { name: to })}
          className="max-h-64 min-h-14 resize-none border-0 bg-transparent px-4 pt-3.5 text-[0.9375rem] shadow-none focus-visible:ring-0 dark:bg-transparent"
        />
        <div className="flex items-end gap-2 px-3 pb-3">
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="shrink-0 rounded-full"
            aria-label={t("composer.attach")}
            title={t("composer.attach")}
            onClick={() => picker.current?.click()}
          >
            <Paperclip />
          </Button>
          <input
            ref={picker}
            type="file"
            multiple
            hidden
            onChange={(e) => {
              if (e.target.files) attach(e.target.files);
              e.target.value = "";
            }}
          />
          <div
            role="group"
            aria-label={t("composer.sendTo")}
            className="flex min-w-0 flex-1 flex-wrap gap-1.5 self-center"
          >
            {sessions.map((s) => (
              <button
                key={s.name}
                type="button"
                aria-pressed={to === s.name}
                onClick={() => onToChange(s.name)}
                className="inline-flex h-7 items-center gap-1.5 rounded-full border px-2.5 text-xs text-muted-foreground transition-colors hover:bg-accent hover:text-foreground aria-pressed:border-foreground aria-pressed:bg-foreground aria-pressed:text-background"
              >
                <AgentMark agent={s.agent} className="size-3.5" />
                {s.name}
              </button>
            ))}
          </div>
          <span className="hidden pb-1.5 text-xs whitespace-nowrap text-muted-foreground md:inline">
            {t("composer.hint")}
          </span>
          <Button
            type="submit"
            size="icon"
            className="shrink-0 rounded-full"
            aria-label={t("composer.send")}
            disabled={(!text.trim() && !ready.length) || pending || send.isPending}
          >
            <ArrowUp />
          </Button>
        </div>
      </div>
      {send.error && (
        <p role="alert" className="mx-auto mt-2 max-w-3xl px-2 text-xs">
          {send.error.message}
        </p>
      )}
    </form>
  );
}

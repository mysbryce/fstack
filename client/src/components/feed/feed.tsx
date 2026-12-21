import { type ReactNode, useEffect, useLayoutEffect, useRef, useState } from "react";
import { ChevronRight, CircleHelp, Cpu, Hourglass, TriangleAlert, Wrench } from "lucide-react";
import { AgentAvatar, AgentMark } from "@/components/common/agent-mark";
import { TurnMeta } from "@/components/feed/usage";
import { Md } from "@/components/common/markdown";
import { useFormat, useT, type T } from "@/lib/prefs";
import type { MessageKey } from "@shared/i18n";
import {
  REPORT_FIELDS,
  reportText,
  type AgentKind,
  type Health,
  type HealthState,
  type LogEntry,
  type Report,
  type Session,
} from "@shared/types";
import { cn } from "@/lib/utils";

interface Who {
  agent: AgentKind | "user" | "app";
  lead: boolean;
}
function useLookup(sessions: Session[]) {
  return (name: string | undefined): Who | null => {
    if (name === "user" || name === "app") return { agent: name, lead: false };
    const s = sessions.find((x) => x.name === name);
    return s ? { agent: s.agent, lead: s.role === "orchestrator" } : null;
  };
}
type Lookup = ReturnType<typeof useLookup>;

type EntryItem = { kind: "entry"; entry: LogEntry; sentTo: string[] };
type Item = EntryItem | { kind: "tools"; id: number; entries: LogEntry[] };
interface Turn {
  id: number;
  at: number;
  items: Item[];
  answered: boolean;
}

/** A turn starts at each message from the user. A worker's reply and its forward to the sender become one item. */
function buildTurns(entries: LogEntry[]): Turn[] {
  const turns: Turn[] = [];
  const replies = new Map<string, EntryItem>();
  let turn: Turn | undefined;
  for (const e of entries) {
    const fromUser = e.kind === "message" && e.from === "user";
    if (!turn || (fromUser && turn.answered)) {
      turn = { id: e.id, at: e.at, items: [], answered: false };
      turns.push(turn);
    }
    if (!fromUser) turn.answered = true;

    const last = turn.items.at(-1);
    if (e.kind === "activity") {
      if (last?.kind === "tools") last.entries.push(e);
      else turn.items.push({ kind: "tools", id: e.id, entries: [e] });
      continue;
    }
    // A worker's sessions get its report, not its whole reply, so the forward is matched on the report.
    const key = `${e.from}\n${e.kind === "reply" && e.report ? reportText(e.report) : e.text}`;
    const reply = e.kind === "message" && !fromUser ? replies.get(key) : undefined;
    if (reply) {
      reply.sentTo.push(e.to ?? "");
      continue;
    }
    const item: EntryItem = { kind: "entry", entry: e, sentTo: [] };
    turn.items.push(item);
    if (e.kind === "reply") replies.set(key, item);
  }
  return turns;
}

function displayName(name: string, t: T) {
  return name === "user" ? t("common.you") : name === "app" ? t("common.app") : name;
}

function Mark({ name, lookup }: { name: string; lookup: Lookup }) {
  const who = lookup(name);
  return who && <AgentMark agent={who.agent} className="size-3.5" />;
}

/** Caps tall content with a fade; the full text is one click away. */
function Collapsible({ children, className }: { children: ReactNode; className?: string }) {
  const t = useT();
  const ref = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState(false);
  const [tall, setTall] = useState(false);
  useLayoutEffect(() => {
    const el = ref.current;
    if (el && !open) setTall(el.scrollHeight > el.clientHeight + 8);
  }, [open, children]);
  return (
    <div className={className}>
      <div
        ref={ref}
        className={cn(
          !open && "max-h-[26rem] overflow-hidden",
          !open && tall && "[mask-image:linear-gradient(to_bottom,black_75%,transparent)]",
        )}
      >
        {children}
      </div>
      {tall && (
        <button
          type="button"
          onClick={() => setOpen(!open)}
          className="mt-2 rounded-full border bg-background px-3 py-1 text-xs text-muted-foreground transition-colors hover:text-foreground"
        >
          {open ? t("feed.collapse") : t("feed.showAll")}
        </button>
      )}
    </div>
  );
}

function useNow(every = 1000) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const id = setInterval(() => setNow(Date.now()), every);
    return () => clearInterval(id);
  }, [every]);
  return now;
}

function Elapsed({ since }: { since: number }) {
  const s = Math.max(0, Math.floor((useNow() - since) / 1000));
  return (
    <span className="tabular-nums">
      {Math.floor(s / 60)}:{String(s % 60).padStart(2, "0")}
    </span>
  );
}

/** Shown while an agent works but has not written its answer yet. */
function Brewing({ since }: { since: number }) {
  const t = useT();
  const words = t("feed.brewing").split("|");
  const word = words[Math.floor((useNow(2800) - since) / 2800) % words.length];
  return (
    <span className="flex items-center gap-2">
      <span aria-hidden className="dots">
        <span />
        <span />
        <span />
      </span>
      <span key={word} className="rise text-foreground">
        {word}
      </span>
      <Elapsed since={since} />
    </span>
  );
}

function Typing({ since }: { since: number }) {
  const t = useT();
  return (
    <span className="flex items-center gap-2">
      <span aria-hidden className="typing size-1.5 rounded-full bg-current" />
      {t("feed.typing")}
      <Elapsed since={since} />
    </span>
  );
}

function ReplyCard({
  name,
  agent,
  lookup,
  meta,
  live,
  children,
}: {
  name: string;
  /** The CLI that wrote it, when known: the session may run another one now. */
  agent?: AgentKind;
  lookup: Lookup;
  meta: ReactNode;
  live?: boolean;
  children: ReactNode;
}) {
  const found = lookup(name);
  const who = found && agent ? { ...found, agent } : found;
  return (
    <article
      className={cn(
        "relative overflow-hidden rounded-2xl border px-5 pt-4 pb-5",
        who?.lead ? "bg-background shadow-sm" : "bg-surface",
      )}
    >
      {live && (
        <span aria-hidden className="absolute inset-x-0 top-0 h-px overflow-hidden">
          <span className="run-line block h-full w-1/4 bg-foreground" />
        </span>
      )}
      <header className="mb-3 flex items-center gap-2.5">
        {who && <AgentAvatar agent={who.agent} ringed={who.lead} className="size-7" />}
        <span className="text-sm font-semibold">{name}</span>
        {who && who.agent !== "user" && who.agent !== "app" && (
          <span className="text-xs text-muted-foreground">{who.agent}</span>
        )}
        <span className="ml-auto flex items-center gap-2 text-xs text-muted-foreground tabular-nums">{meta}</span>
      </header>
      {children}
    </article>
  );
}

/** A worker's terse report, in the reader's language: agents write it for each other, the app labels it for people. */
function ReportView({ report }: { report: Report }) {
  const t = useT();
  const loud = report.status === "blocked" || report.status === "failed";
  const lines = report.body
    .split("\n")
    .map((l) => l.trim())
    .filter(Boolean)
    .map((l) => {
      const m = /^([a-z]+)\s*:\s*(.*)$/i.exec(l);
      const key = m && REPORT_FIELDS.find((f) => f === m[1].toLowerCase());
      return key ? { key, value: m[2] } : { key: null, value: l };
    });
  return (
    <section className="grid gap-2.5" aria-label={t("report.title")}>
      <span
        className={cn(
          "w-fit rounded-full border px-2.5 py-0.5 text-xs",
          loud && "font-semibold",
          {
            done: "border-ok/40 bg-ok/10 text-ok",
            partial: "border-warn/40 bg-warn/10 text-warn",
            blocked: "border-warn bg-warn/10 text-warn",
            failed: "border-bad bg-bad/10 text-bad",
          }[report.status],
        )}
      >
        {t(`report.${report.status}`)}
      </span>
      {lines.length > 0 && (
        <div className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1.5 text-sm">
          {lines.map((l, i) =>
            l.key ? (
              <p key={i} className="contents">
                <span className="text-muted-foreground">{t(`report.field.${l.key}`)}</span>
                <span className="min-w-0 break-words">{l.value}</span>
              </p>
            ) : (
              <p key={i} className="col-span-2 min-w-0 break-words">
                {l.value}
              </p>
            ),
          )}
        </div>
      )}
    </section>
  );
}

function Tools({ entries }: { entries: LogEntry[] }) {
  const t = useT();
  const names = [...new Set(entries.map((e) => e.from))];
  return (
    <details className="group text-xs text-muted-foreground">
      <summary className="flex cursor-pointer list-none items-center gap-2 rounded-lg px-2 py-1.5 transition-colors hover:bg-accent hover:text-foreground [&::-webkit-details-marker]:hidden">
        <ChevronRight className="size-3.5 shrink-0 transition-transform group-open:rotate-90" />
        <Wrench className="size-3.5 shrink-0" />
        <span className="shrink-0">{t("feed.tools", { names: names.join(", "), count: entries.length })}</span>
        <span className="min-w-0 truncate font-mono text-[0.6875rem] group-open:hidden">{entries.at(-1)?.text}</span>
      </summary>
      <ol className="mt-1 ml-[1.15rem] space-y-1.5 border-l py-1 pl-4">
        {entries.map((e) => (
          <li key={e.id} className="flex gap-2">
            <span className="shrink-0">{e.from}</span>
            <span className="min-w-0 font-mono text-[0.6875rem] break-all">{e.text}</span>
          </li>
        ))}
      </ol>
    </details>
  );
}

function ItemView({ item, lookup }: { item: Item; lookup: Lookup }) {
  const t = useT();
  const { time } = useFormat();
  if (item.kind === "tools") return <Tools entries={item.entries} />;
  const { entry, sentTo } = item;
  switch (entry.kind) {
    case "notice":
      return (
        <p
          className={cn(
            "mx-auto w-fit max-w-[90%] rounded-2xl bg-muted px-3.5 py-1.5 text-center text-xs leading-relaxed whitespace-pre-line text-muted-foreground",
            entry.key && NOTICE_TONE[entry.key],
          )}
        >
          {entry.key ? t(entry.key, entry.params) : entry.text}
          {/* A turn with no reply card (stopped, failed, retrying, dispatches only) shows its numbers here. */}
          {entry.stat && (
            <>
              <br />
              <TurnMeta stat={entry.stat} />
            </>
          )}
        </p>
      );
    case "activity":
      return null;
    case "reply": {
      const meta = (
        <>
          {sentTo.length > 0 && <span>{t("feed.sentTo", { names: sentTo.join(", ") })}</span>}
          {entry.stat && <TurnMeta stat={entry.stat} />}
          <time>{time.format(entry.at)}</time>
        </>
      );
      // The orchestrator's answer is what the user came for; worker output is capped.
      return (
        <ReplyCard name={entry.from} agent={entry.agent ?? entry.stat?.agent} lookup={lookup} meta={meta}>
          <div className="grid gap-4">
            {entry.report && <ReportView report={entry.report} />}
            {entry.text &&
              (lookup(entry.from)?.lead ? (
                <Md text={entry.text} />
              ) : (
                <Collapsible>
                  <Md text={entry.text} />
                </Collapsible>
              ))}
          </div>
        </ReplyCard>
      );
    }
    case "message":
      if (entry.from === "user") {
        return (
          <article className="ml-auto flex max-w-[80%] flex-col items-end gap-1">
            <Collapsible className="rounded-2xl rounded-br-md bg-muted px-4 py-2.5 text-[0.9375rem] leading-relaxed">
              <p className="break-words whitespace-pre-wrap">{entry.text}</p>
            </Collapsible>
            <span className="flex items-center gap-1.5 px-1 text-xs text-muted-foreground">
              {entry.to !== "orchestrator" && (
                <>
                  {t("feed.to")} <Mark name={entry.to ?? ""} lookup={lookup} /> {entry.to}
                </>
              )}
              <time className="tabular-nums">{time.format(entry.at)}</time>
            </span>
          </article>
        );
      }
      return (
        <details className="group rounded-xl border text-sm open:bg-surface">
          <summary className="flex cursor-pointer list-none items-center gap-1.5 rounded-xl px-3 py-2 text-muted-foreground transition-colors hover:text-foreground [&::-webkit-details-marker]:hidden">
            <ChevronRight className="size-3.5 shrink-0 transition-transform group-open:rotate-90" />
            <Mark name={entry.from} lookup={lookup} />
            <span className="shrink-0 font-medium text-foreground">{displayName(entry.from, t)}</span>
            <span className="shrink-0">{t("feed.handoff")}</span>
            <Mark name={entry.to ?? ""} lookup={lookup} />
            <span className="shrink-0 font-medium text-foreground">{displayName(entry.to ?? "", t)}</span>
            {entry.meta && (
              <span
                className="shrink-0 rounded-full bg-muted px-2 py-0.5 font-mono text-[0.6875rem]"
                title={t("feed.turnConfig")}
              >
                {entry.meta}
              </span>
            )}
            <span className="min-w-0 flex-1 truncate pl-1 group-open:invisible">{entry.text.split("\n", 1)[0]}</span>
            <time className="shrink-0 text-xs tabular-nums">{time.format(entry.at)}</time>
          </summary>
          <Md text={entry.text} className="border-t px-4 py-3" />
        </details>
      );
  }
}

/** Notices that need the user's eye: red when something failed, amber when work waits or slows down. */
const NOTICE_TONE: Partial<Record<MessageKey, string>> = {
  "note.failed": "bg-bad/10 text-bad",
  "note.disabled": "bg-bad/10 text-bad",
  "note.protocolError": "bg-bad/10 text-bad",
  "note.retry": "bg-warn/10 text-warn",
  "note.fallback": "bg-warn/10 text-warn",
  "note.toFallback": "bg-warn/10 text-warn",
  "note.limited": "bg-warn/10 text-warn",
  "note.allLimited": "bg-warn/10 text-warn",
  "note.budgetWarn": "bg-warn/10 text-warn",
  "note.budgetPause": "bg-warn/10 text-warn",
  "note.autoPause": "bg-warn/10 text-warn",
  "note.protocolPause": "bg-warn/10 text-warn",
  "note.waiting": "bg-warn/10 text-warn",
  "note.stalled": "bg-warn/10 text-warn",
  "note.reviewWaiting": "bg-info/10 text-info",
  "note.reviewApproved": "bg-ok/10 text-ok",
  "note.primary": "bg-ok/10 text-ok",
};

const HEALTH_ICON: Record<HealthState, typeof Cpu> = {
  quiet: Hourglass,
  busy: Cpu,
  waiting: CircleHelp,
  stalled: TriangleAlert,
};

/** How a CLI that has gone quiet looks from outside. Waiting and stalled stand out: they may need the user. */
function HealthChip({ health }: { health: Health }) {
  const t = useT();
  const Icon = HEALTH_ICON[health.state];
  const loud = health.state === "waiting" || health.state === "stalled";
  return (
    <span
      title={t(`health.${health.state}Title`)}
      className={cn(
        "flex items-center gap-1 rounded-full border px-2 py-0.5 text-[0.6875rem]",
        loud ? "border-warn bg-warn/10 font-semibold text-warn" : "text-muted-foreground",
      )}
    >
      <Icon className="size-3" /> {t(`health.${health.state}`)}
    </span>
  );
}

function HealthDetails({ health }: { health: Health }) {
  const t = useT();
  const { time } = useFormat();
  return (
    <details open={health.state === "waiting" || health.state === "stalled"} className="group text-sm">
      <summary className="flex w-fit cursor-pointer list-none items-center gap-1.5 text-xs text-muted-foreground hover:text-foreground [&::-webkit-details-marker]:hidden">
        <ChevronRight className="size-3.5 transition-transform group-open:rotate-90" />
        {t("health.details")}
      </summary>
      <div className="mt-2 grid gap-3 border-l-2 pl-3 text-xs">
        <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1">
          <dt className="text-muted-foreground">{t("health.lastOutput")}</dt>
          <dd>
            <Elapsed since={health.lastOutputAt} />
          </dd>
          <dt className="text-muted-foreground">{t("health.cpu")}</dt>
          <dd className="tabular-nums">
            {health.cpu === null ? t("health.cpuUnknown") : `${Math.round(health.cpu * 100)}%`}
          </dd>
          <dt className="text-muted-foreground">{t("health.checked")}</dt>
          <dd className="tabular-nums">{time.format(health.checkedAt)}</dd>
        </dl>
        {health.procs.length > 0 && (
          <div>
            <p className="mb-1 text-muted-foreground">{t("health.procs", { n: health.procs.length })}</p>
            <ul className="grid gap-0.5 font-mono text-[0.6875rem]">
              {health.procs.map((p) => (
                <li key={p.pid} className="truncate" title={p.cmd}>
                  <span className="text-muted-foreground tabular-nums">{p.pid}</span> {p.cmd || p.name}
                </li>
              ))}
            </ul>
          </div>
        )}
        {health.output.trim() && (
          <div>
            <p className="mb-1 text-muted-foreground">{t("health.output")}</p>
            <pre className="max-h-40 overflow-auto rounded-lg bg-muted p-2 font-mono text-[0.6875rem] whitespace-pre-wrap">
              {health.output.trim()}
            </pre>
          </div>
        )}
      </div>
    </details>
  );
}

/** A session that is working right now: what it is thinking, its latest tool, then its answer as it streams. */
function LiveCard({
  session,
  draft,
  thinking,
  health,
  tool,
  lookup,
}: {
  session: Session;
  draft?: string;
  thinking?: string;
  health?: Health;
  tool?: string;
  lookup: Lookup;
}) {
  const t = useT();
  const since = session.startedAt ?? Date.now();
  const meta = (
    <span className="flex items-center gap-3">
      {draft ? <Typing since={since} /> : <Brewing since={since} />}
      {health && <HealthChip health={health} />}
    </span>
  );
  return (
    <ReplyCard name={session.name} lookup={lookup} live meta={meta}>
      <div className="grid gap-3">
        {thinking && (
          <details open={!draft} className="group text-sm">
            <summary className="flex w-fit cursor-pointer list-none items-center gap-1.5 text-xs text-muted-foreground hover:text-foreground [&::-webkit-details-marker]:hidden">
              <ChevronRight className="size-3.5 transition-transform group-open:rotate-90" />
              {t("feed.thoughts")}
            </summary>
            <p className="mt-2 max-h-40 overflow-y-auto border-l-2 pl-3 leading-relaxed whitespace-pre-wrap text-muted-foreground italic">
              {thinking.length > 1200 ? `…${thinking.slice(-1200)}` : thinking}
            </p>
          </details>
        )}
        {tool && !draft && (
          <p className="flex min-w-0 items-center gap-2 text-xs text-muted-foreground">
            <Wrench className="size-3.5 shrink-0" />
            <span className="shrink-0">{t("feed.latest")}</span>
            <span className="min-w-0 truncate font-mono text-[0.6875rem]">{tool}</span>
          </p>
        )}
        {draft && (
          <Md text={draft.length > 1500 ? `…${draft.slice(-1500)}` : draft} className="text-muted-foreground" />
        )}
        {health && <HealthDetails health={health} />}
      </div>
    </ReplyCard>
  );
}

export function Feed({
  log,
  sessions,
  drafts,
  thinking,
  health,
  focus,
}: {
  log: LogEntry[];
  sessions: Session[];
  drafts: Record<string, string>;
  thinking: Record<string, string>;
  health: Record<string, Health>;
  focus: string | null;
}) {
  const t = useT();
  const { time } = useFormat();
  const lookup = useLookup(sessions);
  const scroller = useRef<HTMLDivElement>(null);
  const pinned = useRef(true);
  // Notices about the focused session (by name) and workspace-wide ones (paused, budget) stay in view.
  const entries = focus
    ? log.filter(
        (e) =>
          e.from === focus ||
          e.to === focus ||
          (e.kind === "notice" && (e.params?.name === focus || !e.params || !("name" in e.params))),
      )
    : log;
  const live = sessions.filter((s) => (s.status === "running" || drafts[s.name]) && (!focus || s.name === focus));
  const turns = buildTurns(entries);

  /** The newest tool call of a running session, if it came after the turn began. */
  const latestTool = (s: Session) => {
    const last = log.findLast((e) => e.from === s.name);
    return last?.kind === "activity" && last.at >= (s.startedAt ?? 0) ? last.text : undefined;
  };

  useLayoutEffect(() => {
    const el = scroller.current;
    if (el && pinned.current) el.scrollTop = el.scrollHeight;
  }, [entries.length, drafts, thinking, health, live.length]);

  // The feed shrinking (the composer grew a line, the window got shorter) must not leave its end behind the composer.
  useEffect(() => {
    const el = scroller.current;
    if (!el) return;
    const watch = new ResizeObserver(() => {
      if (pinned.current) el.scrollTop = el.scrollHeight;
    });
    watch.observe(el);
    return () => watch.disconnect();
  }, []);

  return (
    <div
      ref={scroller}
      onScroll={(e) => {
        const el = e.currentTarget;
        pinned.current = el.scrollHeight - el.scrollTop - el.clientHeight < 80;
      }}
      className="min-h-0 flex-1 overflow-y-auto"
    >
      <div className="mx-auto flex max-w-3xl flex-col gap-10 px-6 py-8">
        {turns.length === 0 && live.length === 0 && (
          <div className="py-24 text-center">
            <p className="text-lg font-medium">{focus ? t("feed.emptyFocus", { name: focus }) : t("feed.empty")}</p>
            {!focus && (
              <p className="mx-auto mt-2 max-w-md text-sm leading-relaxed text-muted-foreground">
                {t("feed.emptyHint")}
              </p>
            )}
          </div>
        )}
        {turns.map((turn, i) => (
          <section key={turn.id} aria-label={t("feed.turn", { n: i + 1 })} className="flex flex-col gap-3">
            <div aria-hidden className="flex items-center gap-3 text-xs text-muted-foreground">
              <span className="h-px flex-1 bg-border" />
              <span className="rounded-full border px-2.5 py-0.5 tabular-nums">
                {t("feed.turn", { n: i + 1 })}, {time.format(turn.at)}
              </span>
              <span className="h-px flex-1 bg-border" />
            </div>
            {turn.items.map((item) => (
              <ItemView key={item.kind === "tools" ? item.id : item.entry.id} item={item} lookup={lookup} />
            ))}
          </section>
        ))}
        {live.length > 0 && (
          <div aria-live="polite" aria-busy className="-mt-7 flex flex-col gap-3">
            {live.map((s) => (
              <LiveCard
                key={s.name}
                session={s}
                draft={drafts[s.name]}
                thinking={thinking[s.name]}
                health={health[s.name]}
                tool={latestTool(s)}
                lookup={lookup}
              />
            ))}
          </div>
        )}
      </div>
    </div>
  );
}

import { useQuery } from "@tanstack/react-query";
import { api } from "@/lib/api";
import { useT } from "@/lib/prefs";
import type { AgentKind, CliCommand } from "@shared/types";
import type { MessageKey } from "@shared/i18n";
import { cn } from "@/lib/utils";

/** Commands fstack runs itself, before any CLI sees the text. */
export const APP_COMMANDS = ["stop", "stop-all", "resume", "goal", "task", "learn-my-flow", "interrogate"] as const;
export type AppCommand = (typeof APP_COMMANDS)[number];

export interface MenuItem {
  key: string;
  label: string;
  description: string;
  /** Replaces the trigger token. */
  insert: string;
  group: string;
  /** The CLI expands it only at the very start of a message (claude, agy): picked mid-text, it moves there. */
  lead?: boolean;
}

/** The token being typed at the caret: "/x" only at the very start of the message (CLIs expand it only there), "$x" anywhere. */
export function triggerAt(text: string, caret: number): { char: "/" | "$"; query: string; start: number } | null {
  const before = text.slice(0, caret);
  const m = /(^|\s)([/$])([\w:.-]*)$/.exec(before);
  if (!m) return null;
  const start = before.length - m[2].length - m[3].length;
  if (m[2] === "/" && start !== 0) return null;
  return { char: m[2] as "/" | "$", query: m[3].toLowerCase(), start };
}

/** How each CLI wants a skill or plugin named in a message. */
function mention(agent: AgentKind, c: CliCommand): string {
  if (agent !== "codex") return `/${c.name}`;
  // shortcut: codex plugin mention syntax comes from strings in the codex binary, not from a test run.
  return c.kind === "plugin" ? `[@${c.name}](plugin://${c.id ?? c.name})` : `$${c.name}`;
}

export function useMenuItems(
  workspaceId: string,
  cwd: string,
  agent: AgentKind | undefined,
  trigger: ReturnType<typeof triggerAt>,
): MenuItem[] {
  const t = useT();
  const { data: cli = [] } = useQuery({
    // Per folder: another folder has other project commands and skills.
    queryKey: ["commands", workspaceId, cwd, agent],
    queryFn: () => api.commands(workspaceId, agent!),
    enabled: !!agent && !!trigger,
    staleTime: 30_000,
  });
  if (!trigger || !agent) return [];
  const match = (name: string, description = "") =>
    !trigger.query || name.toLowerCase().includes(trigger.query) || description.toLowerCase().includes(trigger.query);
  const source = (c: CliCommand) => t(`cmd.source.${c.source}` as MessageKey);
  const items: MenuItem[] = [];
  if (trigger.char === "/") {
    for (const c of APP_COMMANDS) {
      if (match(c))
        items.push({
          key: `app:${c}`,
          label: `/${c}`,
          description: t(`cmd.${c}` as MessageKey),
          insert: `/${c} `,
          group: t("cmd.groupApp"),
        });
    }
    if (agent !== "codex") {
      for (const c of cli) {
        if (c.kind !== "plugin" && match(c.name, c.description)) {
          items.push({
            key: `cli:${c.kind}:${c.name}`,
            label: `/${c.name}${c.hint ? ` ${c.hint}` : ""}`,
            description: c.description || source(c),
            insert: `/${c.name} `,
            group: t("cmd.groupCli", { agent }),
          });
        }
      }
    }
  } else {
    for (const c of cli) {
      if (c.kind !== "command" && match(c.name, c.description)) {
        items.push({
          key: `cli:${c.kind}:${c.name}`,
          label: c.kind === "plugin" ? `@${c.name}` : `$${c.name}`,
          description: c.description || source(c),
          insert: `${mention(agent, c)} `,
          group: t(c.kind === "plugin" ? "cmd.groupPlugins" : "cmd.groupSkills", { agent }),
          lead: agent !== "codex",
        });
      }
    }
  }
  return items.slice(0, 80);
}

export function CommandMenu({
  items,
  active,
  note,
  onPick,
  onHover,
}: {
  items: MenuItem[];
  active: number;
  note?: string;
  onPick: (item: MenuItem) => void;
  onHover: (i: number) => void;
}) {
  const t = useT();
  return (
    <div className="absolute inset-x-0 bottom-full z-20 mb-2 max-h-72 overflow-y-auto rounded-xl border bg-popover p-1 text-popover-foreground shadow-lg">
      <ul role="listbox" id="composer-menu" aria-label={t("cmd.menu")}>
        {items.map((item, i) => (
          <li key={item.key}>
            {(i === 0 || items[i - 1].group !== item.group) && (
              <p className="px-2.5 pt-2 pb-1 text-[0.6875rem] font-medium tracking-wide text-muted-foreground uppercase">
                {item.group}
              </p>
            )}
            <button
              type="button"
              role="option"
              id={`composer-opt-${i}`}
              aria-selected={i === active}
              // Keep the caret in the textarea.
              onMouseDown={(e) => e.preventDefault()}
              onClick={() => onPick(item)}
              onMouseEnter={() => onHover(i)}
              className={cn("grid w-full gap-0.5 rounded-lg px-2.5 py-1.5 text-left", i === active && "bg-accent")}
            >
              <span className="truncate font-mono text-[0.8125rem]">{item.label}</span>
              {item.description && (
                <span className="line-clamp-1 text-xs text-muted-foreground">{item.description}</span>
              )}
            </button>
          </li>
        ))}
      </ul>
      {(note || !items.length) && <p className="px-2.5 py-2 text-xs text-muted-foreground">{note ?? t("cmd.none")}</p>}
    </div>
  );
}

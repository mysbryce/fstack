import { useState } from "react";
import { useMutation } from "@tanstack/react-query";
import { Circle, CircleAlert, CircleCheck, CircleDashed, CircleDot, CircleX, Pencil, Plus, X } from "lucide-react";
import { AgentMark } from "@/components/common/agent-mark";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { api } from "@/lib/api";
import { useT } from "@/lib/prefs";
import { parseTaskLine, TASK_STATUSES, type Board, type BoardEdit, type Session, type TaskStatus } from "@shared/types";
import { cn, OUTCOME_TONE } from "@/lib/utils";

export const TASK_ICON: Record<TaskStatus, typeof Circle> = {
  todo: Circle,
  doing: CircleDot,
  done: CircleCheck,
  partial: CircleDashed,
  blocked: CircleAlert,
  failed: CircleX,
};

/** The workspace goal and its tasks. Agents move tasks along; the user can edit everything here. */
export function TaskBoard({
  workspaceId,
  board,
  sessions,
}: {
  workspaceId: string;
  board: Board;
  sessions: Session[];
}) {
  const t = useT();
  const [goal, setGoal] = useState<string | null>(null);
  const [draft, setDraft] = useState("");
  const edit = useMutation({ mutationFn: (e: BoardEdit) => api.editBoard(workspaceId, e) });
  const done = board.tasks.filter((x) => x.status === "done").length;
  const total = board.tasks.length;

  const saveGoal = () => {
    if (goal !== null && goal.trim() !== board.goal) edit.mutate({ op: "goal", goal: goal.trim() });
    setGoal(null);
  };

  return (
    <div className="grid content-start gap-5 px-5 pb-4">
      <section aria-labelledby="goal-title" className="grid gap-1.5">
        <div className="flex items-center gap-2">
          <h3 id="goal-title" className="text-xs font-medium text-muted-foreground">
            {t("board.goal")}
          </h3>
          {goal === null && (
            <Button
              variant="ghost"
              size="icon-sm"
              className="ml-auto rounded-full"
              aria-label={t("board.goalEdit")}
              title={t("board.goalEdit")}
              onClick={() => setGoal(board.goal)}
            >
              <Pencil />
            </Button>
          )}
        </div>
        {goal === null ? (
          <p className={cn("text-sm leading-relaxed", !board.goal && "text-muted-foreground")}>
            {board.goal || t("board.goalEmpty")}
          </p>
        ) : (
          <Input
            autoFocus
            aria-label={t("board.goal")}
            value={goal}
            maxLength={500}
            placeholder={t("board.goalPlaceholder")}
            onChange={(e) => setGoal(e.target.value)}
            onBlur={saveGoal}
            onKeyDown={(e) => {
              if (e.key === "Enter") saveGoal();
              if (e.key === "Escape") setGoal(null);
            }}
          />
        )}
      </section>

      <section aria-label={t("rail.tabTasks")} className="grid gap-2">
        {total > 0 && (
          <div className="grid gap-1.5">
            <span className="text-xs text-muted-foreground tabular-nums">{t("board.progress", { done, total })}</span>
            <span className="h-1 overflow-hidden rounded-full bg-muted" aria-hidden>
              <span
                className="block h-full rounded-full bg-foreground transition-[width]"
                style={{ width: `${(done / total) * 100}%` }}
              />
            </span>
          </div>
        )}
        {total === 0 ? (
          <p className="text-xs leading-relaxed text-muted-foreground">{t("board.empty")}</p>
        ) : (
          <ul className="grid gap-1">
            {board.tasks.map((task) => {
              const Icon = TASK_ICON[task.status];
              const owner = sessions.find((s) => s.name === task.owner);
              return (
                <li key={task.id} className="group flex items-start gap-1.5 rounded-lg py-1 pr-1 hover:bg-background">
                  <Select
                    value={task.status}
                    onValueChange={(status) => edit.mutate({ op: "status", id: task.id, status: status as TaskStatus })}
                  >
                    <SelectTrigger
                      size="sm"
                      aria-label={t("board.status", { title: task.title })}
                      title={t(`task.${task.status}`)}
                      className="h-7 shrink-0 border-0 px-1.5 shadow-none dark:bg-transparent [&>svg:last-child]:hidden"
                    >
                      {/* Radix sets an item-aligned list only for a trigger with a value node: without one it sits off screen. */}
                      <SelectValue>
                        <Icon className={cn("size-4", OUTCOME_TONE[task.status] ?? "text-muted-foreground")} />
                      </SelectValue>
                    </SelectTrigger>
                    <SelectContent>
                      {TASK_STATUSES.map((st) => {
                        const I = TASK_ICON[st];
                        return (
                          <SelectItem key={st} value={st}>
                            <I /> {t(`task.${st}`)}
                          </SelectItem>
                        );
                      })}
                    </SelectContent>
                  </Select>
                  <span className="grid min-w-0 flex-1 gap-0.5 pt-1">
                    <span
                      className={cn(
                        "text-sm leading-snug break-words",
                        task.status === "done" && "text-muted-foreground line-through",
                      )}
                    >
                      {task.title}
                    </span>
                    {(task.owner || task.status !== "todo") && (
                      <span className="flex items-center gap-1 text-xs text-muted-foreground">
                        {owner && <AgentMark agent={owner.agent} className="size-3" />}
                        {task.owner && <span>{task.owner}</span>}
                        {task.owner && task.status !== "todo" && <span aria-hidden>·</span>}
                        {task.status !== "todo" && <span>{t(`task.${task.status}`)}</span>}
                      </span>
                    )}
                  </span>
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    className="shrink-0 rounded-full opacity-0 group-hover:opacity-100 focus-visible:opacity-100"
                    aria-label={t("board.remove", { title: task.title })}
                    title={t("board.remove", { title: task.title })}
                    onClick={() => edit.mutate({ op: "remove", id: task.id })}
                  >
                    <X />
                  </Button>
                </li>
              );
            })}
          </ul>
        )}
        <form
          className="flex gap-1.5"
          onSubmit={(e) => {
            e.preventDefault();
            const line = parseTaskLine(draft);
            if (!line) return;
            edit.mutate({ op: "add", ...line });
            setDraft("");
          }}
        >
          <Input
            aria-label={t("board.add")}
            value={draft}
            maxLength={300}
            placeholder={t("board.addPlaceholder")}
            onChange={(e) => setDraft(e.target.value)}
            className="h-8 text-sm"
          />
          <Button
            type="submit"
            size="icon-sm"
            variant="outline"
            className="size-8 shrink-0 rounded-lg"
            aria-label={t("board.add")}
            disabled={!draft.trim()}
          >
            <Plus />
          </Button>
        </form>
        {edit.error && <p className="rounded-lg bg-muted px-2.5 py-1.5 text-xs">{edit.error.message}</p>}
        <p className="text-xs leading-relaxed text-muted-foreground">{t("board.hint")}</p>
      </section>
    </div>
  );
}

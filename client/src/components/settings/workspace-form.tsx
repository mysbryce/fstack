import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { Check, Globe, Plus, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Textarea } from "@/components/ui/textarea";
import { AgentMark } from "@/components/common/agent-mark";
import { FolderPicker } from "@/components/settings/folder-picker";
import {
  AgentFields,
  AiChoice,
  DEFAULT,
  Field,
  LimitFields,
  PermissionChoice,
} from "@/components/settings/workspace-fields";
import { api } from "@/lib/api";
import type { MessageKey } from "@shared/i18n";
import { usePrefs, useT } from "@/lib/prefs";
import { AGENTS, type AgentConfig, type SharedVisibility, type Workspace, type WorkspaceConfig } from "@shared/types";

export const BLANK_WORKSPACE: WorkspaceConfig = {
  name: "",
  cwd: "",
  permission: "edit",
  allow: [],
  instructions: "",
  orchestrator: { agent: "claude", model: "", effort: "" },
  fallbacks: [],
  roster: [],
  agents: [...AGENTS],
  budget: 0,
  maxWorkers: 6,
  review: false,
};

const SHARED_TEXT: Record<SharedVisibility, MessageKey> = {
  "": "form.sharedAuto",
  on: "form.sharedOn",
  off: "form.sharedOff",
};

/** Bundled and learned skills, and whether each CLI here, and in every project, already has them. */
function Skills({ workspaceId }: { workspaceId: string }) {
  const t = useT();
  const queryClient = useQueryClient();
  const { data: skills } = useQuery({ queryKey: ["skills", workspaceId], queryFn: () => api.skills(workspaceId) });
  const install = useMutation({
    mutationFn: ({ name, everywhere }: { name: string; everywhere: boolean }) =>
      api.installSkill(workspaceId, name, everywhere),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ["skills", workspaceId] }),
  });
  if (!skills) return null;
  return (
    <div className="grid gap-2">
      <Label>{t("skills.title")}</Label>
      <p className="text-xs text-muted-foreground">{t("skills.hint")}</p>
      {skills.length === 0 && <p className="text-sm text-muted-foreground">{t("skills.none")}</p>}
      {skills.map((s) => {
        const all = AGENTS.every((a) => s.installed.includes(a));
        return (
          <div key={s.name} className="flex items-start gap-3 rounded-xl border p-3">
            <span className="grid min-w-0 flex-1 gap-1">
              <span className="flex items-center gap-2">
                <span className="font-mono text-sm font-medium">{s.name}</span>
                {s.learned && (
                  <span className="rounded-full border px-2 py-0.5 text-[0.6875rem] text-muted-foreground">
                    {t("skills.learned")}
                  </span>
                )}
              </span>
              <span className="text-xs leading-relaxed text-muted-foreground">{s.description}</span>
              <span className="flex flex-wrap gap-1.5 pt-0.5">
                {AGENTS.map((a) => (
                  <span
                    key={a}
                    className={`inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-[0.6875rem] ${s.installed.includes(a) ? "border-foreground/40 text-foreground" : "border-dashed text-muted-foreground"}`}
                  >
                    {s.installed.includes(a) ? (
                      <Check className="size-3" />
                    ) : (
                      <AgentMark agent={a} className="size-3" />
                    )}
                    {a}
                  </span>
                ))}
                {s.learned && (
                  <span
                    className={`inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-[0.6875rem] ${s.everywhere ? "border-foreground/40 text-foreground" : "border-dashed text-muted-foreground"}`}
                  >
                    {s.everywhere ? <Check className="size-3" /> : <Globe className="size-3" />}
                    {t("skills.everywhere")}
                  </span>
                )}
              </span>
            </span>
            <span className="flex shrink-0 flex-col items-end gap-1.5">
              <Button
                type="button"
                size="sm"
                variant={all ? "ghost" : "outline"}
                className="rounded-full"
                disabled={install.isPending}
                onClick={() => install.mutate({ name: s.name, everywhere: false })}
              >
                {all ? t("skills.reinstall") : t("skills.install")}
              </Button>
              {s.learned && (
                <Button
                  type="button"
                  size="sm"
                  variant={s.everywhere ? "ghost" : "outline"}
                  className="rounded-full"
                  disabled={install.isPending}
                  onClick={() => install.mutate({ name: s.name, everywhere: true })}
                >
                  {t("skills.installEverywhere")}
                </Button>
              )}
            </span>
          </div>
        );
      })}
      {install.error && <p className="rounded-xl bg-muted px-3 py-2 text-sm">{install.error.message}</p>}
    </div>
  );
}

export function WorkspaceDialog({
  open,
  onOpenChange,
  workspace,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  workspace?: Workspace;
}) {
  const t = useT();
  const defaults = usePrefs().workspace;
  const [form, setForm] = useState<WorkspaceConfig>(workspace ?? { ...BLANK_WORKSPACE, ...defaults });
  const [confirmDelete, setConfirmDelete] = useState(false);
  // New workspaces start with the few fields anyone can fill in; editing shows everything.
  const [advanced, setAdvanced] = useState(!!workspace);
  const queryClient = useQueryClient();
  const navigate = useNavigate();

  const save = useMutation({
    mutationFn: () => {
      // The main AI's CLI is always allowed: picking it is allowing it.
      const body = { ...form, agents: AGENTS.filter((a) => form.agents.includes(a) || a === form.orchestrator.agent) };
      return workspace ? api.update(workspace.id, body) : api.create(body);
    },
    onSuccess: (ws) => {
      void queryClient.invalidateQueries({ queryKey: ["workspaces"] });
      onOpenChange(false);
      if (!workspace) void navigate({ to: "/w/$id", params: { id: ws.id } });
    },
  });
  const remove = useMutation({
    mutationFn: () => api.remove(workspace!.id),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["workspaces"] });
      onOpenChange(false);
      void navigate({ to: "/" });
    },
  });

  const set = <K extends keyof WorkspaceConfig>(key: K, v: WorkspaceConfig[K]) => setForm((f) => ({ ...f, [key]: v }));
  const setMember = (i: number, patch: Partial<WorkspaceConfig["roster"][number]>) =>
    set(
      "roster",
      form.roster.map((r, j) => (j === i ? { ...r, ...patch } : r)),
    );
  const setFallback = (i: number, v: AgentConfig) =>
    set(
      "fallbacks",
      form.fallbacks.map((f, j) => (j === i ? v : f)),
    );

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-h-[90dvh] overflow-y-auto sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle className="text-lg">{workspace ? t("form.titleEdit") : t("form.titleNew")}</DialogTitle>
          <DialogDescription>{t("form.desc")}</DialogDescription>
        </DialogHeader>

        <form
          id="workspace-form"
          className="grid gap-5"
          onSubmit={(e) => {
            e.preventDefault();
            save.mutate();
          }}
        >
          <div className="grid gap-4 sm:grid-cols-2">
            <Field label={t("form.name")} htmlFor="ws-name">
              <Input
                id="ws-name"
                required
                value={form.name}
                onChange={(e) => set("name", e.target.value)}
                placeholder={t("form.namePh")}
              />
            </Field>
            <Field label={t("form.folder")} htmlFor="ws-cwd">
              <div className="flex gap-1.5">
                <Input
                  id="ws-cwd"
                  required
                  value={form.cwd}
                  // Explorer's "Copy as path" wraps the path in quotes.
                  onChange={(e) => set("cwd", e.target.value.trim().replace(/^"(.*)"$/, "$1"))}
                  placeholder="F:\Workspace\my-app"
                  className="font-mono text-xs"
                />
                <FolderPicker value={form.cwd} onPick={(p) => set("cwd", p)} />
              </div>
            </Field>
          </div>
          <p className="-mt-3 text-xs text-muted-foreground">{t("form.folderHint")}</p>

          <AiChoice form={form} set={set} />

          <button
            type="button"
            aria-expanded={advanced}
            aria-controls="ws-advanced"
            onClick={() => setAdvanced((v) => !v)}
            className="justify-self-start text-sm underline underline-offset-4 hover:text-muted-foreground"
          >
            {advanced ? t("form.advancedHide") : t("form.advanced")}
          </button>

          {advanced && (
            <div id="ws-advanced" className="grid gap-5">
              <Field label={t("form.orchModel")} hint={t("form.orchModelHint")}>
                <div className="grid gap-2 sm:grid-cols-[1fr_9rem]">
                  <AgentFields
                    idPrefix="orch"
                    value={form.orchestrator}
                    onChange={(v) => set("orchestrator", v)}
                    emptyLabel={t("common.default")}
                    pickAgent={false}
                  />
                </div>
              </Field>

              <div className="grid gap-2">
                <Label>{t("form.fallbacks")}</Label>
                <p className="text-xs text-muted-foreground">{t("form.fallbacksHint")}</p>
                {form.fallbacks.map((f, i) => (
                  <div key={i} className="grid gap-2 sm:grid-cols-[4.5rem_8rem_1fr_9rem_auto] sm:items-center">
                    <span className="text-xs text-muted-foreground">{t("form.fallbackN", { n: i + 1 })}</span>
                    <AgentFields
                      idPrefix={`f${i}`}
                      value={f}
                      onChange={(v) => setFallback(i, v)}
                      emptyLabel={t("common.default")}
                      agents={form.agents}
                    />
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon"
                      aria-label={t("form.removeFallback", { n: i + 1 })}
                      onClick={() =>
                        set(
                          "fallbacks",
                          form.fallbacks.filter((_, j) => j !== i),
                        )
                      }
                    >
                      <X />
                    </Button>
                  </div>
                ))}
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  className="justify-self-start"
                  onClick={() =>
                    set("fallbacks", [
                      ...form.fallbacks,
                      { agent: form.orchestrator.agent === "codex" ? "claude" : "codex", model: "", effort: "" },
                    ])
                  }
                >
                  <Plus /> {t("form.addFallback")}
                </Button>
              </div>

              <div className="grid gap-2">
                <Label>{t("form.team")}</Label>
                <p className="text-xs text-muted-foreground">{t("form.teamHint")}</p>
                {form.roster.map((r, i) => (
                  <div
                    key={i}
                    className="grid gap-2 rounded-xl border p-2 sm:grid-cols-[8rem_8rem_1fr_9rem_auto] sm:border-0 sm:p-0"
                  >
                    <Input
                      aria-label={t("form.nick")}
                      required
                      placeholder={t("form.nick")}
                      value={r.name}
                      onChange={(e) => setMember(i, { name: e.target.value.toLowerCase() })}
                    />
                    <AgentFields
                      idPrefix={`r${i}`}
                      value={r}
                      onChange={(v) => setMember(i, v)}
                      emptyLabel={t("common.auto")}
                      agents={form.agents}
                    />
                    <Select
                      value={r.shared || DEFAULT}
                      onValueChange={(v) => setMember(i, { shared: v === DEFAULT ? "" : (v as SharedVisibility) })}
                    >
                      <SelectTrigger
                        aria-label={t("form.sharedLabel")}
                        className="w-full sm:col-start-2 sm:col-end-4 sm:row-start-2"
                      >
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        <SelectItem value={DEFAULT}>{t(SHARED_TEXT[""])}</SelectItem>
                        <SelectItem value="on">{t(SHARED_TEXT.on)}</SelectItem>
                        <SelectItem value="off">{t(SHARED_TEXT.off)}</SelectItem>
                      </SelectContent>
                    </Select>
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon"
                      aria-label={t("form.removeMember", { name: r.name || t("form.thisMember") })}
                      onClick={() =>
                        set(
                          "roster",
                          form.roster.filter((_, j) => j !== i),
                        )
                      }
                    >
                      <X />
                    </Button>
                  </div>
                ))}
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  className="justify-self-start"
                  onClick={() =>
                    set("roster", [...form.roster, { name: "", agent: "codex", model: "", effort: "", shared: "" }])
                  }
                >
                  <Plus /> {t("form.addMember")}
                </Button>
              </div>

              <Field label={t("form.instructions")} htmlFor="ws-instructions" hint={t("form.instructionsHint")}>
                <Textarea
                  id="ws-instructions"
                  rows={4}
                  value={form.instructions}
                  onChange={(e) => set("instructions", e.target.value)}
                  placeholder={t("form.instructionsPh")}
                />
              </Field>

              <LimitFields form={form} set={set} />

              <PermissionChoice form={form} set={set} />

              {form.permission === "edit" && (
                <Field label={t("form.allow")} htmlFor="ws-allow" hint={t("form.allowHint")}>
                  <Textarea
                    id="ws-allow"
                    rows={3}
                    value={form.allow.join("\n")}
                    onChange={(e) => set("allow", e.target.value.split("\n"))}
                    placeholder={t("form.allowPh")}
                    className="font-mono text-xs"
                  />
                </Field>
              )}

              {workspace && <Skills workspaceId={workspace.id} />}
            </div>
          )}
        </form>

        {(save.error || remove.error) && (
          <p role="alert" className="rounded-xl bg-muted px-3 py-2 text-sm">
            {(save.error ?? remove.error)!.message}
          </p>
        )}

        <DialogFooter className="items-center gap-2 sm:justify-between">
          {workspace ? (
            <Button
              type="button"
              variant="ghost"
              disabled={remove.isPending}
              onClick={() => (confirmDelete ? remove.mutate() : setConfirmDelete(true))}
            >
              {confirmDelete ? t("form.deleteConfirm") : t("form.delete")}
            </Button>
          ) : (
            <span />
          )}
          <Button type="submit" form="workspace-form" disabled={save.isPending}>
            {workspace ? t("common.save") : t("form.create")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

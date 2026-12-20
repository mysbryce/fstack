import { useState, type ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import { Image as ImageIcon, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { AgentMark } from "@/components/common/agent-mark";
import { api } from "@/lib/api";
import type { MessageKey } from "@shared/i18n";
import { useT } from "@/lib/prefs";
import {
  AGENTS,
  IMAGE_AGENTS,
  type AgentConfig,
  type AgentKind,
  type Permission,
  type WorkspaceConfig,
  type WorkspaceDefaults,
} from "@shared/types";

export const PERMISSION_TEXT: Record<Permission, { label: MessageKey; detail: MessageKey }> = {
  read: { label: "perm.read", detail: "perm.read.detail" },
  edit: { label: "perm.edit", detail: "perm.edit.detail" },
  full: { label: "perm.full", detail: "perm.full.detail" },
};

// Radix Select cannot hold an empty value, so "" travels as this sentinel.
export const DEFAULT = "__default";
// The model list's last entry: type a model the CLI knows but its list does not show.
const CUSTOM = "__custom";

export function Field({
  label,
  htmlFor,
  hint,
  children,
}: {
  label: string;
  htmlFor?: string;
  hint?: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className="grid gap-1.5">
      <Label htmlFor={htmlFor}>{label}</Label>
      {children}
      {hint && <p className="text-xs text-muted-foreground">{hint}</p>}
    </div>
  );
}

export function AgentFields({
  value,
  onChange,
  emptyLabel,
  idPrefix,
  pickAgent = true,
  agents = AGENTS,
}: {
  value: AgentConfig;
  onChange: (v: AgentConfig) => void;
  emptyLabel: string;
  idPrefix: string;
  /** False where the CLI is picked elsewhere on the form. */
  pickAgent?: boolean;
  /** The CLIs the workspace allows. The current one stays listed, so a choice the user unchecked still shows. */
  agents?: readonly AgentKind[];
}) {
  const t = useT();
  const { data: catalog } = useQuery({ queryKey: ["catalog"], queryFn: api.catalog, staleTime: Infinity });
  const models = catalog?.[value.agent].models ?? [];
  // Efforts the chosen model takes, when its CLI says; else the CLI's own list.
  const effortsOf = (model: string) =>
    models.find((m) => m.id === model)?.efforts ?? catalog?.[value.agent].efforts ?? [];
  const efforts = effortsOf(value.model);
  // Which CLI "type my own" was chosen for: picking another CLI goes back to the list.
  const [custom, setCustom] = useState<AgentKind | null>(null);
  const typing = custom === value.agent || (!!value.model && !!catalog && !models.some((m) => m.id === value.model));
  return (
    <>
      {pickAgent && (
        <Select
          value={value.agent}
          onValueChange={(agent) => onChange({ agent: agent as AgentKind, model: "", effort: "" })}
        >
          <SelectTrigger aria-label="CLI" className="w-full">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {AGENTS.filter((a) => agents.includes(a) || a === value.agent).map((a) => (
              <SelectItem key={a} value={a}>
                <AgentMark agent={a} /> {a}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      )}
      {typing ? (
        <div className="flex gap-1">
          <Input
            id={`${idPrefix}-model`}
            aria-label="Model"
            autoFocus={custom === value.agent}
            placeholder={t("form.modelPh")}
            value={value.model}
            onChange={(e) => onChange({ ...value, model: e.target.value })}
            className="font-mono text-xs"
          />
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="shrink-0"
            aria-label={t("form.modelList")}
            title={t("form.modelList")}
            onClick={() => {
              setCustom(null);
              onChange({ ...value, model: "" });
            }}
          >
            <X />
          </Button>
        </div>
      ) : (
        <Select
          value={value.model || DEFAULT}
          onValueChange={(model) => {
            if (model === CUSTOM) return setCustom(value.agent);
            const next = model === DEFAULT ? "" : model;
            // An effort the new model does not take goes back to the default.
            onChange({ ...value, model: next, effort: effortsOf(next).includes(value.effort) ? value.effort : "" });
          }}
        >
          <SelectTrigger id={`${idPrefix}-model`} aria-label="Model" className="w-full">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value={DEFAULT}>{emptyLabel}</SelectItem>
            {models.map((m) => (
              <SelectItem key={m.id} value={m.id} title={m.id}>
                {m.label}
              </SelectItem>
            ))}
            <SelectItem value={CUSTOM}>{t("form.modelCustom")}</SelectItem>
          </SelectContent>
        </Select>
      )}
      <Select
        value={value.effort || DEFAULT}
        onValueChange={(effort) => onChange({ ...value, effort: effort === DEFAULT ? "" : effort })}
        disabled={!efforts.length && !value.effort}
      >
        <SelectTrigger aria-label="Effort" className="w-full">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectItem value={DEFAULT}>{emptyLabel}</SelectItem>
          {efforts.map((e) => (
            <SelectItem key={e} value={e}>
              {e}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </>
  );
}

// Values typed by WorkspaceConfig, so the form's own setter fits as it is.
type SetField = <K extends keyof WorkspaceDefaults>(key: K, v: WorkspaceConfig[K]) => void;

const CARD =
  "flex cursor-pointer gap-3 rounded-xl border p-3 transition-colors hover:bg-surface has-checked:border-foreground has-data-[state=checked]:border-foreground has-focus-visible:ring-2 has-focus-visible:ring-ring";

/** The AI the user talks to, and the CLIs the team may use. Shared by the workspace form and the settings page. */
export function AiChoice({ form, set }: { form: WorkspaceDefaults; set: SetField }) {
  const t = useT();
  return (
    <>
      <fieldset className="grid gap-2">
        <legend className="mb-2 text-sm font-medium">{t("form.ai")}</legend>
        <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
          {AGENTS.map((a) => (
            <label key={a} className={`${CARD} items-center gap-2 text-sm font-medium`}>
              <input
                type="radio"
                name="orch-agent"
                value={a}
                checked={form.orchestrator.agent === a}
                onChange={() => set("orchestrator", { agent: a, model: "", effort: "" })}
                className="accent-current"
              />
              <AgentMark agent={a} /> {a}
            </label>
          ))}
        </div>
        <p className="text-xs text-muted-foreground">{t("form.aiHint")}</p>
      </fieldset>

      <fieldset className="grid gap-2">
        <legend className="mb-2 text-sm font-medium">{t("form.agents")}</legend>
        <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
          {AGENTS.map((a) => {
            const main = form.orchestrator.agent === a;
            return (
              <label key={a} className={`${CARD} items-center gap-2 text-sm has-disabled:cursor-default`}>
                <Checkbox
                  checked={main || form.agents.includes(a)}
                  disabled={main}
                  onCheckedChange={(on) =>
                    set(
                      "agents",
                      AGENTS.filter((x) => (x === a ? on === true : form.agents.includes(x))),
                    )
                  }
                />
                <AgentMark agent={a} /> <span className="font-medium">{a}</span>
                {IMAGE_AGENTS.includes(a) && (
                  <ImageIcon
                    role="img"
                    aria-label={t("form.images")}
                    className="ml-auto size-4 shrink-0 text-muted-foreground"
                  >
                    <title>{t("form.images")}</title>
                  </ImageIcon>
                )}
              </label>
            );
          })}
        </div>
        <p className="text-xs text-muted-foreground">{t("form.agentsHint")}</p>
      </fieldset>
    </>
  );
}

export function PermissionChoice({ form, set }: { form: WorkspaceDefaults; set: SetField }) {
  const t = useT();
  return (
    <fieldset className="grid gap-2">
      <legend className="mb-2 text-sm font-medium">{t("form.permission")}</legend>
      {(Object.keys(PERMISSION_TEXT) as Permission[]).map((p) => (
        <label key={p} className={CARD}>
          <input
            type="radio"
            name="permission"
            value={p}
            checked={form.permission === p}
            onChange={() => set("permission", p)}
            className="mt-1 accent-current"
          />
          <span className="grid gap-0.5">
            <span className="text-sm font-medium">{t(PERMISSION_TEXT[p].label)}</span>
            <span className="text-xs text-muted-foreground">{t(PERMISSION_TEXT[p].detail)}</span>
          </span>
        </label>
      ))}
    </fieldset>
  );
}

/** Token budget, team size and review: what keeps a workspace's cost in check. */
export function LimitFields({ form, set }: { form: WorkspaceDefaults; set: SetField }) {
  const t = useT();
  const count = (v: string, max: number) => Math.min(max, Math.max(0, Math.floor(Number(v) || 0)));
  return (
    <>
      <Field label={t("form.budget")} htmlFor="ws-budget" hint={t("form.budgetHint")}>
        <Input
          id="ws-budget"
          type="number"
          inputMode="numeric"
          min={0}
          step={100000}
          value={form.budget || ""}
          onChange={(e) => set("budget", count(e.target.value, 1e12))}
          placeholder={t("form.budgetPh")}
          className="w-48 tabular-nums"
        />
      </Field>

      <Field label={t("form.maxWorkers")} htmlFor="ws-max-workers" hint={t("form.maxWorkersHint")}>
        <Input
          id="ws-max-workers"
          type="number"
          inputMode="numeric"
          min={0}
          max={50}
          value={form.maxWorkers || ""}
          onChange={(e) => set("maxWorkers", count(e.target.value, 50))}
          placeholder={t("form.budgetPh")}
          className="w-48 tabular-nums"
        />
      </Field>

      <label className={CARD}>
        <Checkbox checked={form.review} onCheckedChange={(on) => set("review", on === true)} className="mt-0.5" />
        <span className="grid gap-0.5">
          <span className="text-sm font-medium">{t("form.review")}</span>
          <span className="text-xs text-muted-foreground">{t("form.reviewHint")}</span>
        </span>
      </label>
    </>
  );
}

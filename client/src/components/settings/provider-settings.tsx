import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Pencil, Plus, Trash2, X } from "lucide-react";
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
import { Textarea } from "@/components/ui/textarea";
import { Field } from "@/components/settings/workspace-fields";
import { api } from "@/lib/api";
import { useT } from "@/lib/prefs";
import type { Provider, ProviderInput } from "@shared/types";

// An effort's JSON is edited as text and parsed on save.
type EffortDraft = { name: string; params: string };
type ModelDraft = { id: string; label: string; efforts: EffortDraft[] };

const effortJson = (name: string) => JSON.stringify({ reasoning_effort: name });

function useRefresh() {
  const qc = useQueryClient();
  // The workspace form's model lists come from the catalog, which now holds these models.
  return () =>
    Promise.all([qc.invalidateQueries({ queryKey: ["providers"] }), qc.invalidateQueries({ queryKey: ["catalog"] })]);
}

function ProviderDialog({ provider, onClose }: { provider: Provider | null; onClose: () => void }) {
  const t = useT();
  const refresh = useRefresh();
  const [name, setName] = useState(provider?.name ?? "");
  const [baseUrl, setBaseUrl] = useState(provider?.baseUrl ?? "");
  const [apiKey, setApiKey] = useState("");
  const [models, setModels] = useState<ModelDraft[]>(
    provider?.models.map((m) => ({
      ...m,
      efforts: m.efforts.map((e) => ({ name: e.name, params: JSON.stringify(e.params) })),
    })) ?? [{ id: "", label: "", efforts: [] }],
  );
  const [badJson, setBadJson] = useState("");
  const save = useMutation({
    mutationFn: (input: ProviderInput) => (provider ? api.updateProvider(provider.id, input) : api.addProvider(input)),
    onSuccess: async () => {
      await refresh();
      onClose();
    },
  });
  const setModel = (i: number, patch: Partial<ModelDraft>) =>
    setModels(models.map((m, j) => (j === i ? { ...m, ...patch } : m)));
  const setEffort = (i: number, k: number, patch: Partial<EffortDraft>) =>
    setModel(i, { efforts: models[i].efforts.map((e, j) => (j === k ? { ...e, ...patch } : e)) });

  const submit = () => {
    const list: ProviderInput["models"] = [];
    for (const m of models.filter((x) => x.id.trim() || x.label.trim() || x.efforts.length)) {
      const efforts = [];
      for (const e of m.efforts) {
        let params: unknown;
        try {
          params = JSON.parse(e.params.trim() || "{}");
        } catch {
          // Not JSON: the check below reports it.
        }
        if (!params || typeof params !== "object" || Array.isArray(params)) {
          return setBadJson(t("prov.badJson", { name: `${m.id} · ${e.name}` }));
        }
        efforts.push({ name: e.name.trim(), params: params as Record<string, unknown> });
      }
      list.push({ id: m.id.trim(), label: m.label.trim(), efforts });
    }
    setBadJson("");
    // A blank key field keeps the saved key.
    save.mutate({ name, baseUrl, ...(apiKey.trim() || !provider ? { apiKey: apiKey.trim() } : {}), models: list });
  };

  const error = badJson || save.error?.message;
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="max-h-[90dvh] grid-rows-[auto_minmax(0,1fr)_auto] sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>{t(provider ? "prov.edit" : "prov.add")}</DialogTitle>
          <DialogDescription>{t("prov.dialogDesc")}</DialogDescription>
        </DialogHeader>
        <form
          id="provider-form"
          className="-mx-1 grid min-h-0 content-start gap-4 overflow-y-auto px-1"
          onSubmit={(e) => {
            e.preventDefault();
            submit();
          }}
        >
          <Field label={t("prov.name")} htmlFor="prov-name">
            <Input
              id="prov-name"
              required
              value={name}
              placeholder={t("prov.namePh")}
              onChange={(e) => setName(e.target.value)}
            />
          </Field>
          <Field label={t("prov.baseUrl")} htmlFor="prov-url" hint={t("prov.baseUrlHint")}>
            <Input
              id="prov-url"
              required
              value={baseUrl}
              placeholder="https://api.example.com/v1"
              onChange={(e) => setBaseUrl(e.target.value)}
              className="font-mono text-xs"
            />
          </Field>
          <Field label={t("prov.apiKey")} htmlFor="prov-key" hint={t("prov.keyHint")}>
            <Input
              id="prov-key"
              type="password"
              autoComplete="off"
              value={apiKey}
              placeholder={t(provider?.hasKey ? "prov.keyKeep" : "prov.keyNone")}
              onChange={(e) => setApiKey(e.target.value)}
              className="font-mono text-xs"
            />
          </Field>

          <fieldset className="grid gap-3">
            <legend className="mb-1 text-sm font-medium">{t("prov.models")}</legend>
            <p className="text-xs leading-relaxed text-muted-foreground">{t("prov.modelsHint")}</p>
            {models.map((m, i) => (
              <div key={i} className="grid gap-2 rounded-xl border p-3">
                <div className="flex gap-2">
                  <Input
                    aria-label={t("prov.modelId")}
                    placeholder={t("prov.modelId")}
                    value={m.id}
                    onChange={(e) => setModel(i, { id: e.target.value })}
                    className="font-mono text-xs"
                  />
                  <Input
                    aria-label={t("prov.modelLabel")}
                    placeholder={t("prov.modelLabel")}
                    value={m.label}
                    onChange={(e) => setModel(i, { label: e.target.value })}
                  />
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon"
                    className="shrink-0"
                    aria-label={t("prov.removeModel")}
                    title={t("prov.removeModel")}
                    onClick={() => setModels(models.filter((_, j) => j !== i))}
                  >
                    <X />
                  </Button>
                </div>
                {m.efforts.length === 0 && <p className="text-xs text-muted-foreground">{t("prov.noEfforts")}</p>}
                {m.efforts.map((e, k) => (
                  <div key={k} className="flex items-start gap-2">
                    <Input
                      aria-label={t("prov.effortName")}
                      placeholder={t("prov.effortName")}
                      value={e.name}
                      // The JSON follows the name until the user writes their own.
                      onChange={(ev) =>
                        setEffort(i, k, {
                          name: ev.target.value,
                          ...(e.params === effortJson(e.name) ? { params: effortJson(ev.target.value) } : {}),
                        })
                      }
                      className="w-32 shrink-0 font-mono text-xs"
                    />
                    <Textarea
                      aria-label={t("prov.effortParams")}
                      rows={1}
                      value={e.params}
                      onChange={(ev) => setEffort(i, k, { params: ev.target.value })}
                      className="min-h-9 font-mono text-xs"
                    />
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon"
                      className="shrink-0"
                      aria-label={t("prov.removeEffort")}
                      title={t("prov.removeEffort")}
                      onClick={() => setModel(i, { efforts: m.efforts.filter((_, j) => j !== k) })}
                    >
                      <X />
                    </Button>
                  </div>
                ))}
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  className="w-fit rounded-full"
                  onClick={() => setModel(i, { efforts: [...m.efforts, { name: "", params: effortJson("") }] })}
                >
                  <Plus /> {t("prov.addEffort")}
                </Button>
              </div>
            ))}
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="w-fit rounded-full"
              onClick={() => setModels([...models, { id: "", label: "", efforts: [] }])}
            >
              <Plus /> {t("prov.addModel")}
            </Button>
          </fieldset>
          {error && (
            <p role="alert" className="rounded-lg bg-muted px-3 py-2 text-xs whitespace-pre-wrap">
              {error}
            </p>
          )}
        </form>
        <DialogFooter>
          <Button type="button" variant="outline" className="rounded-full" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button type="submit" form="provider-form" className="rounded-full" disabled={save.isPending}>
            {t("common.save")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

/** The OpenAI-compatible providers the API agent can run on. Saved on the server, unlike the other settings. */
export function ProviderSettings() {
  const t = useT();
  const refresh = useRefresh();
  const { data: providers = [], error } = useQuery({ queryKey: ["providers"], queryFn: api.providers });
  const [editing, setEditing] = useState<Provider | "new" | null>(null);
  const remove = useMutation({ mutationFn: api.removeProvider, onSuccess: refresh });
  return (
    <div className="grid gap-5">
      <p className="text-sm leading-relaxed text-muted-foreground">{t("prov.desc")}</p>
      {(error || remove.error) && (
        <p role="alert" className="rounded-lg bg-muted px-3 py-2 text-xs">
          {(error || remove.error)?.message}
        </p>
      )}
      {providers.length > 0 && (
        <ul className="grid gap-2">
          {providers.map((p) => (
            <li key={p.id} className="flex items-center gap-3 rounded-xl border p-3">
              <div className="grid min-w-0 flex-1 gap-0.5">
                <p className="truncate text-sm font-medium">{p.name}</p>
                <p className="truncate font-mono text-xs text-muted-foreground">{p.baseUrl}</p>
                <p className="truncate text-xs text-muted-foreground">
                  {p.models.length ? p.models.map((m) => `${p.id}/${m.id}`).join(", ") : t("prov.noModels")} ·{" "}
                  {t(p.hasKey ? "prov.hasKey" : "prov.noKey")}
                </p>
              </div>
              <Button
                variant="ghost"
                size="icon"
                aria-label={t("prov.editName", { name: p.name })}
                title={t("prov.edit")}
                onClick={() => setEditing(p)}
              >
                <Pencil />
              </Button>
              <Button
                variant="ghost"
                size="icon"
                aria-label={t("prov.deleteName", { name: p.name })}
                title={t("prov.delete")}
                disabled={remove.isPending}
                onClick={() => confirm(t("prov.deleteConfirm", { name: p.name })) && remove.mutate(p.id)}
              >
                <Trash2 />
              </Button>
            </li>
          ))}
        </ul>
      )}
      <Button variant="outline" className="w-fit rounded-full" onClick={() => setEditing("new")}>
        <Plus /> {t("prov.add")}
      </Button>
      {editing && <ProviderDialog provider={editing === "new" ? null : editing} onClose={() => setEditing(null)} />}
    </div>
  );
}

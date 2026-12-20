import { Link } from "@tanstack/react-router";
import { ArrowLeft, Bell, Palette, Plug, SquarePlus } from "lucide-react";
import { useTitle } from "@/components/common/page";
import { ProviderSettings } from "@/components/settings/provider-settings";
import { Button } from "@/components/ui/button";
import { AiChoice, LimitFields, PermissionChoice } from "@/components/settings/workspace-fields";
import { BLANK_WORKSPACE } from "@/components/settings/workspace-form";
import { LOCALE_NAMES, LOCALES } from "@shared/i18n";
import { setPrefs, TEXT_SIZES, usePrefs, useT, type Prefs, type ThemePref } from "@/lib/prefs";
import type { WorkspaceConfig, WorkspaceDefaults } from "@shared/types";

export const SETTINGS_TABS = ["general", "appearance", "workspace", "providers"] as const;
export type SettingsTab = (typeof SETTINGS_TABS)[number];
export const isSettingsTab = (v: string): v is SettingsTab => SETTINGS_TABS.includes(v as SettingsTab);

const TAB_ICON = { general: Bell, appearance: Palette, workspace: SquarePlus, providers: Plug };

/** A row of radio buttons drawn as one pill per option. */
function Segmented<K extends "locale" | "theme" | "textSize">({
  name,
  legend,
  value,
  options,
}: {
  name: K;
  legend: string;
  value: Prefs[K];
  options: { value: Prefs[K]; label: string }[];
}) {
  return (
    <fieldset className="grid gap-2">
      <legend className="mb-2 text-sm font-medium">{legend}</legend>
      <div className="flex flex-wrap gap-1.5">
        {options.map((o) => (
          <label
            key={o.value}
            className="cursor-pointer rounded-full border px-3.5 py-1.5 text-sm transition-colors hover:bg-accent has-checked:border-foreground has-checked:bg-foreground has-checked:text-background has-focus-visible:ring-2 has-focus-visible:ring-ring"
          >
            <input
              type="radio"
              name={name}
              value={o.value}
              checked={value === o.value}
              onChange={() => setPrefs({ [name]: o.value })}
              className="sr-only"
            />
            {o.label}
          </label>
        ))}
      </div>
    </fieldset>
  );
}

/** Asks the browser for permission only when the user turns alerts on. */
function NotifyToggle() {
  const t = useT();
  const prefs = usePrefs();
  const supported = "Notification" in window;
  const denied = supported && Notification.permission === "denied";
  return (
    <fieldset className="grid gap-2">
      <legend className="mb-1 text-sm font-medium">{t("prefs.notify")}</legend>
      <p className="text-xs leading-relaxed text-muted-foreground">{t("prefs.notifyHint")}</p>
      <Button
        type="button"
        variant={prefs.notify ? "default" : "outline"}
        size="sm"
        className="w-fit rounded-full"
        aria-pressed={prefs.notify}
        disabled={!supported || (denied && !prefs.notify)}
        onClick={async () => {
          if (prefs.notify) return setPrefs({ notify: false });
          setPrefs({ notify: (await Notification.requestPermission()) === "granted" });
        }}
      >
        {t(prefs.notify ? "prefs.notifyOn" : "prefs.notifyOff")}
      </Button>
      {denied && <p className="text-xs text-muted-foreground">{t("prefs.notifyDenied")}</p>}
    </fieldset>
  );
}

/** Whether the page asks the server for a newer fstack release. */
function UpdateToggle() {
  const t = useT();
  const { updates } = usePrefs();
  return (
    <fieldset className="grid gap-2">
      <legend className="mb-1 text-sm font-medium">{t("prefs.updates")}</legend>
      <p className="text-xs leading-relaxed text-muted-foreground">{t("prefs.updatesHint")}</p>
      <Button
        type="button"
        variant={updates ? "default" : "outline"}
        size="sm"
        className="w-fit rounded-full"
        aria-pressed={updates}
        onClick={() => setPrefs({ updates: !updates })}
      >
        {t(updates ? "prefs.updatesOn" : "prefs.updatesOff")}
      </Button>
    </fieldset>
  );
}

/** Defaults for new workspaces, edited with the same controls as the workspace form. */
function WorkspaceDefaultsForm() {
  const t = useT();
  const { workspace } = usePrefs();
  const form: WorkspaceDefaults = { ...BLANK_WORKSPACE, ...workspace };
  const set = <K extends keyof WorkspaceDefaults>(key: K, v: WorkspaceConfig[K]) =>
    setPrefs({ workspace: { ...workspace, [key]: v } });
  return (
    <div className="grid gap-5">
      <p className="text-sm leading-relaxed text-muted-foreground">{t("prefs.workspaceDesc")}</p>
      <AiChoice form={form} set={set} />
      <PermissionChoice form={form} set={set} />
      <LimitFields form={form} set={set} />
      <Button
        variant="outline"
        className="w-fit rounded-full"
        disabled={!Object.keys(workspace).length}
        onClick={() => setPrefs({ workspace: {} })}
      >
        {t("prefs.reset")}
      </Button>
    </div>
  );
}

export function SettingsView({ tab }: { tab: SettingsTab }) {
  const t = useT();
  const prefs = usePrefs();
  const themes: ThemePref[] = ["light", "dark", "system"];
  useTitle(t("prefs.title"));
  return (
    <div className="grid min-h-0 flex-1 grid-cols-[15rem_1fr] grid-rows-[minmax(0,1fr)]">
      <nav aria-label={t("prefs.tabs")} className="flex min-h-0 flex-col border-r bg-surface">
        <Link
          to="/"
          className="flex h-16 shrink-0 items-center gap-2 px-5 text-sm text-muted-foreground outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
        >
          <ArrowLeft className="size-4" /> {t("prefs.back")}
        </Link>
        <h1 className="px-6 pb-3 text-lg font-semibold tracking-tight">{t("prefs.title")}</h1>
        <div className="grid gap-0.5 px-3">
          {SETTINGS_TABS.map((x) => {
            const Icon = TAB_ICON[x];
            return (
              <Link
                key={x}
                to="/settings/$tab"
                params={{ tab: x }}
                className="flex items-center gap-2.5 rounded-xl px-3 py-2 text-sm text-muted-foreground transition-colors outline-none hover:bg-accent hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring data-[status=active]:bg-background data-[status=active]:font-medium data-[status=active]:text-foreground data-[status=active]:shadow-sm data-[status=active]:ring-1 data-[status=active]:ring-border"
              >
                <Icon className="size-4" /> {t(`prefs.${x}`)}
              </Link>
            );
          })}
        </div>
        <p className="mt-auto p-6 text-xs text-muted-foreground">{t("prefs.desc")}</p>
      </nav>
      <main className="min-h-0 overflow-y-auto">
        <section aria-labelledby="settings-heading" className="mx-auto grid max-w-2xl content-start gap-6 px-8 py-10">
          <h2 id="settings-heading" className="text-2xl font-semibold tracking-tight">
            {t(`prefs.${tab}`)}
          </h2>
          {tab === "general" && (
            <>
              <Segmented
                name="locale"
                legend={t("prefs.language")}
                value={prefs.locale}
                options={LOCALES.map((l) => ({ value: l, label: LOCALE_NAMES[l] }))}
              />
              <NotifyToggle />
              <UpdateToggle />
            </>
          )}
          {tab === "appearance" && (
            <>
              <Segmented
                name="theme"
                legend={t("prefs.theme")}
                value={prefs.theme}
                options={themes.map((th) => ({ value: th, label: t(`prefs.theme.${th}`) }))}
              />
              <Segmented
                name="textSize"
                legend={t("prefs.textSize")}
                value={prefs.textSize}
                options={TEXT_SIZES.map((s) => ({ value: s, label: t(`prefs.size.${s}`) }))}
              />
              <p className="rounded-xl bg-muted px-4 py-3 text-[0.9375rem] leading-relaxed">{t("prefs.preview")}</p>
            </>
          )}
          {tab === "workspace" && <WorkspaceDefaultsForm />}
          {tab === "providers" && <ProviderSettings />}
        </section>
      </main>
    </div>
  );
}

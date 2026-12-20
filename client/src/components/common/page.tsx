import { useEffect } from "react";
import { Link, type ErrorComponentProps } from "@tanstack/react-router";
import { Button } from "@/components/ui/button";
import { useT } from "@/lib/prefs";

/** count: alerts the user has not seen yet, shown first so a background tab stands out. */
export function useTitle(title?: string, count = 0) {
  useEffect(() => {
    document.title = `${count ? `(${count}) ` : ""}${title ? `${title} · fstack` : "fstack"}`;
  }, [title, count]);
}

export function NotFound({ body }: { body?: string }) {
  const t = useT();
  useTitle(t("page.notFound"));
  return (
    <main className="grid place-items-center px-6 text-center">
      <div>
        <h1 className="text-xl font-semibold">{t("page.notFound")}</h1>
        {body && <p className="mt-2 text-sm text-muted-foreground">{body}</p>}
        <Button asChild variant="outline" className="mt-5 rounded-full">
          <Link to="/">{t("page.home")}</Link>
        </Button>
      </div>
    </main>
  );
}

export function PageError({ error, reset }: ErrorComponentProps) {
  const t = useT();
  return (
    <main className="grid place-items-center px-6 text-center">
      <div className="max-w-lg">
        <h1 className="text-xl font-semibold">{t("page.error")}</h1>
        <pre className="mt-3 overflow-x-auto rounded-xl bg-muted px-4 py-3 text-left font-mono text-xs whitespace-pre-wrap">
          {error instanceof Error ? error.message : String(error)}
        </pre>
        <Button className="mt-5 rounded-full" onClick={reset}>
          {t("page.retry")}
        </Button>
      </div>
    </main>
  );
}

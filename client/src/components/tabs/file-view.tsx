import { useEffect, useRef, useState } from "react";
import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { MessageSquarePlus, Save } from "lucide-react";
import { FileIcon } from "@/components/common/file-icon";
import { PathMenu, promptPath } from "@/components/rail/path-menu";
import { Button } from "@/components/ui/button";
import { api } from "@/lib/api";
import { useFormat, useT } from "@/lib/prefs";
import { getDraft, setDraft, useDraft } from "@/lib/tabs";
import { CodeEditor } from "./code-editor";
import { selectedLines } from "./edit";

/** A file of the workspace in its own tab: text to edit, an image, or a note. */
export function FileView({
  workspaceId,
  cwd,
  file,
  line,
  at,
  onInsert,
}: {
  workspaceId: string;
  cwd: string;
  file: string;
  /** A line to bring into view, such as one a code graph node starts at. */
  line?: number;
  at: number;
  onInsert: (s: string) => void;
}) {
  const t = useT();
  const { count } = useFormat();
  const queryClient = useQueryClient();
  const tab = { ws: workspaceId, file };
  const draft = useDraft(tab);
  const [lines, setLines] = useState<[number, number] | null>(null);
  const scroller = useRef<HTMLDivElement>(null);
  const { data, error, isPending } = useQuery({
    queryKey: ["file", workspaceId, file, at],
    queryFn: () => api.file(workspaceId, file),
    // The copy from before a turn ended stays while the new one loads, so the caret and scroll stay put.
    placeholderData: keepPreviousData,
  });
  // The textarea keeps lines apart with \n alone: a file's \r\n goes back in when it is saved.
  const base = data?.text?.replace(/\r\n/g, "\n");
  const value = draft?.text ?? base ?? "";
  const eol = data?.text?.includes("\r\n") ? "\r\n" : "\n";
  const readOnly = !!data?.truncated || !!base?.includes("\uFFFD");
  const loaded = base !== undefined;
  useEffect(() => {
    const el = scroller.current;
    if (!el || !loaded || !line) return;
    // Lines are 1.25rem tall; the line lands a few lines below the top.
    const rem = parseFloat(getComputedStyle(document.documentElement).fontSize);
    el.scrollTop = Math.max(0, (line - 4) * 1.25 * rem);
  }, [line, loaded]);

  const save = useMutation({
    mutationFn: ({ text, over }: { text: string; over?: boolean }) =>
      api.saveFile(workspaceId, file, text.replace(/\n/g, eol), over ? undefined : (draft?.mtime ?? data?.mtime)),
    onSuccess: (view, { text }) => {
      const now = getDraft(tab);
      // Typed while saving: those edits stay, now on top of the saved file.
      setDraft(tab, now && now.text !== text ? { text: now.text, mtime: view.mtime } : undefined);
      queryClient.setQueryData(["file", workspaceId, file, at], view);
      void queryClient.invalidateQueries({ queryKey: ["changes", workspaceId] });
      void queryClient.invalidateQueries({ queryKey: ["tree", workspaceId] });
      void queryClient.invalidateQueries({ queryKey: ["graph", workspaceId] });
    },
  });
  const conflict =
    (!!draft && !!data && draft.mtime !== data.mtime) || (save.error as { status?: number } | null)?.status === 409;

  function edit(text: string) {
    if (!data) return;
    const mtime = draft?.mtime ?? data.mtime;
    setDraft(tab, text === base && mtime === data.mtime ? undefined : { text, mtime });
  }

  return (
    <section aria-label={file} className="absolute inset-0 flex flex-col bg-background">
      <header className="flex h-11 shrink-0 items-center gap-2 border-b px-4">
        <FileIcon name={file} />
        <h1 className="min-w-0 truncate font-mono text-xs" title={file}>
          {file}
        </h1>
        <span className="shrink-0 text-xs text-muted-foreground">
          {draft ? t("file.unsaved") : data ? t("tree.size", { size: count.format(data.size) }) : t("files.loading")}
        </span>
        <div className="ml-auto flex shrink-0 gap-1">
          {draft && (
            <Button
              size="sm"
              variant="outline"
              className="rounded-full"
              disabled={save.isPending}
              onClick={() => save.mutate({ text: value })}
            >
              <Save /> {t("file.save")}
            </Button>
          )}
          <Button size="sm" variant="ghost" className="rounded-full" onClick={() => onInsert(promptPath(file))}>
            <MessageSquarePlus /> {t("path.insert")}
          </Button>
        </div>
      </header>
      {conflict ? (
        <div role="alert" className="flex shrink-0 flex-wrap items-center gap-2 border-b px-4 py-2 text-xs">
          <span className="text-warn">{t("err.fileChanged", { path: file })}</span>
          <Button
            size="xs"
            variant="outline"
            disabled={save.isPending}
            onClick={() => save.mutate({ text: value, over: true })}
          >
            {t("file.overwrite")}
          </Button>
          <Button
            size="xs"
            variant="ghost"
            onClick={() => {
              setDraft(tab);
              save.reset();
              void queryClient.invalidateQueries({ queryKey: ["file", workspaceId, file] });
            }}
          >
            {t("file.discard")}
          </Button>
        </div>
      ) : (
        save.error && (
          <p role="alert" className="shrink-0 border-b px-4 py-2 text-xs text-bad">
            {save.error.message}
          </p>
        )
      )}
      <PathMenu cwd={cwd} path={file} lines={lines} onInsert={onInsert}>
        <div
          ref={scroller}
          className="min-h-0 flex-1 overflow-auto"
          onContextMenu={(e) => {
            const el = e.target;
            setLines(
              el instanceof HTMLTextAreaElement ? selectedLines(el.value, el.selectionStart, el.selectionEnd) : null,
            );
          }}
        >
          {isPending && <p className="p-4 text-xs text-muted-foreground">{t("files.loading")}</p>}
          {error && <p className="p-4 text-xs">{error.message}</p>}
          {data?.binary && <p className="p-4 text-xs text-muted-foreground">{t("files.binary")}</p>}
          {data?.image && (
            <img
              src={api.rawUrl(workspaceId, file, at)}
              alt={file}
              className="mx-auto max-h-full max-w-full object-contain p-4"
            />
          )}
          {base !== undefined && (
            <CodeEditor
              file={file}
              value={value}
              readOnly={readOnly}
              onChange={edit}
              onSave={() => draft && !save.isPending && save.mutate({ text: value })}
              ask={(text, line, character) => api.complete(workspaceId, { path: file, text, line, character })}
            />
          )}
          {readOnly && (
            <p className="px-4 pb-3 text-xs text-muted-foreground">
              {t(data?.truncated ? "file.truncated" : "file.notUtf8")}
            </p>
          )}
        </div>
      </PathMenu>
    </section>
  );
}

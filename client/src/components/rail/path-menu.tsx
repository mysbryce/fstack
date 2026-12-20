import { useRef, type ReactNode } from "react";
import { Copy, MessageSquarePlus, TextSelect } from "lucide-react";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuLabel,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from "@/components/ui/context-menu";
import { useT } from "@/lib/prefs";

/** How a path goes into a message: relative to the workspace folder, in backticks so spaces and the end are clear. */
export const promptPath = (rel: string, dir = false) => `\`${rel}${dir && rel ? "/" : ""}\``;

/** The path on this computer, with the folder's own separator. */
export function fullPath(cwd: string, rel: string): string {
  const sep = cwd.includes("\\") ? "\\" : "/";
  return rel ? `${cwd.replace(/[\\/]+$/, "")}${sep}${rel.split("/").join(sep)}` : cwd;
}

const copy = (s: string) => void navigator.clipboard?.writeText(s);

/** After text goes into the message box the caret stays there, instead of the menu handing focus back to its row. */
export function keepComposerFocus(e: Event, inserted: { current: boolean }) {
  if (inserted.current) e.preventDefault();
  inserted.current = false;
}

/**
 * Right-click (or the menu key) on a file or folder: put its path in the message, or copy it. `lines`: the lines
 * selected in the file, to point the message at them alone. `extra` adds items for the place it is shown in.
 */
export function PathMenu({
  cwd,
  path,
  dir = false,
  lines,
  onInsert,
  extra,
  children,
}: {
  cwd: string;
  path: string;
  dir?: boolean;
  lines?: [number, number] | null;
  onInsert: (s: string) => void;
  extra?: ReactNode;
  children: ReactNode;
}) {
  const t = useT();
  const inserted = useRef(false);
  return (
    <ContextMenu>
      <ContextMenuTrigger asChild>{children}</ContextMenuTrigger>
      <ContextMenuContent onCloseAutoFocus={(e) => keepComposerFocus(e, inserted)}>
        <ContextMenuLabel title={path}>{path || "."}</ContextMenuLabel>
        <ContextMenuItem
          onSelect={() => {
            inserted.current = true;
            onInsert(promptPath(path, dir));
          }}
        >
          <MessageSquarePlus /> {t("path.insert")}
        </ContextMenuItem>
        {lines && (
          <ContextMenuItem
            onSelect={() => {
              inserted.current = true;
              onInsert(promptPath(`${path}:${lines[0]}${lines[1] > lines[0] ? `-${lines[1]}` : ""}`));
            }}
          >
            <TextSelect />{" "}
            {lines[1] > lines[0]
              ? t("file.lines", { from: lines[0], to: lines[1] })
              : t("file.line", { line: lines[0] })}
          </ContextMenuItem>
        )}
        <ContextMenuItem onSelect={() => copy(path || ".")}>
          <Copy /> {t("path.copy")}
        </ContextMenuItem>
        <ContextMenuItem onSelect={() => copy(fullPath(cwd, path))}>
          <Copy /> {t("path.copyFull")}
        </ContextMenuItem>
        {extra && (
          <>
            <ContextMenuSeparator />
            {extra}
          </>
        )}
      </ContextMenuContent>
    </ContextMenu>
  );
}

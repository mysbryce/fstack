import { cn } from "@/lib/utils";

/** A stroked glyph, or a filled tag with a short label for languages best known by their letters. */
interface Icon {
  color: string;
  d?: string;
  label?: string;
}

// Theme colors, so every icon reads in light and dark.
const BLUE = "var(--info)";
const SKY = "var(--code-number)";
const AMBER = "var(--warn)";
const GREEN = "var(--ok)";
const RED = "var(--code-keyword)";
const PURPLE = "var(--code-title)";
const ORANGE = "var(--code-type)";
const GRAY = "var(--code-comment)";

const PAGE = "M9 1.5H4.5a1 1 0 0 0-1 1v11a1 1 0 0 0 1 1h7a1 1 0 0 0 1-1V5zM9 1.5V5h3.5";
const GLYPH = {
  text: `${PAGE}M6 8.5h4M6 11h4`,
  braces:
    "M5.5 2.5c-1.4 0-2 .6-2 2V6c0 1-.5 1.6-1.5 2 1 .4 1.5 1 1.5 2v1.5c0 1.4.6 2 2 2m5-11c1.4 0 2 .6 2 2V6c0 1 .5 1.6 1.5 2-1 .4-1.5 1-1.5 2v1.5c0 1.4-.6 2-2 2",
  markup: "M5 4.5 1.5 8 5 11.5m6-7L14.5 8 11 11.5M9.5 3l-3 10",
  hash: "M6.5 2 5 14m6-12-1.5 12M2.5 5.5h11m-11 5h11",
  markdown: "M1.5 11.5v-7l3 3.5 3-3.5v7m4.5-7v7m-2.5-2.5 2.5 2.5 2.5-2.5",
  image: "M2.5 2.5h11v11h-11zm0 8.5L6 7.5l6 6m-2-4.5 1-1 2.5 2.5M11 5.5a.5.5 0 1 1-1 0 .5.5 0 0 1 1 0",
  video: "M1.5 3.5h13v9h-13zm5 2.5v4L10 8z",
  audio: "M6 12V3l7-1.5v9M6 12a2 2 0 1 1-4 0 2 2 0 0 1 4 0m7-1.5a2 2 0 1 1-4 0 2 2 0 0 1 4 0",
  archive: "M2.5 2.5h11v11h-11zM8 2.5v1m0 2v1m0 2v1m-1 2h2v2H7z",
  shell: "M2.5 4.5 6 8l-3.5 3.5m5 1h6",
  settings:
    "M2.5 4.5h2m3 0h6m-11 7h6m3 0h2M7.5 4.5a1.5 1.5 0 1 1-3 0 1.5 1.5 0 0 1 3 0m4 7a1.5 1.5 0 1 1-3 0 1.5 1.5 0 0 1 3 0",
  lock: "M3.5 7.5h9v6h-9zm2 0V5a2.5 2.5 0 0 1 5 0v2.5",
  git: "M4.5 2.5v11m7-7c0 3.5-7 1.5-7 5m8.5-7a1.5 1.5 0 1 1-3 0 1.5 1.5 0 0 1 3 0",
  database:
    "M2.5 4c0-1.1 2.5-2 5.5-2s5.5.9 5.5 2-2.5 2-5.5 2-5.5-.9-5.5-2v8c0 1.1 2.5 2 5.5 2s5.5-.9 5.5-2V4m-11 4c0 1.1 2.5 2 5.5 2s5.5-.9 5.5-2",
  font: "M3 13.5 8 2.5l5 11M5 10h6",
  flask: "M6 1.5V6l-3.4 6.8a1.2 1.2 0 0 0 1 1.7h8.8a1.2 1.2 0 0 0 1-1.7L10 6V1.5m-5 0h6M4.4 10h7.2",
  atom: "M1 8a7 2.7 0 1 0 14 0A7 2.7 0 1 0 1 8m3.5-6.06a7 2.7 60 1 0 7 12.12 7 2.7 60 1 0-7-12.12m7 0a7 2.7 120 1 0-7 12.12 7 2.7 120 1 0 7-12.12M8.5 8a.5.5 0 1 1-1 0 .5.5 0 0 1 1 0",
};

const FILE: Icon = { color: GRAY, d: PAGE };
const TEST: Icon = { color: GREEN, d: GLYPH.flask };
const ENV: Icon = { color: AMBER, d: GLYPH.settings };
const FOLDER: Icon = {
  color: "var(--muted-foreground)",
  d: "M1.5 4A1.5 1.5 0 0 1 3 2.5h3L7.5 4H13a1.5 1.5 0 0 1 1.5 1.5V12a1.5 1.5 0 0 1-1.5 1.5H3A1.5 1.5 0 0 1 1.5 12z",
};
const FOLDER_OPEN: Icon = {
  color: FOLDER.color,
  d: "M1.5 12V4A1.5 1.5 0 0 1 3 2.5h3L7.5 4H12a1.5 1.5 0 0 1 1.5 1.5V7m-12 5 1.6-4.2A1.2 1.2 0 0 1 4.2 7h9.6a.8.8 0 0 1 .75 1.1l-1.6 4.4a1.5 1.5 0 0 1-1.4 1H3A1.5 1.5 0 0 1 1.5 12",
};

/** Whole names first (bun.lock, Dockerfile), then extensions. */
const TABLE: [Icon, string][] = [
  [{ color: BLUE, label: "TS" }, "ts mts cts"],
  [{ color: AMBER, label: "JS" }, "js mjs cjs"],
  [{ color: SKY, d: GLYPH.atom }, "tsx jsx"],
  [{ color: AMBER, d: GLYPH.braces }, "json jsonc json5"],
  [{ color: ORANGE, d: GLYPH.markup }, "html htm xml xhtml vue svelte astro"],
  [{ color: PURPLE, d: GLYPH.hash }, "css scss sass less styl"],
  [{ color: BLUE, d: GLYPH.markdown }, "md mdx markdown"],
  [{ color: GRAY, d: GLYPH.text }, "txt log rst license licence notice authors"],
  [{ color: PURPLE, d: GLYPH.image }, "png jpg jpeg gif webp avif bmp ico tif tiff heic"],
  [{ color: ORANGE, d: GLYPH.image }, "svg"],
  [{ color: RED, d: GLYPH.video }, "mp4 mov webm mkv avi m4v"],
  [{ color: RED, d: GLYPH.audio }, "mp3 wav ogg flac m4a aac opus"],
  [{ color: AMBER, d: GLYPH.archive }, "zip tar gz tgz bz2 xz 7z rar zst"],
  [{ color: RED, label: "PDF" }, "pdf"],
  [{ color: GREEN, d: GLYPH.shell }, "sh bash zsh fish ps1 psm1 bat cmd"],
  [{ color: ORANGE, d: GLYPH.shell }, "makefile justfile"],
  [{ color: GRAY, d: GLYPH.settings }, "yml yaml toml ini conf cfg properties editorconfig npmrc"],
  [{ color: BLUE, d: GLYPH.settings }, "dockerfile containerfile dockerignore"],
  [{ color: GRAY, d: GLYPH.lock }, "lock lockb package-lock.json pnpm-lock.yaml"],
  [{ color: ORANGE, d: GLYPH.git }, "gitignore gitattributes gitmodules gitkeep"],
  [{ color: SKY, d: GLYPH.database }, "sql db sqlite sqlite3 prisma"],
  [{ color: PURPLE, d: GLYPH.font }, "ttf otf woff woff2"],
  [{ color: SKY, label: "PY" }, "py pyi"],
  [{ color: BLUE, label: "GO" }, "go"],
  [{ color: ORANGE, label: "RS" }, "rs"],
  [{ color: RED, label: "JV" }, "java"],
  [{ color: PURPLE, label: "KT" }, "kt kts"],
  [{ color: BLUE, label: "C" }, "c"],
  [{ color: PURPLE, label: "H" }, "h hpp"],
  [{ color: BLUE, label: "C++" }, "cpp cc cxx"],
  [{ color: PURPLE, label: "C#" }, "cs"],
  [{ color: RED, label: "RB" }, "rb"],
  [{ color: PURPLE, label: "PHP" }, "php"],
  [{ color: ORANGE, label: "SW" }, "swift"],
  [{ color: BLUE, label: "LUA" }, "lua"],
  [{ color: SKY, label: "DT" }, "dart"],
  [{ color: AMBER, label: "ZIG" }, "zig"],
];
const ICONS = new Map(TABLE.flatMap(([icon, keys]) => keys.split(" ").map((k) => [k, icon] as const)));

function pick(name: string): Icon {
  const n = name.toLowerCase();
  if (/\.(test|spec)\.[cm]?[jt]sx?$/.test(n)) return TEST;
  if (n.startsWith(".env")) return ENV;
  return ICONS.get(n) ?? ICONS.get(n.slice(n.lastIndexOf(".") + 1)) ?? FILE;
}

/** A file's or folder's icon, colored by its kind. */
export function FileIcon({
  name,
  dir = false,
  open = false,
  className,
}: {
  name: string;
  dir?: boolean;
  open?: boolean;
  className?: string;
}) {
  const icon = dir ? (open ? FOLDER_OPEN : FOLDER) : pick(name.split("/").at(-1) ?? name);
  return (
    <svg viewBox="0 0 16 16" aria-hidden className={cn("size-4 shrink-0", className)} style={{ color: icon.color }}>
      {icon.label ? (
        <>
          <rect x=".5" y="2" width="15" height="12" rx="2.5" fill="currentColor" />
          <text
            x="8"
            y={icon.label.length > 2 ? 9.9 : 10.7}
            fill="var(--background)"
            fontSize={icon.label.length > 2 ? 5.5 : 7.5}
            fontWeight="800"
            textAnchor="middle"
            style={{ fontFamily: "var(--font-sans)" }}
          >
            {icon.label}
          </text>
        </>
      ) : (
        <path
          d={icon.d}
          fill="none"
          stroke="currentColor"
          strokeWidth="1.3"
          strokeLinecap="round"
          strokeLinejoin="round"
        />
      )}
    </svg>
  );
}

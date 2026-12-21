// Writes the desktop app's theme from the page's tokens: `bun desktop/tools/theme.ts`.
// Reads client/src/index.css, so the two cannot drift: rerun this after a token changes there.
import path from "node:path";

const ROOT = path.resolve(import.meta.dirname, "..", "..");
export const CSS = path.join(ROOT, "client", "src", "index.css");
export const OUT = path.join(ROOT, "desktop", "crates", "app", "theme", "fstack.json");

/** The CSS custom properties declared in every `selector { ... }` block of the file, in order. */
function tokens(css: string, selector: string): Record<string, string> {
  const found: Record<string, string> = {};
  for (const block of css.matchAll(new RegExp(`(?:^|\\n)${selector.replace(".", "\\.")}\\s*\\{([^}]*)\\}`, "g"))) {
    for (const [, name, value] of block[1].matchAll(/--([\w-]+):\s*([^;]+);/g)) found[name] = value.trim();
  }
  return found;
}

/** Only `#rrggbb` is parsed: the page's tokens are all hex. A new notation fails here instead of drifting. */
function rgb(hex: string): [number, number, number] {
  if (!/^#[0-9a-f]{6}$/i.test(hex)) throw new Error(`unsupported color ${hex}`);
  return [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16)) as [number, number, number];
}

const hex2 = (n: number) =>
  Math.round(Math.min(255, Math.max(0, n)))
    .toString(16)
    .padStart(2, "0");
const toHex = ([r, g, b]: number[]) => `#${hex2(r)}${hex2(g)}${hex2(b)}`;

/** `color` at `a` opacity, as `#rrggbbaa`: the same blend the page's `bg-x/80` classes do over whatever is under it. */
const alpha = (hex: string, a: number) => `${hex}${hex2(a * 255)}`;

const toLinear = (c: number) => ((c /= 255) <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
const fromLinear = (c: number) => 255 * (c <= 0.0031308 ? 12.92 * c : 1.055 * c ** (1 / 2.4) - 0.055);

function toOklch(hex: string): [number, number, number] {
  const [r, g, b] = rgb(hex).map(toLinear) as [number, number, number];
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  const L = 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s;
  const a = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s;
  const bb = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s;
  const C = Math.hypot(a, bb);
  return [L, C, C < 1e-6 ? NaN : (Math.atan2(bb, a) * 180) / Math.PI];
}

function fromOklch([L, C, h]: [number, number, number]): string {
  const a = Number.isNaN(h) ? 0 : C * Math.cos((h * Math.PI) / 180);
  const b = Number.isNaN(h) ? 0 : C * Math.sin((h * Math.PI) / 180);
  const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3;
  const m = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3;
  const s = (L - 0.0894841775 * a - 1.291485548 * b) ** 3;
  return toHex(
    [
      4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
      -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
      -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
    ].map(fromLinear),
  );
}

/** CSS `color-mix(in oklch, a, b p%)`, for the page's hover on secondary. Hue is powerless when a color is gray. */
export function mix(a: string, b: string, p: number): string {
  const [L1, C1, H1] = toOklch(a);
  const [L2, C2, H2] = toOklch(b);
  const hue = Number.isNaN(H1) ? H2 : Number.isNaN(H2) ? H1 : H1 + (((((H2 - H1) % 360) + 540) % 360) - 180) * p;
  return fromOklch([L1 * (1 - p) + L2 * p, C1 * (1 - p) + C2 * p, hue]);
}

/** The page's `--radius` scale in px (index.css `--radius-sm` to `--radius-4xl`). */
function radii(css: string, radius: number) {
  const scale = { sm: 0.6, md: 0.8, lg: 1, xl: 1.4, "2xl": 1.8, "3xl": 2.2, "4xl": 2.6 };
  for (const [name, factor] of Object.entries(scale)) {
    if (!css.includes(`--radius-${name}: ${factor === 1 ? "var(--radius)" : `calc(var(--radius) * ${factor})`};`)) {
      throw new Error(`--radius-${name} changed in index.css: update the scale in theme.ts`);
    }
  }
  return Object.fromEntries(Object.entries(scale).map(([name, factor]) => [name, +(radius * factor).toFixed(2)]));
}

/** GPUI Component's color keys, each from the page's tokens: the page's own variants where it has them. */
function colors(t: Record<string, string>, dark: boolean) {
  const c = (name: string) => t[name];
  const { background, foreground, primary, secondary, muted, accent, border, input, ring, surface } = {
    background: c("background"),
    foreground: c("foreground"),
    primary: c("primary"),
    secondary: c("secondary"),
    muted: c("muted"),
    accent: c("accent"),
    border: c("border"),
    input: c("input"),
    ring: c("ring"),
    surface: c("surface"),
  };
  const mutedFg = c("muted-foreground");
  const clear = "#00000000";
  // Button variants in button.tsx: default is primary/80 on hover; secondary mixes 5% foreground in.
  const secondaryHover = mix(secondary, foreground, 0.05);
  const primaryHover = alpha(primary, 0.8);
  // Soft tone buttons (destructive in button.tsx): 10% fill, 20% on hover; dark mode 20% and 30%.
  const soft = (tone: string) => ({
    bg: alpha(tone, dark ? 0.2 : 0.1),
    hover: alpha(tone, dark ? 0.3 : 0.2),
  });
  const tones = { danger: c("bad"), info: c("info"), success: c("ok"), warning: c("warn") };
  const out: Record<string, string> = {
    "accent.background": accent,
    "accent.foreground": c("accent-foreground"),
    "accordion.background": background,
    background,
    border,
    "button.background": secondary,
    "button.foreground": c("secondary-foreground"),
    "button.hover.background": secondaryHover,
    "button.active.background": secondaryHover,
    "button.primary.background": primary,
    "button.primary.foreground": c("primary-foreground"),
    "button.primary.hover.background": primaryHover,
    "button.primary.active.background": primaryHover,
    "button.secondary.background": secondary,
    "button.secondary.foreground": c("secondary-foreground"),
    "button.secondary.hover.background": secondaryHover,
    "button.secondary.active.background": secondaryHover,
    "group_box.background": surface,
    "group_box.foreground": foreground,
    "group_box.title.foreground": mutedFg,
    caret: foreground,
    "chart.1": mix(background, foreground, 0.2),
    "chart.2": mix(background, foreground, 0.4),
    "chart.3": mix(background, foreground, 0.6),
    "chart.4": mix(background, foreground, 0.8),
    "chart.5": foreground,
    "chart.bullish": c("ok"),
    "chart.bearish": c("bad"),
    "chart.grid": border,
    "description_list.label.background": muted,
    "description_list.label.foreground": mutedFg,
    "drag.border": ring,
    "drop_target.background": alpha(foreground, 0.1),
    foreground,
    "input.border": input,
    link: foreground,
    "link.active": foreground,
    "link.hover": foreground,
    "list.background": background,
    "list.active.background": accent,
    "list.active.border": ring,
    "list.even.background": surface,
    "list.head.background": surface,
    "list.hover.background": muted,
    "list.highlight.foreground": foreground,
    "muted.background": muted,
    "muted.foreground": mutedFg,
    "popover.background": c("popover"),
    "popover.foreground": c("popover-foreground"),
    "primary.background": primary,
    "primary.foreground": c("primary-foreground"),
    "primary.hover.background": primaryHover,
    "primary.active.background": primaryHover,
    "progress.bar.background": primary,
    ring,
    "scrollbar.background": clear,
    // index.css: the thumb is --input, and --muted-foreground on hover.
    "scrollbar.thumb.background": input,
    "scrollbar.thumb.hover.background": mutedFg,
    "secondary.background": secondary,
    "secondary.foreground": c("secondary-foreground"),
    "secondary.hover.background": secondaryHover,
    "secondary.active.background": secondaryHover,
    "selection.background": alpha(foreground, 0.2),
    "sidebar.background": surface,
    "sidebar.foreground": foreground,
    "sidebar.border": border,
    "sidebar.accent.background": accent,
    "sidebar.accent.foreground": c("accent-foreground"),
    "sidebar.primary.background": primary,
    "sidebar.primary.foreground": c("primary-foreground"),
    "skeleton.background": muted,
    "slider.background": primary,
    "slider.thumb.background": background,
    "switch.background": input,
    "switch.thumb.background": background,
    "tab.background": clear,
    "tab.foreground": mutedFg,
    "tab.active.background": background,
    "tab.active.foreground": foreground,
    "tab_bar.background": muted,
    "tab_bar.segmented.background": muted,
    "table.background": background,
    "table.active.background": accent,
    "table.active.border": ring,
    "table.even.background": surface,
    "table.head.background": muted,
    "table.head.foreground": foreground,
    "table.foot.background": muted,
    "table.foot.foreground": mutedFg,
    "table.hover.background": muted,
    "table.row.border": border,
    "title_bar.background": background,
    "title_bar.border": border,
    "status_bar.background": surface,
    "status_bar.border": border,
    // dialog.tsx: the overlay is bg-black/10.
    overlay: alpha("#000000", 0.1),
    "window.border": border,
    // Code-token colors stand in for the terminal palette.
    "base.red": c("code-keyword"),
    "base.red.light": c("code-keyword"),
    "base.green": c("code-tag"),
    "base.green.light": c("code-tag"),
    "base.blue": c("code-number"),
    "base.blue.light": c("code-number"),
    "base.yellow": c("warn"),
    "base.yellow.light": c("warn"),
    "base.magenta": c("code-title"),
    "base.magenta.light": c("code-title"),
    "base.cyan": c("code-string"),
    "base.cyan.light": c("code-string"),
  };
  // The page has ok, warn, bad and info as text and marks only; as fills they take the page's soft style. Its destructive
  // is monochrome, so the danger button keeps that and danger fills take the bad tone.
  for (const [name, tone] of Object.entries(tones)) {
    out[`${name}.background`] = tone;
    out[`${name}.foreground`] = background;
    out[`${name}.hover.background`] = alpha(tone, 0.9);
    out[`${name}.active.background`] = alpha(tone, 0.9);
    const fill = name === "danger" ? soft(c("destructive")) : soft(tone);
    out[`button.${name}.background`] = fill.bg;
    out[`button.${name}.foreground`] = name === "danger" ? c("destructive") : tone;
    out[`button.${name}.hover.background`] = fill.hover;
    out[`button.${name}.active.background`] = fill.hover;
  }
  return Object.fromEntries(Object.entries(out).sort(([a], [b]) => (a < b ? -1 : 1)));
}

/** The theme file's text for the given index.css. */
export function generate(css: string): string {
  const light = tokens(css, ":root");
  const dark = { ...light, ...tokens(css, ".dark") };
  const radius = Number.parseFloat(light.radius) * 16;

  const theme = (name: string, mode: "light" | "dark", t: Record<string, string>) => ({
    name,
    mode,
    // GPUI Component's `radius` is its general corner (the page's rounded-lg) and `radius.lg` its dialogs (rounded-xl);
    // both are whole px here, and the app sets the exact floats from `radii`.
    radius: Math.round(radius),
    "radius.lg": Math.round(radius * 1.4),
    // The page draws no shadows on controls.
    shadow: false,
    // The base size (rem): other sizes take `fonts::sans(size)`, because the font's optical size follows the font size.
    "font.family": "fstack Sans 16",
    "font.size": 16,
    "mono_font.family": "fstack Mono",
    "mono_font.size": 13,
    colors: colors(t, mode === "dark"),
    // The editor's syntax colors: the page's `.hljs-*` rules group highlight.js's classes under these seven, and `variable`
    // is the text no class colors (`.hljs`).
    highlight: {
      "editor.foreground": t["code-text"],
      // The page's editor has one background, the gutter included; the engine's dark default tints the gutter.
      "editor.background": t.background,
      "editor.gutter.background": t.background,
      syntax: {
        variable: { color: t["code-text"] },
        keyword: { color: t["code-keyword"] },
        title: { color: t["code-title"] },
        string: { color: t["code-string"] },
        number: { color: t["code-number"] },
        type: { color: t["code-type"] },
        comment: { color: t["code-comment"], font_style: "italic" },
      },
    },
  });

  // The tokens the app's own controls paint with, as the page names them (the shadcn variables and the tones).
  const NAMES = [
    "background",
    "foreground",
    "card",
    "card-foreground",
    "popover",
    "popover-foreground",
    "primary",
    "primary-foreground",
    "secondary",
    "secondary-foreground",
    "muted",
    "muted-foreground",
    "accent",
    "accent-foreground",
    "destructive",
    "border",
    "input",
    "ring",
    "surface",
    "ok",
    "warn",
    "bad",
    "info",
    // The page's code colors (highlight.js classes in index.css), for the editor and the file icons.
    "code-text",
    "code-keyword",
    "code-title",
    "code-string",
    "code-number",
    "code-type",
    "code-tag",
    "code-comment",
  ];
  const pick = (t: Record<string, string>) => Object.fromEntries(NAMES.map((n) => [n, t[n]]));

  const out = {
    name: "fstack",
    radii: radii(css, radius),
    tokens: { light: pick(light), dark: pick(dark) },
    themes: [theme("fstack Light", "light", light), theme("fstack Dark", "dark", dark)],
  };
  return JSON.stringify(out, null, 2) + "\n";
}

if (import.meta.main) {
  await Bun.write(OUT, generate(await Bun.file(CSS).text()));
  console.log(`wrote ${path.relative(ROOT, OUT)}`);
}

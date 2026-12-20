// The pure parts of the self-update: versions, GitHub's release, and when an update must be refused.
import type { MessageKey } from "../../shared/i18n.ts";

export const RELEASES_URL = "https://api.github.com/repos/mysbryce/fstack/releases/latest";
const TAG_URL = "https://github.com/mysbryce/fstack/releases/tag/";
const MAX_NOTES = 50_000;

export interface Release {
  /** "0.2.0": the tag without its "v". */
  version: string;
  /** "v0.2.0": the git tag, safe to hand to git because only a semver tag gets here. */
  tag: string;
  notes: string;
  url: string;
}

const SEMVER = /^v?(\d{1,9})\.(\d{1,9})\.(\d{1,9})(?:-([0-9A-Za-z][0-9A-Za-z.-]*))?(?:\+[0-9A-Za-z.-]+)?$/;
const collator = new Intl.Collator("en", { numeric: true });

/** shortcut: pre-release parts compare as one natural-order string, not identifier by identifier; fix if a release is ever tagged with one. */
function parse(v: string) {
  const m = SEMVER.exec(v);
  return m ? { core: [Number(m[1]), Number(m[2]), Number(m[3])], pre: m[4] ?? "" } : null;
}

/** True when `latest` is a higher version than `current`. Anything that is not semver is never newer. */
export function isNewer(latest: string, current: string): boolean {
  const a = parse(latest);
  const b = parse(current);
  if (!a || !b) return false;
  for (let i = 0; i < 3; i++) if (a.core[i] !== b.core[i]) return a.core[i] > b.core[i];
  if (a.pre === b.pre) return false;
  // 1.0.0 comes after 1.0.0-rc.1.
  if (!a.pre || !b.pre) return !a.pre;
  return collator.compare(a.pre, b.pre) > 0;
}

/** What GitHub's "latest release" answers, or null when it holds no usable tag. */
export function parseRelease(json: unknown): Release | null {
  const r = json as { tag_name?: unknown; body?: unknown; html_url?: unknown } | null;
  if (typeof r?.tag_name !== "string" || !parse(r.tag_name)) return null;
  const tag = r.tag_name;
  const url =
    typeof r.html_url === "string" && r.html_url.startsWith("https://github.com/") ? r.html_url : TAG_URL + tag;
  return {
    version: tag.replace(/^v/, ""),
    tag,
    notes: typeof r.body === "string" ? r.body.slice(0, MAX_NOTES) : "",
    url,
  };
}

export interface TreeState {
  /** The app's own folder is the top of a git repository that has an origin. */
  clone: boolean;
  /** `git status --porcelain` lists something. */
  dirty: boolean;
  /** HEAD is an ancestor of the release tag; null while the tag is not fetched yet. */
  ancestor: boolean | null;
  /** A session in some workspace is running a turn. */
  busy: boolean;
}

/** The error key for the first reason not to update, or null when nothing stands in the way. */
export function refusal(s: TreeState): MessageKey | null {
  if (!s.clone) return "err.updateNoGit";
  if (s.dirty) return "err.updateDirty";
  if (s.ancestor === false) return "err.updateDiverged";
  if (s.busy) return "err.updateBusy";
  return null;
}

/** The end of a command's output, which is where the reason for a failure is. */
export function tail(text: string, max = 400): string {
  const t = text.trim();
  return t.length > max ? `…${t.slice(-max)}` : t;
}

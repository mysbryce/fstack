import { cpSync, existsSync, readdirSync, readFileSync } from "node:fs";
import { homedir } from "node:os";
import path from "node:path";
import { AGENTS, type AgentKind, type SkillInfo } from "../../shared/types.ts";
import { within } from "../folder/files.ts";
import { frontmatter as parseFrontmatter } from "./commands.ts";
import { LEARNED_DIR } from "./learn.ts";

/** Skills that ship with fstack, one folder each with a SKILL.md. */
const SKILLS_DIR = path.resolve(import.meta.dirname, "..", "..", "skills");

/** Where each CLI looks for project skills, relative to the workspace folder. */
export const SKILL_PATHS: Record<AgentKind, string> = {
  claude: ".claude/skills",
  codex: ".agents/skills",
  agy: ".agents/skills",
  api: ".agents/skills",
};

/** Where each CLI looks for the user's own skills, relative to the home folder, so they apply in every project. */
// shortcut: the api agent reads only the workspace's .agents/skills, so one installed for every project misses it; read ~/.agents/skills there once someone needs it.
const USER_SKILL_PATHS = [".claude/skills", ".agents/skills", ".gemini/config/skills"];
const HOME = homedir();

/** Left out of a copy: git metadata, and a project bundled under vendor/'s tests, benchmarks, docker files and builds. */
const SKIP = /(^|[\\/])\.git$|[\\/]vendor[\\/][^\\/]+[\\/](tests|benchmark|docker|build|[^\\/]+\.egg-info)$/;

const frontmatter = (file: string) => parseFrontmatter(readFileSync(file, "utf8"));

interface Found {
  name: string;
  description: string;
  dir: string;
  learned: boolean;
}

/** Skill folders in `root`: real folders only, so a link cannot pull files from elsewhere into a copy. */
function skillsIn(root: string | null, learned: boolean): Found[] {
  if (!root || !existsSync(root)) return [];
  return readdirSync(root, { withFileTypes: true })
    .filter((d) => d.isDirectory() && existsSync(path.join(root, d.name, "SKILL.md")))
    .map((d) => ({
      name: d.name,
      description: frontmatter(path.join(root, d.name, "SKILL.md")).description ?? "",
      dir: path.join(root, d.name),
      learned,
    }));
}

/** fstack's own skills, then the ones /learn-my-flow drafted in this folder; the first of a name wins. */
function found(cwd: string): Found[] {
  const all = [...skillsIn(SKILLS_DIR, false), ...skillsIn(within(cwd, LEARNED_DIR), true)];
  return all.filter((s, i) => all.findIndex((x) => x.name === s.name) === i);
}

function info(cwd: string, { name, description, learned }: Found): SkillInfo {
  const installed = AGENTS.filter((a) => existsSync(path.join(cwd, SKILL_PATHS[a], name, "SKILL.md")));
  const everywhere = USER_SKILL_PATHS.every((dir) => existsSync(path.join(HOME, dir, name, "SKILL.md")));
  return { name, description, installed, ...(learned ? { learned } : {}), everywhere };
}

export function listSkills(cwd: string): SkillInfo[] {
  return found(cwd).map((s) => info(cwd, s));
}

/**
 * Copies a skill into every CLI's skill folder: the workspace's, or with `everywhere` the user's own, which every
 * project reads. Returns null for an unknown skill.
 */
export function installSkill(
  cwd: string,
  name: string,
  everywhere = false,
): { skill: SkillInfo; paths: string[] } | null {
  // Only names from the listing reach the file system, so `name` cannot point outside the skill folders.
  const skill = found(cwd).find((s) => s.name === name);
  if (!skill) return null;
  const [base, dirs] = everywhere ? [HOME, USER_SKILL_PATHS] : [cwd, [...new Set(Object.values(SKILL_PATHS))]];
  const paths = dirs.map((dir) => path.join(base, dir, skill.name));
  for (const p of paths) {
    const filter = (src: string) => !SKIP.test(src);
    cpSync(skill.dir, p, { recursive: true, force: true, filter });
  }
  return { skill: info(cwd, skill), paths: everywhere ? paths : dirs.map((dir) => path.join(dir, skill.name)) };
}

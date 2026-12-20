import { cpSync, existsSync, readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { AGENTS, type AgentKind, type SkillInfo } from "../../shared/types.ts";
import { frontmatter as parseFrontmatter } from "./commands.ts";

/** Skills that ship with fstack, one folder each with a SKILL.md. */
const SKILLS_DIR = path.resolve(import.meta.dirname, "..", "..", "skills");

/** Where each CLI looks for project skills, relative to the workspace folder. */
export const SKILL_PATHS: Record<AgentKind, string> = {
  claude: ".claude/skills",
  codex: ".agents/skills",
  agy: ".agents/skills",
  api: ".agents/skills",
};

/** Left out of a copy: git metadata, and a project bundled under vendor/'s tests, benchmarks, docker files and builds. */
const SKIP = /(^|[\\/])\.git$|[\\/]vendor[\\/][^\\/]+[\\/](tests|benchmark|docker|build|[^\\/]+\.egg-info)$/;

const frontmatter = (file: string) => parseFrontmatter(readFileSync(file, "utf8"));

function bundled(): { name: string; description: string }[] {
  if (!existsSync(SKILLS_DIR)) return [];
  return readdirSync(SKILLS_DIR, { withFileTypes: true })
    .filter((d) => d.isDirectory() && existsSync(path.join(SKILLS_DIR, d.name, "SKILL.md")))
    .map((d) => ({
      name: d.name,
      description: frontmatter(path.join(SKILLS_DIR, d.name, "SKILL.md")).description ?? "",
    }));
}

function info(cwd: string, skill: { name: string; description: string }): SkillInfo {
  const installed = AGENTS.filter((a) => existsSync(path.join(cwd, SKILL_PATHS[a], skill.name, "SKILL.md")));
  return { ...skill, installed };
}

export function listSkills(cwd: string): SkillInfo[] {
  return bundled().map((s) => info(cwd, s));
}

/** Copies a bundled skill into every CLI's project skill folder. Returns null for an unknown skill. */
export function installSkill(cwd: string, name: string): { skill: SkillInfo; paths: string[] } | null {
  // Only names from the bundled list reach the file system, so `name` cannot point outside SKILLS_DIR.
  const skill = bundled().find((s) => s.name === name);
  if (!skill) return null;
  const paths = [...new Set(Object.values(SKILL_PATHS))].map((dir) => path.join(dir, skill.name));
  for (const p of paths) {
    const filter = (src: string) => !SKIP.test(src);
    cpSync(path.join(SKILLS_DIR, skill.name), path.join(cwd, p), { recursive: true, force: true, filter });
  }
  return { skill: info(cwd, skill), paths };
}

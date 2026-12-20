import assert from "node:assert/strict";
import { existsSync, mkdtempSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { installSkill } from "./skills.ts";

const vendored = path.resolve(import.meta.dirname, "..", "skills", "audier", "vendor", "faster-whisper", "faster_whisper");

test("installing a skill copies its bundled project without git metadata or tests", { skip: !existsSync(vendored) && "submodule not checked out" }, () => {
  const cwd = mkdtempSync(path.join(os.tmpdir(), "fstack-skill-"));
  const done = installSkill(cwd, "audier");
  assert.ok(done);
  const at = (p: string) => existsSync(path.join(cwd, ".agents", "skills", "audier", p));
  assert.ok(at("SKILL.md"));
  assert.ok(at("scripts/audier.py"));
  assert.ok(at("vendor/faster-whisper/faster_whisper/transcribe.py"));
  assert.ok(at("vendor/faster-whisper/setup.py"));
  assert.equal(at("vendor/faster-whisper/.git"), false);
  assert.equal(at("vendor/faster-whisper/tests"), false);
  assert.equal(at("vendor/faster-whisper/benchmark"), false);
  assert.ok(existsSync(path.join(cwd, ".claude", "skills", "audier", "SKILL.md")));
});

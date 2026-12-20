import assert from "node:assert/strict";
import { test } from "bun:test";
import { isNewer, parseRelease, refusal, tail, type TreeState } from "./rules.ts";

test("compares versions the way semver does, with or without a leading v", () => {
  assert.equal(isNewer("v0.2.0", "0.1.0"), true);
  assert.equal(isNewer("0.1.1", "0.1.0"), true);
  assert.equal(isNewer("1.0.0", "0.9.9"), true);
  // Numbers, not text: 0.10.0 is after 0.9.0.
  assert.equal(isNewer("0.10.0", "0.9.0"), true);
  assert.equal(isNewer("0.9.0", "0.10.0"), false);
  assert.equal(isNewer("v0.1.0", "0.1.0"), false);
  assert.equal(isNewer("0.1.0", "0.2.0"), false);
});

test("a pre-release is before its release, and what is not semver is never newer", () => {
  assert.equal(isNewer("1.0.0", "1.0.0-rc.1"), true);
  assert.equal(isNewer("1.0.0-rc.1", "1.0.0"), false);
  assert.equal(isNewer("1.0.0-rc.2", "1.0.0-rc.1"), true);
  assert.equal(isNewer("1.0.0-rc.10", "1.0.0-rc.2"), true);
  assert.equal(isNewer("nightly", "0.1.0"), false);
  assert.equal(isNewer("0.2.0", "dev"), false);
  assert.equal(isNewer("0.2", "0.1.0"), false);
});

test("reads a GitHub release and ignores one it cannot use", () => {
  const release = parseRelease({
    tag_name: "v0.2.0",
    body: "## New\n- updates",
    html_url: "https://github.com/mysbryce/fstack/releases/tag/v0.2.0",
    draft: false,
  });
  assert.deepEqual(release, {
    version: "0.2.0",
    tag: "v0.2.0",
    notes: "## New\n- updates",
    url: "https://github.com/mysbryce/fstack/releases/tag/v0.2.0",
  });
  // No notes, and a link that is not GitHub's, still make a release the page can show.
  const bare = parseRelease({ tag_name: "0.3.1", body: null, html_url: "javascript:alert(1)" });
  assert.equal(bare?.notes, "");
  assert.equal(bare?.url, "https://github.com/mysbryce/fstack/releases/tag/0.3.1");
  assert.equal(parseRelease({ message: "Not Found" }), null);
  assert.equal(parseRelease({ tag_name: "latest" }), null);
  // A tag goes to git as an argument: nothing that starts with a dash or holds a space gets that far.
  assert.equal(parseRelease({ tag_name: "--upload-pack=x" }), null);
  assert.equal(parseRelease({ tag_name: "v1.0.0 --force" }), null);
  assert.equal(parseRelease(null), null);
});

test("refuses an update for the first reason that applies", () => {
  const ok: TreeState = { clone: true, dirty: false, ancestor: true, busy: false };
  assert.equal(refusal(ok), null);
  // The tag is not fetched yet: nothing is known against it.
  assert.equal(refusal({ ...ok, ancestor: null }), null);
  assert.equal(refusal({ ...ok, clone: false }), "err.updateNoGit");
  assert.equal(refusal({ ...ok, dirty: true }), "err.updateDirty");
  assert.equal(refusal({ ...ok, ancestor: false }), "err.updateDiverged");
  assert.equal(refusal({ ...ok, busy: true }), "err.updateBusy");
  assert.equal(refusal({ clone: false, dirty: true, ancestor: false, busy: true }), "err.updateNoGit");
  assert.equal(refusal({ ...ok, dirty: true, busy: true }), "err.updateDirty");
});

test("keeps the end of a long output", () => {
  assert.equal(tail("  short \n"), "short");
  const out = tail(`${"a".repeat(1000)}\nerror: the end`);
  assert.equal(out.length, 401);
  assert.ok(out.endsWith("error: the end"));
});

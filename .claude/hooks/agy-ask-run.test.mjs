// Tests for .claude/skills/agy-ask/run.mjs's argument handling. They never start agy.
import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, writeFileSync, rmSync, realpathSync, linkSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { agyArgs, parseArgs, SETTINGS, DEFAULT_TIMEOUT } from "../skills/agy-ask/run.mjs";

function scratch() {
  const dir = realpathSync.native(mkdtempSync(path.join(tmpdir(), "agy-run-")));
  const brief = path.join(dir, "agy-x-brief.md");
  writeFileSync(brief, "Read AGENTS.md and list its headings.\n");
  return { dir, brief, out: path.join(dir, "agy-x.txt") };
}

test("agy_gets_plan_mode_the_sandbox_and_an_empty_allow_list_once_each", () => {
  const args = agyArgs("C:/s/agy-x-brief.md");
  assert.deepEqual(args.slice(0, 7), ["--mode", "plan", "--sandbox", "--settings", SETTINGS, "--print-timeout", `${DEFAULT_TIMEOUT}s`]);
  assert.equal(SETTINGS, '{"permissions":{"allow":[]}}');
  assert.equal(args.filter((a) => a === "--mode").length, 1);
  assert.equal(args.filter((a) => a === "--settings").length, 1);
  assert.equal(args[7], "-p");
  assert.equal(args.length, 9);
  assert.ok(!args.includes("--dangerously-skip-permissions"));
});

test("the_prompt_only_names_the_brief_file", () => {
  const args = agyArgs("C:/Users/Home Office/s/agy-x-brief.md", 300);
  assert.match(args[8], /^Read C:\/Users\/Home Office\/s\/agy-x-brief\.md and do what it asks\./);
  assert.match(args[8], /no file writes and no terminal commands/);
  assert.equal(args[6], "300s");
});

test("parses_a_brief_an_output_and_a_timeout", () => {
  const s = scratch();
  try {
    assert.deepEqual(parseArgs([s.brief, s.out]), { brief: s.brief, out: s.out, timeout: DEFAULT_TIMEOUT });
    assert.equal(parseArgs([s.brief, s.out, "--timeout", "120"]).timeout, 120);
  } finally {
    rmSync(s.dir, { recursive: true, force: true });
  }
});

test("refuses_bad_arguments", () => {
  const s = scratch();
  try {
    assert.match(parseArgs([s.brief]).error, /^usage:/);
    assert.match(parseArgs([s.brief, s.out, "extra"]).error, /^usage:/);
    assert.match(parseArgs([path.join(s.dir, "missing.md"), s.out]).error, /^no brief file/);
    assert.match(parseArgs([s.brief, path.join(s.dir, "no-such-folder", "o.txt")]).error, /^no folder/);
    assert.match(parseArgs([s.brief, s.brief]).error, /can't be the brief/);
    assert.match(parseArgs([s.brief, s.out, "--timeout", "5"]).error, /--timeout/);
    assert.match(parseArgs([s.brief, s.out, "--timeout", "999"]).error, /--timeout/);
    assert.match(parseArgs([s.brief, s.out, "--timeout", "x"]).error, /--timeout/);
    assert.match(parseArgs([s.brief, s.out, "--timeout", "501"]).error, /--timeout/);
  } finally {
    rmSync(s.dir, { recursive: true, force: true });
  }
});

test("the_output_goes_only_to_a_file_under_the_temp_folder", () => {
  const s = scratch();
  try {
    // The temp folder's parent exists and is never under the temp folder, wherever the checkout sits (a repo file, or
    // real config, would be the same).
    const outside = path.join(path.dirname(realpathSync.native(tmpdir())), "agy-x.txt");
    assert.match(parseArgs([s.brief, outside]).error, /under the temp folder/);
    assert.match(parseArgs([s.brief, s.dir]).error, /is a folder/);
    assert.equal(parseArgs([s.brief, path.join(s.dir, "nested-ok.txt")]).error, undefined);
  } finally {
    rmSync(s.dir, { recursive: true, force: true });
  }
});

test("a_linked_output_file_is_refused", () => {
  const s = scratch();
  try {
    const target = path.join(s.dir, "target.txt");
    writeFileSync(target, "real file\n");
    const hard = path.join(s.dir, "hard.txt");
    linkSync(target, hard);
    assert.match(parseArgs([s.brief, hard]).error, /is a link/);
    let soft = null;
    try {
      soft = path.join(s.dir, "soft.txt");
      symlinkSync(target, soft);
    } catch {
      soft = null; // Windows without the symlink privilege
    }
    if (soft) assert.match(parseArgs([s.brief, soft]).error, /is a link/);
  } finally {
    rmSync(s.dir, { recursive: true, force: true });
  }
});

test("the_brief_and_the_output_are_compared_without_case_on_windows", { skip: process.platform !== "win32" }, () => {
  const s = scratch();
  try {
    assert.match(parseArgs([s.brief, s.brief.toUpperCase()]).error, /can't be the brief/);
  } finally {
    rmSync(s.dir, { recursive: true, force: true });
  }
});

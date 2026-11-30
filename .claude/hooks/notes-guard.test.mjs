// Tests for the scout's notes guard (notes-guard.mjs). Each case runs the hook as a child process, with the notes
// folder as its argument and the PreToolUse JSON on stdin, as Claude Code runs it.
import { test, describe, after } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HOOK = path.join(path.dirname(fileURLToPath(import.meta.url)), "notes-guard.mjs");

const created = [];
after(() => {
  for (const dir of created) fs.rmSync(dir, { recursive: true, force: true });
});

/** A checkout (a folder with a .git entry) holding docs/research, and a sibling checkout beside it. */
function checkouts() {
  const parent = fs.mkdtempSync(path.join(os.tmpdir(), "notes-guard-"));
  created.push(parent);
  const make = (name) => {
    const root = path.join(parent, name);
    fs.mkdirSync(path.join(root, ".git"), { recursive: true });
    fs.mkdirSync(path.join(root, "docs", "research"), { recursive: true });
    fs.mkdirSync(path.join(root, "src"), { recursive: true });
    return root;
  };
  return { root: make("scout"), sibling: make("lead"), parent };
}

function runRaw(args, stdin) {
  const r = spawnSync(process.execPath, [HOOK, ...args], { input: stdin, encoding: "utf8", timeout: 30000 });
  return { status: r.status, stdout: r.stdout ?? "", stderr: r.stderr ?? "" };
}

function write(cwd, filePath, { tool = "Write", folder = "docs/research" } = {}) {
  return runRaw([folder], JSON.stringify({ tool_name: tool, tool_input: { file_path: filePath, content: "x" }, cwd }));
}

function decisionOf(r) {
  assert.equal(r.status, 0, r.stderr);
  if (!r.stdout.trim()) return null;
  return JSON.parse(r.stdout).hookSpecificOutput;
}

function refused(r, fragment) {
  const d = decisionOf(r);
  assert.equal(d?.permissionDecision, "deny", "expected a refusal");
  assert.match(d.permissionDecisionReason, /Why: \S/);
  if (fragment) assert.ok(d.permissionDecisionReason.includes(fragment), d.permissionDecisionReason);
}

const allowed = (r) => assert.equal(decisionOf(r), null);

describe("notes guard: a note in docs/research of the scout's own checkout passes", () => {
  const { root } = checkouts();
  test("Write by an absolute path", () => allowed(write(root, path.join(root, "docs", "research", "2026-12-01-topic.md"))));
  test("Write by a relative path", () => allowed(write(root, "docs/research/2026-12-01-topic.md")));
  test("Edit from a subfolder of the checkout", () => allowed(write(path.join(root, "src"), "../docs/research/a.md", { tool: "Edit" })));
  test("a note in a subfolder of docs/research", () => allowed(write(root, "docs/research/2026-12-01-topic/figure.md")));
  test("a tool that writes no file is no concern of it", () => {
    allowed(runRaw(["docs/research"], JSON.stringify({ tool_name: "Read", tool_input: { file_path: "src/a.ts" }, cwd: root })));
  });
});

describe("notes guard: every other path is refused", () => {
  const { root, sibling } = checkouts();
  const cases = [
    ["a source file", path.join(root, "src", "a.ts")],
    ["AGENTS.md", path.join(root, "AGENTS.md")],
    ["docs/research itself, as a file", path.join(root, "docs", "research")],
    ["a folder whose name only starts the same", path.join(root, "docs", "research-old", "a.md")],
    ["a way out with ..", path.join(root, "docs", "research", "..", "PLAN.md")],
    ["docs/research of another checkout", path.join(sibling, "docs", "research", "a.md")],
    ["the temp folder", path.join(os.tmpdir(), "a.md")],
  ];
  for (const [name, file] of cases) {
    test(`Write: ${name}`, () => refused(write(root, file), "outside"));
    test(`Edit: ${name}`, () => refused(write(root, file, { tool: "Edit" }), "outside"));
  }
  test("MultiEdit and NotebookEdit are read too", () => {
    refused(write(root, "src/a.ts", { tool: "MultiEdit" }), "outside");
    refused(runRaw(["docs/research"], JSON.stringify({ tool_name: "NotebookEdit", tool_input: { notebook_path: "src/a.ipynb" }, cwd: root })), "outside");
  });
});

describe("notes guard: fails closed", () => {
  const { root, parent } = checkouts();
  test("no input", () => refused(runRaw(["docs/research"], "")));
  test("input that isn't JSON", () => refused(runRaw(["docs/research"], "{")));
  test("no tool name", () => refused(runRaw(["docs/research"], JSON.stringify({ tool_input: { file_path: "docs/research/a.md" }, cwd: root }))));
  test("no file path", () => refused(runRaw(["docs/research"], JSON.stringify({ tool_name: "Write", tool_input: {}, cwd: root }))));
  test("no notes folder argument", () => refused(write(root, "docs/research/a.md", { folder: "" })));
  test("an absolute notes folder", () => refused(write(root, "docs/research/a.md", { folder: root })));
  test("a notes folder that climbs out", () => refused(write(root, "docs/research/a.md", { folder: "../x" })));
  test("a cwd in no checkout", () => refused(write(parent, path.join(root, "docs", "research", "a.md"))));
});

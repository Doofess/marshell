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

function runRaw(args, stdin, env) {
  const r = spawnSync(process.execPath, [HOOK, ...args], { input: stdin, encoding: "utf8", timeout: 30000, env: { ...process.env, ...env } });
  return { status: r.status, stdout: r.stdout ?? "", stderr: r.stderr ?? "" };
}

function write(cwd, filePath, { tool = "Write", folder = "docs/research", env } = {}) {
  return runRaw([folder], JSON.stringify({ tool_name: tool, tool_input: { file_path: filePath, content: "x" }, cwd }), env);
}

/** The env that makes the hook's os.tmpdir() return `dir`, on Windows and elsewhere. */
const tempEnv = (dir) => ({ TEMP: dir, TMP: dir, TMPDIR: dir });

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

// The hook reads the temp folder from os.tmpdir(), so these cases point TEMP at a fake one and never touch the real
// marshell-scout folder.
const realTemp = fs.realpathSync.native(os.tmpdir());
// On this PC TEMP holds the 8.3 form (C:\Users\HOMEOF~1\...), and so does the GitHub runner's.
const shortTemp = process.platform === "win32" && os.tmpdir().includes("~") ? os.tmpdir() : null;
const noShort = !shortTemp && "TEMP holds no 8.3 short form (a ~) here";

/**
 * A fresh fake temp folder by its long path. `inRepo` puts a .git above it, as a dotfiles repo in the home folder
 * would; without it, a refusal can't come from a checkout above temp.
 */
function fakeTemp({ inRepo = false } = {}) {
  const top = fs.realpathSync.native(fs.mkdtempSync(path.join(os.tmpdir(), "notes-guard-temp-")));
  created.push(top);
  if (inRepo) fs.mkdirSync(path.join(top, ".git"));
  const temp = path.join(top, "Temp");
  fs.mkdirSync(temp);
  return temp;
}
/** `long` under the real temp folder, written through its 8.3 short form. */
const short = (long) => path.join(shortTemp, path.relative(realTemp, long));

describe("notes guard: a probe file under <temp>/marshell-scout/ passes", () => {
  const { root } = checkouts();
  const temp = fakeTemp({ inRepo: true });
  const env = tempEnv(temp);
  const file = path.join(temp, "marshell-scout", "copilot-error-order", "probe.mjs");
  test("Write by the long path, into a folder not made yet", () => allowed(write(root, file, { env })));
  test("Write by the 8.3 short path", { skip: noShort }, () => allowed(write(root, short(file), { env })));
  test("TEMP in the 8.3 short form", { skip: noShort }, () => allowed(write(root, file, { env: tempEnv(short(temp)) })));
  test("a .git above the temp folder doesn't turn it off", () => {
    assert.ok(fs.existsSync(path.join(temp, "..", ".git")));
    allowed(write(root, file, { env }));
  });
  test("a file straight in marshell-scout", () => allowed(write(root, path.join(temp, "marshell-scout", "probe.mjs"), { env })));
  test("Edit, MultiEdit and NotebookEdit too", () => {
    allowed(write(root, file, { tool: "Edit", env }));
    allowed(write(root, file, { tool: "MultiEdit", env }));
    const nb = { tool_name: "NotebookEdit", tool_input: { notebook_path: path.join(temp, "marshell-scout", "t", "a.ipynb") }, cwd: root };
    allowed(runRaw(["docs/research"], JSON.stringify(nb), env));
  });
  test("the real temp folder, TEMP left alone", () => allowed(write(root, path.join(os.tmpdir(), "marshell-scout", "notes-guard-topic", "probe.mjs"))));
  test("docs/research still passes", () => allowed(write(root, "docs/research/2026-12-04-topic.md", { env })));
});

describe("notes guard: anywhere else in temp, a checkout in marshell-scout, or a link out of it is refused", () => {
  const { root, sibling } = checkouts();
  const temp = fakeTemp();
  const env = tempEnv(temp);
  const scout = path.join(temp, "marshell-scout");
  fs.mkdirSync(path.join(scout, "repo", ".git"), { recursive: true });
  // A worktree's .git is a file naming its git folder.
  fs.mkdirSync(path.join(scout, "worktree"), { recursive: true });
  fs.writeFileSync(path.join(scout, "worktree", ".git"), "gitdir: elsewhere\n");
  fs.symlinkSync(sibling, path.join(scout, "link"), "junction");
  const sep = path.sep;
  const repo = path.resolve(path.dirname(HOOK), "..", "..");
  const cases = [
    ["temp's top level", path.join(temp, "a.md")],
    ["another agent's scratchpad", path.join(temp, "claude", "s", "x", "scratchpad", "f")],
    ["another temp folder", path.join(temp, "other", "f")],
    ["marshell-scout itself, as a file", scout],
    ["a folder whose name only starts the same", path.join(temp, "marshell-scout-old", "f")],
    ["a climb out of marshell-scout with ..", `${scout}${sep}topic${sep}..${sep}..${sep}a.md`],
    ["a checkout in marshell-scout", path.join(scout, "repo", "src", "a.ts")],
    ["a checkout's folder not made yet, in marshell-scout", path.join(scout, "repo", "new", "a.ts")],
    ["a worktree in marshell-scout", path.join(scout, "worktree", "a.ts")],
    ["a junction in marshell-scout to a checkout", path.join(scout, "link", "src", "a.ts")],
    ["a .git gitdir file, which would make a worktree", path.join(scout, "x", ".git")],
    ["a file in a .git folder, which would make a repo", path.join(scout, "x", ".git", "config")],
    ["a .GIT folder in another case", path.join(scout, "x", ".GIT", "config")],
    ["a .git straight in marshell-scout", path.join(scout, ".git", "config")],
    ["the scout's own checkout outside its notes folder", path.join(root, "src", "a.ts")],
    ["the checkout these tests run in", path.join(repo, "AGENTS.md")],
  ];
  for (const [name, file] of cases) test(`Write: ${name}`, () => refused(write(root, file, { env }), "outside"));

  test("marshell-scout that is itself a checkout", () => {
    const t = fakeTemp();
    fs.mkdirSync(path.join(t, "marshell-scout", ".git"), { recursive: true });
    refused(write(root, path.join(t, "marshell-scout", "topic", "f"), { env: tempEnv(t) }), "outside");
  });
  test("marshell-scout that is a junction to a folder elsewhere", () => {
    const t = fakeTemp();
    const elsewhere = path.join(t, "..", "elsewhere");
    fs.mkdirSync(elsewhere);
    fs.symlinkSync(elsewhere, path.join(t, "marshell-scout"), "junction");
    refused(write(root, path.join(t, "marshell-scout", "topic", "f"), { env: tempEnv(t) }), "outside");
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

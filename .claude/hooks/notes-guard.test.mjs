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
const key = (p) => (process.platform === "win32" ? String(p).toLowerCase() : String(p));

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
/** The env that makes the hook's os.homedir() return `dir`. */
const homeEnv = (dir) => ({ USERPROFILE: dir, HOME: dir });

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

describe("notes guard: a probe file in a scratch folder under the OS temp folder, in no checkout, passes", () => {
  const { root } = checkouts();
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), "notes-guard-scratch-"));
  created.push(scratch);
  const longTemp = fs.realpathSync.native(os.tmpdir());
  // On this PC TEMP holds the 8.3 form (C:\Users\HOMEOF~1\...), and so does the GitHub runner's.
  const shortTemp = key(os.tmpdir()) !== key(longTemp) ? os.tmpdir() : null;
  const name = path.basename(scratch);
  test("Write by the long path", () => allowed(write(root, path.join(longTemp, name, "probe.mjs"))));
  test("Write by the 8.3 short path", { skip: !shortTemp && "TEMP holds no 8.3 short form here" }, () => {
    allowed(write(root, path.join(shortTemp, name, "probe.mjs")));
  });
  test("Write into a folder not made yet", () => allowed(write(root, path.join(scratch, "fake-server", "server.mjs"))));
  test("Write straight into the temp folder", () => allowed(write(root, path.join(longTemp, "notes-guard-probe.txt"))));
  test("Edit, MultiEdit and NotebookEdit too", () => {
    allowed(write(root, path.join(scratch, "probe.mjs"), { tool: "Edit" }));
    allowed(write(root, path.join(scratch, "probe.mjs"), { tool: "MultiEdit" }));
    allowed(runRaw(["docs/research"], JSON.stringify({ tool_name: "NotebookEdit", tool_input: { notebook_path: path.join(scratch, "a.ipynb") }, cwd: root })));
  });
  test("docs/research still passes", () => allowed(write(root, "docs/research/2026-12-04-topic.md")));
});

describe("notes guard: a checkout, a worktree or a way out of the temp folder is no scratch folder", () => {
  const { root, sibling, parent } = checkouts();
  // A worktree's .git is a file naming its git folder.
  const worktree = path.join(parent, "worktree");
  fs.mkdirSync(path.join(worktree, "src"), { recursive: true });
  fs.writeFileSync(path.join(worktree, ".git"), "gitdir: elsewhere\n");
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), "notes-guard-scratch-"));
  created.push(scratch);
  const link = path.join(scratch, "link");
  fs.symlinkSync(sibling, link, "junction");
  const sep = path.sep;
  const repo = path.resolve(path.dirname(HOOK), "..", "..");
  const cases = [
    ["a checkout under the temp folder", path.join(sibling, "src", "a.ts")],
    ["a checkout's folder not made yet, under the temp folder", path.join(sibling, "new", "a.ts")],
    ["a worktree under the temp folder", path.join(worktree, "src", "a.ts")],
    ["a junction in a scratch folder to a checkout", path.join(link, "src", "a.ts")],
    ["the scout's own checkout outside its notes folder", path.join(root, "src", "a.ts")],
    ["the checkout these tests run in", path.join(repo, "AGENTS.md")],
    ["a climb out of the temp folder with ..", `${os.tmpdir()}${sep}..${sep}a.md`],
    ["a climb out of a scratch folder with ..", `${scratch}${sep}..${sep}..${sep}a.md`],
  ];
  for (const [name, file] of cases) test(`Write: ${name}`, () => refused(write(root, file), "outside"));
});

describe("notes guard: a temp folder that is a drive root or holds the home folder gives no scratch folder", () => {
  const { root } = checkouts();
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), "notes-guard-scratch-"));
  created.push(scratch);
  const longTemp = fs.realpathSync.native(os.tmpdir());
  const file = path.join(scratch, "probe.mjs");
  const driveRoot = path.parse(longTemp).root;
  test("TEMP set to the drive root", () => refused(write(root, file, { env: tempEnv(driveRoot) }), "outside"));
  // With the home folder on the same drive the home rule refuses too; this case leaves the drive-root rule alone.
  test("TEMP set to the drive root, with the home folder on another drive", { skip: process.platform !== "win32" && "one root on POSIX" }, () => {
    const other = /^[yY]:/.test(driveRoot) ? "Z:\\nohome" : "Y:\\nohome";
    refused(write(root, file, { env: { ...tempEnv(driveRoot), ...homeEnv(other) } }), "outside");
  });
  test("the home folder is the temp folder", () => refused(write(root, file, { env: homeEnv(longTemp) }), "outside"));
  test("the home folder sits inside the temp folder", () => refused(write(root, file, { env: homeEnv(scratch) }), "outside"));
  test("the same file passes with TEMP left alone", () => allowed(write(root, file)));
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

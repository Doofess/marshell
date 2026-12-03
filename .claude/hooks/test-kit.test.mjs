// Tests for test-kit.mjs, the hook tests' shared code: its scratch repos, built in-process and from its command line,
// which marshell-reviewer runs to build a probe repo (#276).
import { test, describe, after } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { documented, git, scratchRepo } from "./test-kit.mjs";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const KIT = path.join(HERE, "test-kit.mjs");

const created = [];
after(() => {
  for (const dir of created) fs.rmSync(dir, { recursive: true, force: true });
});

/** The kit's command line, run as `node <kit> <args>`; a repo it prints is removed after the tests. */
function cli(...args) {
  const r = spawnSync(process.execPath, [KIT, ...args], { encoding: "utf8", timeout: 60000 });
  const dir = r.stdout.trim();
  if (r.status === 0 && path.isAbsolute(dir)) created.push(dir);
  return { status: r.status, dir, stderr: r.stderr };
}

const inTemp = (dir) => path.relative(fs.realpathSync(os.tmpdir()), fs.realpathSync(dir)).split(path.sep)[0] !== "..";

describe("scratchRepo", () => {
  test("by default: one commit on main, with the integration branch agent-rollout at it, under the temp folder", () => {
    const dir = scratchRepo();
    created.push(dir);
    assert.ok(inTemp(dir), dir);
    assert.equal(git(dir, "branch", "--show-current"), "main");
    assert.equal(git(dir, "rev-list", "--count", "HEAD"), "1");
    assert.equal(git(dir, "rev-parse", "agent-rollout"), git(dir, "rev-parse", "HEAD"));
    assert.equal(git(dir, "status", "--porcelain"), "");
  });

  test("a branch checked out, more commits on it, and branches, tags and remote branches at its head", () => {
    const dir = scratchRepo({ branch: "t252", integration: "setup-1", commits: 3, branches: ["other"], tags: ["v1"], remoteBranches: ["feature"] });
    created.push(dir);
    assert.equal(git(dir, "branch", "--show-current"), "t252");
    assert.equal(git(dir, "rev-list", "--count", "HEAD"), "3");
    assert.equal(git(dir, "rev-list", "--count", "setup-1"), "1");
    const head = git(dir, "rev-parse", "HEAD");
    for (const ref of ["other", "refs/tags/v1", "refs/remotes/origin/feature"]) assert.equal(git(dir, "rev-parse", ref), head, ref);
  });

  test("conflict: stopped mid-merge of the integration branch, a.txt in conflict and b.txt edited", () => {
    const dir = scratchRepo({ branch: "t252", conflict: true });
    created.push(dir);
    assert.ok(fs.existsSync(path.join(dir, ".git", "MERGE_HEAD")));
    assert.equal(git(dir, "diff", "--name-only", "--diff-filter=U"), "a.txt");
    assert.match(git(dir, "status", "--porcelain"), /^ M b\.txt$/m);
  });

  test("a conflict needs a branch other than the integration branch", () =>
    assert.throws(() => scratchRepo({ conflict: true, branch: "agent-rollout" }), /conflict/));
});

describe("the command line", () => {
  test("repo prints the path of a scratch repo built from its options", () => {
    const r = cli("repo", "--branch", "t252", "--commits", "2", "--branches", "a,b", "--tags", "v1", "--remote-branches", "feature");
    assert.equal(r.status, 0, r.stderr);
    assert.ok(inTemp(r.dir), r.dir);
    assert.equal(git(r.dir, "branch", "--show-current"), "t252");
    assert.equal(git(r.dir, "rev-list", "--count", "HEAD"), "2");
    for (const ref of ["a", "b", "refs/tags/v1", "refs/remotes/origin/feature"]) assert.equal(git(r.dir, "rev-parse", ref), git(r.dir, "rev-parse", "HEAD"));
  });

  test("repo --conflict stops mid-merge", () => {
    const r = cli("repo", "--branch", "t252", "--conflict");
    assert.equal(r.status, 0, r.stderr);
    assert.ok(fs.existsSync(path.join(r.dir, ".git", "MERGE_HEAD")));
  });

  test("each kit command marshell-reviewer.md names builds a repo", () => {
    const commands = documented(".claude/agents/marshell-reviewer.md", "Probe repos", {}, ["node"]).filter((c) => c.includes("test-kit.mjs repo"));
    assert.ok(commands.length > 0);
    for (const command of commands) {
      const [node, script, ...args] = command.split(/\s+/);
      assert.equal(node, "node");
      assert.equal(script, ".claude/hooks/test-kit.mjs");
      const r = cli(...args);
      assert.equal(r.status, 0, r.stderr);
      assert.equal(git(r.dir, "rev-parse", "--is-inside-work-tree"), "true");
    }
  });

  test("--help prints the usage and builds nothing", () => {
    const r = spawnSync(process.execPath, [KIT, "--help"], { encoding: "utf8" });
    assert.equal(r.status, 0, r.stderr);
    assert.match(r.stdout, /^Usage: node \.claude\/hooks\/test-kit\.mjs repo/);
  });

  for (const args of [[], ["nosuch"], ["repo", "--nosuch"], ["repo", "--commits", "0"], ["repo", "--branch"]]) {
    test(`\`${["node test-kit.mjs", ...args].join(" ")}\` fails with its usage and builds nothing`, () => {
      const r = cli(...args);
      assert.equal(r.status, 2);
      assert.equal(r.dir, "");
      assert.match(r.stderr, /Usage: node \.claude\/hooks\/test-kit\.mjs repo/);
    });
  }
});

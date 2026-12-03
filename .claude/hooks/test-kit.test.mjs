// Tests for test-kit.mjs, the hook tests' shared code: its scratch repos, built in-process and from its command line,
// which marshell-reviewer runs to build a probe repo (#276), and its bash parse check (#276 item 4).
import { test, describe, after } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { bashParseCheck, documented, git, hookShell, scratchRepo } from "./test-kit.mjs";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const KIT = path.join(HERE, "test-kit.mjs");

const created = [];
after(() => {
  for (const dir of created) fs.rmSync(dir, { recursive: true, force: true });
});

/**
 * The kit's command line, run as `node <kit> <args>`; a repo it prints is removed after the tests. GIT_EDITOR=false
 * turns an editor the kit's git would open into a failure, where it would hang a reviewer's call.
 */
function cli(...args) {
  const env = args[0] && typeof args[0] === "object" ? args.shift() : {};
  const r = spawnSync(process.execPath, [KIT, ...args], { encoding: "utf8", timeout: 60000, env: { ...process.env, GIT_EDITOR: "false", ...env } });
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

  // A name that starts with `-` reaches git as an option: `git branch --edit-description` opens an editor (PR #279's review).
  const badNames = [
    ["repo", "--integration", "--edit-description"],
    ["repo", "--branch", "-x"],
    ["repo", "--branches", "a,--edit-description"],
    ["repo", "--tags", "--sort"],
    ["repo", "--remote-branches", "-x"],
    ["repo", "--branches", "a..b"],
  ];
  for (const args of [[], ["nosuch"], ["repo", "--nosuch"], ["repo", "--commits", "0"], ["repo", "--branch"], ...badNames]) {
    test(`\`${["node test-kit.mjs", ...args].join(" ")}\` fails with its usage and builds nothing`, () => {
      const r = cli(...args);
      assert.equal(r.status, 2);
      assert.equal(r.dir, "");
      assert.match(r.stderr, /Usage: node \.claude\/hooks\/test-kit\.mjs repo/);
    });
  }

  // The PC's global git config doesn't reach the kit's git (PR #279's review). A scratch GIT_CONFIG_GLOBAL stands in for it.
  /** A scratch global git config holding `text`, as an env for cli(). */
  function globalConfig(text) {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "test-kit-global-"));
    created.push(dir);
    fs.writeFileSync(path.join(dir, "gitconfig"), text);
    return { dir, env: { GIT_CONFIG_GLOBAL: path.join(dir, "gitconfig") } };
  }

  test("a global tag.gpgSign makes no signed tag", () => {
    const { env } = globalConfig("[tag]\n\tgpgSign = true\n");
    const r = cli(env, "repo", "--tags", "v1");
    assert.equal(r.status, 0, r.stderr);
    assert.equal(git(r.dir, "cat-file", "-t", "v1"), "commit");
  });

  test("a global core.hooksPath runs no hook", () => {
    const { dir, env } = globalConfig("");
    fs.mkdirSync(path.join(dir, "hooks"));
    fs.writeFileSync(path.join(dir, "hooks", "pre-commit"), "#!/bin/sh\nexit 1\n", { mode: 0o755 });
    fs.writeFileSync(env.GIT_CONFIG_GLOBAL, `[core]\n\thooksPath = ${path.join(dir, "hooks").replace(/\\/g, "/")}\n`);
    const r = cli(env, "repo");
    assert.equal(r.status, 0, r.stderr);
  });
});

describe("bashParseCheck", () => {
  const noBash = process.platform === "win32" && !hookShellOrNull();

  test("a command bash can't parse fails with bash's message, as 76ea0e12's honest cases do", { skip: noBash }, async () => {
    const r = await bashParseCheck([
      "echo \"${x:-it's}\"; cat <<EOF\nhello\nEOF",
      "echo \"${x:-${y:-it's}}\"; cat <<EOF\nhello\nEOF",
      "echo \"it's\"; cat <<EOF\nhello\nEOF",
    ]);
    assert.equal(r.failures.length, 2, r.failures.join("\n"));
    for (const f of r.failures) assert.match(f, /^"echo \\"\$\{.*: bash -n: .*unexpected EOF/);
  });

  // Git Bash's runtime rewrites an argument node didn't quote (no space, tab or `"`): it strips quotes and cuts at a
  // newline, so a command passed as an argument could reach bash parseable (PR #279's review).
  test("bash reads each command as written: a quote in a word with no space, or after a newline, still opens", { skip: noBash }, async () => {
    const r = await bashParseCheck(["echo'unclosed", "x\n'", "echo'closed'"]);
    assert.deepEqual(
      r.failures.map((f) => f.split(": bash -n: ")[0]),
      ['"echo\'unclosed"', '"x\\n\'"'],
    );
    for (const f of r.failures) assert.match(f, /unexpected EOF/);
  });

  test("it runs nothing: no command, substitution or BASH_ENV writes its marker", { skip: noBash }, async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "bash-parse-marker-"));
    created.push(dir);
    const at = dir.replace(/\\/g, "/");
    fs.writeFileSync(path.join(dir, "env.sh"), `touch '${at}/MARKER_env'\n`);
    const saved = process.env.BASH_ENV;
    process.env.BASH_ENV = `${at}/env.sh`;
    try {
      const r = await bashParseCheck([
        `touch '${at}/MARKER'; echo $(touch '${at}/MARKER2')`,
        `echo \`touch '${at}/MARKER3'\` <(touch '${at}/MARKER4')`,
        `bash -c "touch '${at}/MARKER5'"; cat <<EOF\n$(touch '${at}/MARKER6')\nEOF`,
      ]);
      assert.deepEqual(r.failures, []);
    } finally {
      if (saved === undefined) delete process.env.BASH_ENV;
      else process.env.BASH_ENV = saved;
    }
    assert.deepEqual(fs.readdirSync(dir).filter((f) => f.startsWith("MARKER")), []);
  });

  test("with no Git Bash it skips, with a reason", { skip: process.platform !== "win32" }, async () => {
    const saved = process.env.CLAUDE_CODE_GIT_BASH_PATH;
    process.env.CLAUDE_CODE_GIT_BASH_PATH = path.join(os.tmpdir(), "no-such-bash", "bash.exe");
    try {
      const r = await bashParseCheck(["git status"]);
      assert.match(r.skipped, /no Git Bash/);
    } finally {
      if (saved === undefined) delete process.env.CLAUDE_CODE_GIT_BASH_PATH;
      else process.env.CLAUDE_CODE_GIT_BASH_PATH = saved;
    }
  });
});

/** Git Bash's path, or null when there is none. */
function hookShellOrNull() {
  try {
    return hookShell();
  } catch {
    return null;
  }
}

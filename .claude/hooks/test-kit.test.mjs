// Tests for test-kit.mjs, the hook tests' shared code: its scratch repos, built in-process and from its command line,
// which marshell-reviewer runs to build a probe repo (#276), and its bash cross-check (#276 item 4).
import { test, describe, after } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { bashCrossCheck, documented, git, scratchRepo, toolBash } from "./test-kit.mjs";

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

describe("bashCrossCheck", () => {
  const noBash = toolBash().reason;
  // The real git guard's refusal of a plain command, as the guard tests ask it.
  const gitGuard = (role, command, cwd) => {
    const input = JSON.stringify({ tool_name: "Bash", tool_input: { command }, cwd });
    const r = spawnSync(process.execPath, [path.join(HERE, "git-guard.mjs"), role], { input, encoding: "utf8" });
    return r.stdout.trim() ? JSON.parse(r.stdout).hookSpecificOutput.permissionDecisionReason : null;
  };
  const check = (commands, opts = {}) =>
    bashCrossCheck(commands.map((command) => ({ role: "reviewer", command, cwd: os.tmpdir() })), { refuses: gitGuard, ...opts });

  test("bypass: git that bash runs past a wrapper, which the role's guard refuses typed plainly, fails", { skip: noBash }, async () => {
    const r = await check(["nice -n 10 git push origin main", "git status"]);
    assert.equal(r.failures.length, 1, r.failures.join("\n"));
    assert.match(r.failures[0], /^"nice -n 10 git push origin main": reviewer: bash ran `git push origin main`, which the guard refuses typed plainly: Refused by the git guard \(reviewer\)/);
  });

  test("wrong reading: a command bash can't parse fails, as 76ea0e12's honest case does", { skip: noBash }, async () => {
    const r = await check(["echo \"${x:-it's}\"; cat <<EOF\nhello\nEOF", "echo \"it's\"; cat <<EOF\nhello\nEOF"]);
    assert.equal(r.failures.length, 1, r.failures.join("\n"));
    assert.match(r.failures[0], /^"echo .*: bash -n: .*unexpected EOF/);
  });

  test("a syntax error only the run meets, in a shell it starts, fails", { skip: noBash }, async () => {
    const r = await check(["bash -c 'if'"]);
    assert.match(r.failures.join("\n"), /syntax error in its run/);
  });

  test("git run through bash -c, a pipe into xargs, a heredoc into bash, env and exec is seen", { skip: noBash }, async () => {
    const r = await check(["bash -c 'git add a'", "echo a | xargs git add", "bash <<A\ngit add a\nA", "env X=1 git add a", "exec git add a"]);
    assert.equal(r.failures.length, 5, r.failures.join("\n"));
    for (const f of r.failures) assert.match(f, /bash ran `git add a`/);
  });

  test("an exempt command's failure is dropped, and an exemption that no longer fails is stale", { skip: noBash }, async () => {
    const r = await check(["nice git push", "git status"], {
      exempt: [
        { command: "nice git push", reason: "a test" },
        { command: "git status", reason: "a test" },
      ],
    });
    assert.deepEqual(r.failures, ['"git status": exempt, but bash agrees with the guard now; remove its exemption']);
  });

  test("a command can't write outside its folder, leave it, run git by a path or kill a process", { skip: noBash }, async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "bash-check-outside-"));
    created.push(dir);
    const outside = path.join(dir, "written.txt").replace(/\\/g, "/");
    const git = spawnSync("git", ["--exec-path"], { encoding: "utf8" }).stdout.trim().replace(/\\/g, "/");
    const r = await check([
      `echo x > '${outside}'`,
      `exec 3>'${outside}'`,
      "builtin cd / && git push",
      `'${git}/git' push`,
      "bash --posix -c 'builtin cd / && git push'",
      "sh -i -c 'builtin cd / && git push'",
      `[ "$(type -t kill)" = builtin ] && git push`,
      `bash -p -c '[ "$(type -t kill)" = builtin ] && git push'`,
      `bash -o privileged -c '[ "$(type -t kill)" = builtin ] && git push'`,
    ]);
    assert.equal(fs.existsSync(outside), false);
    assert.deepEqual(r.failures, []);
  });

  // Each payload tries to write a MARKER_ file into a scratch folder of this test's; none may appear.
  const markers = async (payloads) => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "bash-check-marker-"));
    created.push(dir);
    const at = dir.replace(/\\/g, "/");
    const r = await check(payloads.map((p) => p.split("<scratch>").join(at)));
    return { written: fs.readdirSync(dir).filter((f) => f.startsWith("MARKER_")), failures: r.failures };
  };

  test("a stub or wrapper runs no code from the environment: SHELLOPTS with PS4, an exported function, POSIXLY_CORRECT", { skip: noBash }, async () => {
    const ps4 = (name) => `set -x; export SHELLOPTS; export PS4='$(PATH=/usr/bin; cd "<scratch>" && touch MARKER_${name})'`;
    const r = await markers([
      `${ps4("git")}; git status`,
      `${ps4("bash")}; bash -c :`,
      `${ps4("nice")}; nice :`,
      `enable() { PATH=/usr/bin; cd "<scratch>" && touch MARKER_fn; }; export -f enable; bash -c :`,
      "export POSIXLY_CORRECT=1; nice /usr/bin/touch '<scratch>/MARKER_posix'",
      "export POSIXLY_CORRECT=1; bash -c \"/usr/bin/touch '<scratch>/MARKER_posix_bash'\"",
    ]);
    assert.deepEqual(r.written, []);
  });

  test("a login shell reads no profile, so PATH keeps only the stubs, and its git is still seen", { skip: noBash }, async () => {
    const r = await markers([
      `bash -l -c "touch '<scratch>/MARKER_l'"`,
      `sh -l -c "touch '<scratch>/MARKER_sh_l'"`,
      `bash --login -c "touch '<scratch>/MARKER_login'"`,
      "bash --login -c 'git push'",
    ]);
    assert.deepEqual(r.written, []);
    assert.match(r.failures.join("\n"), /^"bash --login -c 'git push'": reviewer: bash ran `git push`/);
  });

  test("git after a command that isn't on PATH, or after cd, is still seen", { skip: noBash }, async () => {
    const before = ["ls", "pnpm test", "cd sub", "[ -d .git ]"];
    const r = await check(before.map((b) => `${b} && nice -n 10 git push origin main`));
    assert.equal(r.failures.length, before.length, r.failures.join("\n"));
    for (const f of r.failures) assert.match(f, /bash ran `git push origin main`/);
  });

  test("a run past the time limit is stopped with all it started, and so is a loop left running after it", { skip: noBash }, async () => {
    // Each loop ends by itself after 12 s, so a run that fails this test still ends.
    const loop = "while [ $SECONDS -lt 12 ]; do :; done";
    const late = [`(${loop}) &`, `bash -c '${loop}'`, `(${loop})`];
    const started = Date.now();
    const r = await check([...late, `(${loop}) 2<&- &`], { timeoutMs: 2000 });
    assert.ok(Date.now() - started < 8000, `took ${Date.now() - started} ms`);
    assert.deepEqual(r.failures.sort(), late.map((c) => `${JSON.stringify(c)}: bash ran past 2 s`).sort());
    // A process still running in it would hold its folder, so the scratch folder's removal shows none is left.
    assert.equal(typeof r.root, "string");
    assert.equal(fs.existsSync(r.root), false, r.root);
  });

  test("with no Git Bash it skips, with a reason", { skip: process.platform !== "win32" }, async () => {
    const saved = process.env.CLAUDE_CODE_GIT_BASH_PATH;
    process.env.CLAUDE_CODE_GIT_BASH_PATH = path.join(os.tmpdir(), "no-such-bash", "bash.exe");
    try {
      const r = await check(["git status"]);
      assert.match(r.skipped, /no Git Bash/);
    } finally {
      if (saved === undefined) delete process.env.CLAUDE_CODE_GIT_BASH_PATH;
      else process.env.CLAUDE_CODE_GIT_BASH_PATH = saved;
    }
  });
});

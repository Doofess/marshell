// Tests for the role git guard (git-guard.mjs). Each case runs the hook as a child process, with the role as its
// argument and the PreToolUse JSON on stdin, as Claude Code runs it.
import { test, describe, after } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const HOOK = path.join(HERE, "git-guard.mjs");

function runRaw(args, stdin) {
  const r = spawnSync(process.execPath, [HOOK, ...args], { input: stdin, encoding: "utf8", timeout: 60000 });
  return { status: r.status, stdout: r.stdout ?? "", stderr: r.stderr ?? "" };
}

function guard(role, command, { tool = "Bash", cwd = os.tmpdir() } = {}) {
  return runRaw([role], JSON.stringify({ tool_name: tool, tool_input: { command }, cwd }));
}

/** The decision the hook printed, or null for none. */
function decisionOf(r) {
  assert.equal(r.status, 0, r.stderr);
  if (!r.stdout.trim()) return null;
  return JSON.parse(r.stdout).hookSpecificOutput;
}

function refused(r, role, fragment) {
  const d = decisionOf(r);
  assert.ok(d, "expected a refusal, got none");
  assert.equal(d.permissionDecision, "deny");
  assert.ok(d.permissionDecisionReason.startsWith(`Refused by the git guard (${role}): `), d.permissionDecisionReason);
  assert.ok(/ Why: \S/.test(d.permissionDecisionReason), d.permissionDecisionReason);
  if (fragment) assert.ok(d.permissionDecisionReason.includes(fragment), d.permissionDecisionReason);
}

function allowed(r) {
  assert.equal(decisionOf(r), null);
}

const ps = (role, command, opts = {}) => guard(role, command, { ...opts, tool: "PowerShell" });

// ---- scratch repos -----------------------------------------------------------------------------------------------
const created = [];
after(() => {
  for (const dir of created) fs.rmSync(dir, { recursive: true, force: true });
});

function sh(cwd, ...args) {
  const r = spawnSync("git", ["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", ...args], {
    cwd,
    encoding: "utf8",
  });
  assert.equal(r.status, 0, r.stderr);
  return r.stdout.trim();
}

/** A repo with one commit on main and an integration branch `agent-rollout` at the same commit, checked out on `branch`. */
function repo(branch = "main") {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "git-guard-"));
  created.push(dir);
  sh(dir, "init", "-q", "-b", "main");
  fs.writeFileSync(path.join(dir, "a.txt"), "one\n");
  sh(dir, "add", "a.txt");
  sh(dir, "commit", "-q", "-m", "first");
  sh(dir, "branch", "agent-rollout");
  if (branch !== "main") sh(dir, "switch", "-q", "-c", branch);
  return dir;
}

// ---- every role --------------------------------------------------------------------------------------------------

describe("fail closed", () => {
  const NO_INPUT = "The git guard could not read its input, so it refuses rather than let a git command run unchecked.";
  const deniedWith = (r, reason) => {
    const d = decisionOf(r);
    assert.equal(d?.permissionDecision, "deny");
    assert.equal(d.permissionDecisionReason, reason);
  };
  test("empty stdin is refused", () => deniedWith(runRaw(["builder"], ""), NO_INPUT));
  test("stdin that isn't JSON is refused", () => deniedWith(runRaw(["reviewer"], "{not json"), NO_INPUT));
  test("a shell call with no command string is refused", () =>
    deniedWith(runRaw(["merger"], JSON.stringify({ tool_name: "Bash", tool_input: {} })), NO_INPUT));
  test("no role is refused, with a reason", () => {
    const d = decisionOf(runRaw([], JSON.stringify({ tool_name: "Bash", tool_input: { command: "git status" } })));
    assert.equal(d.permissionDecision, "deny");
    assert.match(d.permissionDecisionReason, /no known role .*fix the hook's argument/);
  });
  test("an unknown role is refused", () => assert.equal(decisionOf(guard("pusher", "git status")).permissionDecision, "deny"));
  test("a tool other than the shell is left alone", () =>
    allowed(runRaw(["reviewer"], JSON.stringify({ tool_name: "Edit", tool_input: { file_path: "x" } }))));
  test("an empty command is left alone", () => allowed(guard("reviewer", "  ")));
  test("a command with no git is left alone", () => allowed(guard("reviewer", "pnpm test:claude")));
});

describe("every role: aliases and unknown subcommands", () => {
  for (const role of ["builder", "merger", "scout", "reviewer"]) {
    test(`${role}: git -c alias.p=push p`, () => refused(guard(role, "git -c alias.p=push p origin x"), role, "alias"));
    test(`${role}: PowerShell git config alias.p push`, () => refused(ps(role, "git config alias.p push"), role, "alias"));
    test(`${role}: an alias git doesn't have`, () => refused(guard(role, "git p origin x"), role, "git p"));
    test(`${role}: xargs git with no subcommand`, () => refused(guard(role, "echo push | xargs git"), role, "run time"));
  }
  test("a -c option that is no alias is read past", () => refused(guard("builder", "git -c core.quotepath=false push"), "builder", "a push"));
  test("reading an alias is fine", () => allowed(guard("reviewer", "git config --get alias.p")));
});

// ---- builder -----------------------------------------------------------------------------------------------------

describe("builder: refused", () => {
  const cases = [
    ["git push", "a push"],
    ["git push origin my-branch", "a push"],
    ["git -C ../other push", "a push"],
    ['"C:/Program Files/Git/cmd/git.exe" push', "a push"],
    ["git send-pack origin x", "a push"],
    ["git subtree push -P docs origin x", "a push"],
    ["git lfs push origin x", "a push"],
    ["git status && git push", "a push"],
    ["git add . ; git commit -m x || git push", "a push"],
    ['bash -c "git push"', "a push"],
    ["sh -lc 'git status; git push'", "a push"],
    ['cmd /c "git push"', "a push"],
    ["echo $(git push)", "a push"],
    ["git checkout .", "git checkout"],
    ["git checkout -- src/a.ts", "git checkout"],
    ["git checkout main", "git checkout"],
    ["git checkout -f -b x", "git checkout"],
    ["git checkout -B x agent-rollout", "git checkout"],
    ["git -C ../other checkout -- .", "git checkout"],
    ["git restore src/a.ts", "git restore"],
    ["git restore --staged --worktree src/a.ts", "git restore"],
    ["git restore -SW src/a.ts", "git restore"],
    ["git stash", "git stash"],
    ['git stash push -u -m "tag"', "git stash"],
    ["git stash pop", "git stash"],
    ["git stash drop", "git stash"],
    ["git clean -fd", "git clean"],
    ["git -c core.x=y clean -fdx", "git clean"],
    ["git switch -f main", "forced git switch"],
    ["git switch --discard-changes main", "forced git switch"],
    ["git switch -C x", "forced git switch"],
    ["git checkout-index -a -f", "checkout-index"],
    ["git read-tree -u --reset HEAD", "read-tree"],
    ["git diff --name-only | xargs git checkout", "git checkout"],
    ["find . -name '*.ts' -exec git checkout {} ;", "git checkout"],
    ['echo "git push" | bash', "stdin"],
  ];
  for (const [command, fragment] of cases) test(`Bash: ${command}`, () => refused(guard("builder", command), "builder", fragment));
  const psCases = [
    ["git push", "a push"],
    ["& git push origin x", "a push"],
    ["& 'C:\\Program Files\\Git\\cmd\\git.exe' push", "a push"],
    ["pwsh -c 'git push'", "a push"],
    ['powershell -NoProfile -Command "git push"', "a push"],
    ["iex 'git push'", "a push"],
    ["Invoke-Expression 'git checkout .'", "git checkout"],
    ["Start-Process git -ArgumentList 'push origin x'", "a push"],
    ["Start-Process -FilePath git -ArgumentList push,origin", "a push"],
    ["git status; git restore .", "git restore"],
    ["try { git stash } catch {}", "git stash"],
    ["git -C ..\\other reset --hard origin/main", "git reset --hard"],
    ["Get-ChildItem | ForEach-Object { git checkout -- $_ }", "git checkout"],
  ];
  for (const [command, fragment] of psCases) test(`PowerShell: ${command}`, () => refused(ps("builder", command), "builder", fragment));
});

describe("builder: allowed", () => {
  const cases = [
    "git status",
    "git diff --stat agent-rollout...HEAD",
    "git log --oneline -5",
    "git add .claude/hooks/git-guard.mjs",
    'git commit -m "fix(x): mention git push and git checkout . in text"',
    "git merge --ff-only agent-rollout",
    "git merge agent-rollout",
    "git switch -c fix-x",
    "git switch my-branch",
    "git checkout -b fix-x",
    "git checkout -b fix-x agent-rollout",
    "git branch fix-y",
    "git restore --staged src/a.ts",
    "git reset",
    "git reset HEAD~1",
    "git reset --soft HEAD~1",
    "git stash list",
    "git clean -n",
    "git -C ../x status",
    "git -c core.quotepath=false diff",
    'echo "git push" >> notes.txt',
    "git fetch origin",
    "git rebase agent-rollout",
  ];
  for (const command of cases) test(`Bash: ${command}`, () => allowed(guard("builder", command)));
  for (const command of ["git status; git add -A; git commit -m 'x'", "& git merge agent-rollout", "git switch -c fix-x"]) {
    test(`PowerShell: ${command}`, () => allowed(ps("builder", command)));
  }
});

describe("builder: reset --hard only where it discards nothing", () => {
  test("a fresh worktree resets onto the integration branch", () => {
    const dir = repo("t252");
    allowed(guard("builder", "git reset --hard agent-rollout", { cwd: dir }));
    allowed(ps("builder", "git reset --hard agent-rollout", { cwd: dir }));
    allowed(guard("builder", `git -C "${dir}" reset --hard agent-rollout`));
    allowed(guard("builder", `cd "${dir}" && git reset --hard agent-rollout`));
  });
  test("an integration branch that moved ahead is still fine", () => {
    const dir = repo("t252");
    sh(dir, "switch", "-q", "agent-rollout");
    fs.writeFileSync(path.join(dir, "b.txt"), "two\n");
    sh(dir, "add", "b.txt");
    sh(dir, "commit", "-q", "-m", "second");
    sh(dir, "switch", "-q", "t252");
    allowed(guard("builder", "git reset --hard agent-rollout", { cwd: dir }));
  });
  test("uncommitted changes are refused", () => {
    const dir = repo("t252");
    fs.writeFileSync(path.join(dir, "a.txt"), "changed\n");
    refused(guard("builder", "git reset --hard agent-rollout", { cwd: dir }), "builder", "git reset --hard");
  });
  test("an untracked file is refused", () => {
    const dir = repo("t252");
    fs.writeFileSync(path.join(dir, "new.txt"), "x\n");
    refused(ps("builder", "git reset --hard agent-rollout", { cwd: dir }), "builder", "git reset --hard");
  });
  test("a commit not on the target is refused", () => {
    const dir = repo("t252");
    fs.writeFileSync(path.join(dir, "b.txt"), "two\n");
    sh(dir, "add", "b.txt");
    sh(dir, "commit", "-q", "-m", "mine");
    refused(guard("builder", "git reset --hard agent-rollout", { cwd: dir }), "builder", "git reset --hard");
  });
  test("a folder from a variable is refused", () => {
    const dir = repo("t252");
    refused(guard("builder", "cd $D && git reset --hard agent-rollout", { cwd: dir }), "builder", "git reset --hard");
  });
  test("--merge and --keep count as discards too", () => {
    const dir = repo("t252");
    fs.writeFileSync(path.join(dir, "a.txt"), "changed\n");
    refused(guard("builder", "git reset --keep agent-rollout", { cwd: dir }), "builder", "git reset --hard");
    refused(guard("builder", "git reset --merge HEAD", { cwd: dir }), "builder", "git reset --hard");
  });
});

// ---- merger ------------------------------------------------------------------------------------------------------

describe("merger", () => {
  test("merging a builder's branch into the integration branch", () => {
    const dir = repo("agent-rollout-x");
    allowed(guard("merger", "git merge --no-ff t252", { cwd: dir }));
    allowed(ps("merger", "git merge t252; git commit --no-edit", { cwd: dir }));
    allowed(guard("merger", `git -C "${dir}" merge t252`));
  });
  test("pushing the integration branch", () => {
    allowed(guard("merger", "git push origin agent-rollout"));
    allowed(ps("merger", "git push -u origin agent-rollout"));
  });
  test("a commit, merge or reset where main is checked out", () => {
    const dir = repo("main");
    refused(guard("merger", "git commit -m x", { cwd: dir }), "merger", "on main");
    refused(guard("merger", "git merge agent-rollout", { cwd: dir }), "merger", "on main");
    refused(ps("merger", "git merge agent-rollout", { cwd: dir }), "merger", "on main");
    refused(guard("merger", `git -C "${dir}" merge agent-rollout`), "merger", "on main");
    refused(guard("merger", `cd "${dir}" && git pull origin`), "merger", "on main");
    refused(ps("merger", `Set-Location '${dir}'; git cherry-pick abc`), "merger", "on main");
    refused(guard("merger", "git -c core.x=y commit -m x", { cwd: dir }), "merger", "on main");
  });
  test("a history change where the branch can't be told", () => {
    refused(guard("merger", "cd $REPO && git commit -m x"), "merger", "can't tell the branch");
    refused(guard("merger", "git --git-dir=../x/.git commit -m x"), "merger", "can't tell the branch");
    refused(guard("merger", "git switch agent-rollout && git merge t252"), "merger", "can't tell the branch");
  });
  const refusedCases = [
    ["git checkout main", "moving to main"],
    ["git switch main", "moving to main"],
    ["git switch -c main", "moving to main"],
    ["git checkout -", "previous branch"],
    ["git switch $B", "variable"],
    ["git branch -f main HEAD", "main's ref"],
    ["git update-ref refs/heads/main HEAD", "main's ref"],
    ["git fetch origin agent-rollout:main", "fetching into main"],
    ["git rebase agent-rollout main", "moving to main"],
    ["git push origin main", "a push of main"],
    ["git push origin HEAD:main", "a push of main"],
    ["git push --force origin agent-rollout", "a forced push"],
    ["git push -f origin agent-rollout", "a forced push"],
    ["git push --force-with-lease origin agent-rollout", "a forced push"],
    ["git push origin +agent-rollout", "a forced push"],
    ["git push origin :agent-rollout", "deleting a remote branch"],
    ["git push --all origin", "every branch"],
    ["git push", "push only with"],
    ["git -C ../x push origin main", "a push of main"],
    ["bash -c 'git push --force origin agent-rollout'", "a forced push"],
    ["git send-pack origin agent-rollout", "push only with"],
  ];
  for (const [command, fragment] of refusedCases) {
    test(`Bash: ${command}`, () => refused(guard("merger", command), "merger", fragment));
    test(`PowerShell: ${command}`, () => refused(ps("merger", command), "merger", fragment));
  }
  test("restoring a file from main is no move to main", () => allowed(guard("merger", "git checkout main -- docs/PLAN.md")));
  test("reads and fetches pass", () => allowed(guard("merger", "git fetch origin && git log --oneline -3 && git status")));
});

// ---- scout -------------------------------------------------------------------------------------------------------

describe("scout", () => {
  test("pushes a research-* branch", () => {
    allowed(guard("scout", "git push -u origin research-webview2"));
    allowed(ps("scout", "git add docs/research/x.md; git commit -m 'docs(research): x'; git push origin research-webview2"));
  });
  const refusedCases = [
    ["git push origin agent-rollout", "research-*"],
    ["git push origin main", "a push of main"],
    ["git push", "push only with"],
    ["git push --force origin research-x", "a forced push"],
    ["git push origin research-x:main", "a push of main"],
    ["git -C ../x push origin fix-y", "research-*"],
    ["git checkout -- .", "git checkout"],
    ["git restore docs/PLAN.md", "git restore"],
    ["git stash", "git stash"],
    ["git clean -fdx", "git clean"],
    ["git reset --hard origin/main", "git reset --hard"],
    ["pwsh -c 'git push origin main'", "a push of main"],
  ];
  for (const [command, fragment] of refusedCases) {
    test(`Bash: ${command}`, () => refused(guard("scout", command), "scout", fragment));
    test(`PowerShell: ${command}`, () => refused(ps("scout", command), "scout", fragment));
  }
});

// ---- reviewer ----------------------------------------------------------------------------------------------------

describe("reviewer", () => {
  const reads = [
    "git status",
    "git diff agent-rollout...HEAD",
    "git log --oneline -10 && git show HEAD --stat",
    "git -C ../x blame src/a.ts",
    "git branch -a",
    "git branch --show-current",
    "git tag -l",
    "git stash list",
    "git worktree list",
    "git remote -v",
    "git config --get user.name",
    "git rev-parse HEAD | git ls-files",
  ];
  for (const command of reads) {
    test(`Bash: ${command}`, () => allowed(guard("reviewer", command)));
    test(`PowerShell: ${command}`, () => allowed(ps("reviewer", command)));
  }
  const writes = [
    "git commit -m x",
    "git add .",
    "git merge x",
    "git push origin x",
    "git fetch origin",
    "git checkout -b x",
    "git switch x",
    "git branch x",
    "git branch -D x",
    "git tag v1",
    "git stash",
    "git reset --soft HEAD~1",
    "git restore --staged a",
    "git config user.name x",
    "git worktree add ../x",
    "git status && git commit -m x",
    "git -C ../x -c core.x=y commit -m x",
    "bash -c 'git commit -m x'",
  ];
  for (const command of writes) {
    test(`Bash: ${command}`, () => refused(guard("reviewer", command), "reviewer", "changes state"));
    test(`PowerShell: ${command}`, () => refused(ps("reviewer", command), "reviewer", "changes state"));
  }
});

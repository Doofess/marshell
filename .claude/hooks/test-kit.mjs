// The hook tests' shared code, imported by the *.test.mjs files beside it, and a command line over its scratch repos
// for marshell-reviewer's probes (#276). Test code only: no hook imports it. A helper that more than one hook test
// needs goes here.
//
//   node .claude/hooks/test-kit.mjs repo [options]    builds a scratch repo under the temp folder and prints its path
//   node .claude/hooks/test-kit.mjs --help            lists the options
//
// Why marshell-reviewer builds probe repos only with this: its git guard refuses every git command that changes state,
// in a scratch repo too (the owner's ruling on #276), so the kit's git runs here, out of the guard's sight, and the
// reviewer's own command holds no git text.
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(HERE, "..", "..");

// ---- scratch repos -----------------------------------------------------------------------------------------------

const IDENTITY = ["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false"];
// Why: a GIT_DIR, GIT_WORK_TREE or GIT_INDEX_FILE from the caller's environment would aim these calls at another repo,
// and the PC's global and system config (tag.gpgSign, core.hooksPath, ones not yet thought of) would reach a scratch
// repo, where a signed tag or a hook can wait on an editor or a key and hang the call. So the kit's git reads neither:
// an empty global config, rather than one `-c` per known setting. Git for Windows reads `/dev/null` too (not `nul`).
const GIT_ENV = {
  ...Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^GIT_(DIR|WORK_TREE|INDEX_FILE|CONFIG\w*)$/i.test(k))),
  GIT_CONFIG_GLOBAL: "/dev/null",
  GIT_CONFIG_NOSYSTEM: "1",
};
// Why: a call that still waits on something is ended, rather than hanging the reviewer's shell call or a test.
const GIT_TIMEOUT = 60000;

/** Runs git in `cwd` with a test identity; returns its trimmed stdout, and throws when it fails. */
export function git(cwd, ...args) {
  const r = spawnSync("git", [...IDENTITY, ...args], { cwd, encoding: "utf8", env: GIT_ENV, windowsHide: true, timeout: GIT_TIMEOUT });
  if (r.status !== 0) throw new Error(`git ${args.join(" ")} failed in ${cwd}: ${(r.stderr || r.error?.message || "").trim()}`);
  return r.stdout.trim();
}

/**
 * Throws unless each name a repo is built with is a ref name git reads as a name: one that starts with `-` reaches git
 * as an option (`git branch --edit-description` opens an editor; PR #279's review).
 */
function checkNames({ branch = "main", integration = "agent-rollout", branches = [], tags = [], remoteBranches = [] }) {
  const named = [
    ...[branch, integration, ...branches].map((name) => ["refs/heads", name]),
    ...tags.map((name) => ["refs/tags", name]),
    ...remoteBranches.map((name) => ["refs/remotes/origin", name]),
  ];
  for (const [refs, name] of named) {
    const ok = typeof name === "string" && !name.startsWith("-");
    const r = ok && spawnSync("git", ["check-ref-format", `${refs}/${name}`], { env: GIT_ENV, windowsHide: true, timeout: GIT_TIMEOUT });
    if (!ok || r.status !== 0) throw new Error(`${JSON.stringify(name)} can't be a name in ${refs}`);
  }
}

/**
 * A new repo in a fresh folder under the system temp folder; returns its path. The caller removes it.
 *
 * One commit on main (a.txt), with the integration branch at it; then `branch` checked out, `commits - 1` more commits
 * on it, and `branches`, `tags` and `remoteBranches` (as refs/remotes/origin/<name>) at its head. With `conflict`, it
 * then stops mid-merge of the integration branch: a.txt in conflict, and an unrelated edit to b.txt left in the tree.
 */
export function scratchRepo({
  branch = "main",
  integration = "agent-rollout",
  commits = 1,
  branches = [],
  tags = [],
  remoteBranches = [],
  conflict = false,
  prefix = "marshell-probe-",
} = {}) {
  if (!Number.isInteger(commits) || commits < 1) throw new Error(`commits must be a whole number from 1, not ${commits}`);
  if (conflict && (branch === integration || integration === "main")) {
    throw new Error("a conflict needs a branch other than the integration branch, and an integration branch other than main");
  }
  checkNames({ branch, integration, branches, tags, remoteBranches });
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
  try {
    build(dir, { branch, integration, commits, branches, tags, remoteBranches, conflict });
  } catch (e) {
    fs.rmSync(dir, { recursive: true, force: true }); // the folder mkdtempSync just made, and nothing else
    throw e;
  }
  return dir;
}

function build(dir, { branch, integration, commits, branches, tags, remoteBranches, conflict }) {
  const write = (name, text) => fs.writeFileSync(path.join(dir, name), text);
  git(dir, "init", "-q", "-b", "main");
  write("a.txt", "one\n");
  git(dir, "add", "a.txt");
  git(dir, "commit", "-q", "-m", "first");
  if (integration !== "main") git(dir, "branch", integration);
  if (branch !== "main") git(dir, "switch", "-q", ...(branch === integration ? [] : ["-c"]), branch);
  for (let n = 2; n <= commits; n++) {
    write("a.txt", `commit ${n}\n`);
    git(dir, "commit", "-q", "-am", `commit ${n}`);
  }
  for (const name of branches) git(dir, "branch", name);
  for (const name of tags) git(dir, "tag", name);
  for (const name of remoteBranches) git(dir, "update-ref", `refs/remotes/origin/${name}`, "HEAD");
  if (conflict) {
    write("b.txt", "b\n");
    write("a.txt", "mine\n");
    git(dir, "add", "a.txt", "b.txt");
    git(dir, "commit", "-q", "-m", "mine");
    git(dir, "switch", "-q", integration);
    write("a.txt", "theirs\n");
    git(dir, "commit", "-q", "-am", "theirs");
    git(dir, "switch", "-q", branch);
    const merge = spawnSync("git", [...IDENTITY, "merge", "-q", integration], { cwd: dir, encoding: "utf8", env: GIT_ENV, windowsHide: true, timeout: GIT_TIMEOUT });
    if (merge.status !== 1) throw new Error(`the merge of ${integration} should stop on a conflict: ${merge.stderr}`);
    write("b.txt", "an unrelated edit\n");
  }
}

// ---- documented commands -----------------------------------------------------------------------------------------

/** The backticked commands that start with one of `programs` in a `## heading` section of a repo file, placeholders filled in. */
export function documented(file, heading, fill = {}, programs = ["git", "gh", "cargo", "pnpm"]) {
  const text = fs.readFileSync(path.join(ROOT, file), "utf8").replace(/\r\n/g, "\n");
  const start = text.indexOf(`\n## ${heading}\n`);
  if (start < 0) throw new Error(`${file} has no ## ${heading}`);
  const end = text.indexOf("\n## ", start + 1);
  const section = text.slice(start, end < 0 ? undefined : end);
  const pattern = new RegExp(`\`((?:${programs.join("|")}) [^\`]*)\``, "g");
  const commands = [...section.matchAll(pattern)].map((m) => m[1]);
  if (commands.length === 0) throw new Error(`no ${programs.join(", ")} commands in ${file}, ## ${heading}`);
  return commands.map((c) => Object.entries(fill).reduce((s, [from, to]) => s.split(from).join(to), c));
}

// ---- Git Bash ----------------------------------------------------------------------------------------------------

/** Git Bash's path, or null when there is none: CLAUDE_CODE_GIT_BASH_PATH, else the bash.exe beside git's install. */
function gitBashPath() {
  if (process.env.CLAUDE_CODE_GIT_BASH_PATH) return fs.existsSync(process.env.CLAUDE_CODE_GIT_BASH_PATH) ? process.env.CLAUDE_CODE_GIT_BASH_PATH : null;
  const exec = spawnSync("git", ["--exec-path"], { encoding: "utf8", windowsHide: true }).stdout?.trim(); // <Git>/mingw64/libexec/git-core
  if (!exec) return null;
  const bash = path.resolve(exec, "..", "..", "..", "bin", "bash.exe");
  return fs.existsSync(bash) ? bash : null;
}

/** The shell Claude Code runs a command hook in: Git Bash on Windows, sh elsewhere (its hooks docs, "Exec form and shell form"). */
export function hookShell() {
  if (process.platform !== "win32") return "sh";
  const bash = gitBashPath();
  if (!bash) throw new Error("no Git Bash: set CLAUDE_CODE_GIT_BASH_PATH, or install Git for Windows");
  return bash;
}

// ---- the bash parse check ----------------------------------------------------------------------------------------
//
// Parses each Bash command a guard test let through with `bash -n`, and fails each one bash can't parse (#276 item 4).
// Why: a guard test asserts only the guard's verdict, so a test can call honest a command bash can't parse, as
// 76ea0e12's `echo "${x:-it's}"; cat <<EOF` was. `-n` reads and runs nothing, and bash reads no BASH_ENV under it, so
// the commands need no sandbox. Whether bash runs git the guard missed is #265's (the owner's ruling on #276).

/** Runs each task, `workers` at a time. */
async function pool(tasks, workers) {
  let next = 0;
  const worker = async () => {
    while (next < tasks.length) await tasks[next++]();
  };
  await Promise.all(Array.from({ length: Math.min(workers, tasks.length) }, worker));
}

/**
 * `bash -n` with `command` on stdin: { status, stderr }. Why stdin: Git Bash's runtime rewrites an argument node didn't
 * quote (globs, quotes, a newline), so `-c <command>` could hand bash other text (PR #279's review).
 */
function parse(exe, command) {
  return new Promise((resolve) => {
    const child = spawn(exe, ["-n"], { cwd: os.tmpdir(), windowsHide: true, stdio: ["pipe", "ignore", "pipe"] });
    let stderr = "";
    child.stderr.on("data", (d) => (stderr += d));
    child.stdin.on("error", () => {}); // bash that quit early; its status says so
    child.on("error", (e) => (stderr += e.message));
    child.on("close", (status) => resolve({ status, stderr }));
    child.stdin.end(command);
  });
}

/**
 * Parses each of `commands` in the bash the Bash tool runs (Git Bash on Windows). Returns { skipped } with the reason
 * when there is none, else { failures, commands, ms }: a line per command bash can't parse, with bash's first line.
 */
export async function bashParseCheck(commands, { workers = 8 } = {}) {
  const exe = process.platform === "win32" ? gitBashPath() : "bash";
  if (!exe) return { skipped: "no Git Bash (neither CLAUDE_CODE_GIT_BASH_PATH nor a bash.exe beside git's install)" };
  if (spawnSync(exe, ["-n"], { input: ":", windowsHide: true }).status !== 0) return { skipped: `${exe} doesn't run` };
  const started = Date.now();
  const unique = [...new Set(commands)];
  const found = [];
  await pool(
    unique.map((command, i) => async () => {
      const r = await parse(exe, command);
      if (r.status !== 0) found[i] = `${JSON.stringify(command)}: bash -n: ${r.stderr.trim().split("\n")[0]}`;
    }),
    workers,
  );
  return { failures: found.filter(Boolean), commands: unique.length, ms: Date.now() - started };
}

// ---- the command line --------------------------------------------------------------------------------------------

const USAGE = `Usage: node .claude/hooks/test-kit.mjs repo [options]
Builds a scratch git repo under the temp folder and prints its path.
It has one commit on main (a.txt), and the integration branch at that commit.
  --branch <name>            the branch checked out (default main)
  --integration <name>       the integration branch's name (default agent-rollout)
  --commits <n>              commits on the checked-out branch, the first one included (default 1)
  --branches <a,b>           more branches at its head
  --tags <a,b>               tags at its head
  --remote-branches <a,b>    remote branches at its head, as origin/<name>
  --conflict                 then stop mid-merge of the integration branch: a.txt in conflict, b.txt edited`;

const VALUED = { "--branch": "branch", "--integration": "integration", "--commits": "commits", "--branches": "branches", "--tags": "tags", "--remote-branches": "remoteBranches" };
const LISTS = new Set(["branches", "tags", "remoteBranches"]);

/** The options of `repo` from its words; throws on one it doesn't know. */
function parseRepoArgs(words) {
  const opts = {};
  for (let i = 0; i < words.length; i++) {
    const word = words[i];
    if (word === "--conflict") {
      opts.conflict = true;
      continue;
    }
    const key = VALUED[word];
    if (!key) throw new Error(`unknown option ${word}`);
    const value = words[++i];
    if (value === undefined || value === "") throw new Error(`${word} needs a value`);
    opts[key] = key === "commits" ? Number(value) : LISTS.has(key) ? value.split(",").filter(Boolean) : value;
  }
  return opts;
}

function main(words) {
  if (words[0] === "--help" || words[0] === "-h") {
    console.log(USAGE);
    return 0;
  }
  let opts;
  try {
    if (words[0] !== "repo") throw new Error(words.length ? `unknown command ${words[0]}` : "no command");
    opts = parseRepoArgs(words.slice(1));
    if (opts.commits !== undefined && !(Number.isInteger(opts.commits) && opts.commits >= 1)) throw new Error("--commits needs a whole number from 1");
    checkNames(opts);
  } catch (e) {
    console.error(`test-kit: ${e.message}\n${USAGE}`);
    return 2;
  }
  try {
    console.log(scratchRepo(opts));
    return 0;
  } catch (e) {
    console.error(`test-kit: ${e.message}`);
    return 1;
  }
}

/** Whether this file is the script node was started with, rather than a module a test imported. */
function isMain() {
  if (!process.argv[1]) return false;
  const real = (p) => {
    try {
      return fs.realpathSync(p);
    } catch {
      return path.resolve(p);
    }
  };
  const [ran, self] = [real(process.argv[1]), real(fileURLToPath(import.meta.url))];
  return process.platform === "win32" ? ran.toLowerCase() === self.toLowerCase() : ran === self;
}

if (isMain()) process.exitCode = main(process.argv.slice(2));

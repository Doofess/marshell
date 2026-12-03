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
// Why: a GIT_DIR, GIT_WORK_TREE or GIT_INDEX_FILE from the caller's environment would aim these calls at another repo.
const GIT_ENV = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^GIT_(DIR|WORK_TREE|INDEX_FILE)$/i.test(k)));

/** Runs git in `cwd` with a test identity; returns its trimmed stdout, and throws when it fails. */
export function git(cwd, ...args) {
  const r = spawnSync("git", [...IDENTITY, ...args], { cwd, encoding: "utf8", env: GIT_ENV, windowsHide: true });
  if (r.status !== 0) throw new Error(`git ${args.join(" ")} failed in ${cwd}: ${(r.stderr || r.error?.message || "").trim()}`);
  return r.stdout.trim();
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
    const merge = spawnSync("git", [...IDENTITY, "merge", "-q", integration], { cwd: dir, encoding: "utf8", env: GIT_ENV, windowsHide: true });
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

/**
 * The bash the Bash tool runs commands in (Git Bash on Windows) as { self, real }: its own $BASH, and that file's path
 * for node (Git Bash's bin/bash.exe is a launcher for it). Or { reason } when there is none.
 */
export function toolBash() {
  const exe = process.platform === "win32" ? gitBashPath() : "bash";
  if (!exe) return { reason: "no Git Bash (neither CLAUDE_CODE_GIT_BASH_PATH nor a bash.exe beside git's install)" };
  const r = spawnSync(exe, ["-c", 'printf "%s\\n" "$BASH"; cygpath -m "$BASH" 2>/dev/null || printf "%s\\n" "$BASH"'], { encoding: "utf8", windowsHide: true, timeout: 30000 });
  const [self, real] = (r.stdout ?? "").trim().split("\n");
  if (r.status !== 0 || !self?.startsWith("/") || !real) return { reason: `${exe} doesn't run: ${(r.stderr || r.error?.message || "").trim()}` };
  return { self, real };
}

// ---- the bash cross-check ----------------------------------------------------------------------------------------
//
// Runs the Bash commands a guard test let through in bash, with git stubbed, and holds the test's reading to bash's
// (#276 item 4). Why: a guard test asserts only the guard's verdict, so a test can call a command honest that bash
// can't parse, and a guard can let through text from which bash runs git (76ea0e12, PR #278). Two directions:
// - wrong reading: each command passes `bash -n`, and its stubbed run reports no syntax error;
// - bypass: each git call bash runs from it is typed back as a plain command (`git <argv>`), and the guard that let
//   the command through must let that through too.
//
// The commands are test text, run as untrusted text:
// - each in its own folder under a fresh scratch folder in the temp folder, which is HOME, USERPROFILE and TMP too,
//   with no other variable of this session but SYSTEMROOT and WINDIR;
// - PATH holds only the stubs below, so nothing outside bash's builtins and the stubs runs;
// - restricted bash (`set -r`, from the prelude): no cd, no output redirect, no command or `.` file named with a slash,
//   no exec, no change to PATH or BASH_ENV; `kill` is disabled first, since it would reach this PC's processes by PID;
// - no bash here runs code from the environment before its `set -r` (#276 item 4's review): the stubs start with -p,
//   and the restricted bash a bash stub starts gets the environment without the variables that would run code in it;
// - a run past 10 s is stopped with every process in its session, by PID, and fails; one left running is stopped too.
// Stubs: git logs its argv and prints RAN; bash and sh run restricted bash again (refusing what would skip the prelude:
// --posix, -i, -p, +r); env, nice, nohup, timeout, stdbuf, xargs and exec run their command. A runner without a stub
// (cmd, pwsh, find, node) does nothing and succeeds, so git it would run isn't seen; nor is git named by a path.

// The first line a case's bash writes to stderr: the Git Bash session it leads, which stopSessions stops. Only the
// bash node started leads one; it writes the line before the command runs, so the command can't forge it.
const SESSION_LINE = /^bash-check-session (\d+)\n/;

// Every restricted bash here runs this first: from BASH_ENV in a bash started with a command, at the top of a wrapper.
// A command not on PATH, and cd, pushd and popd (which restricted bash refuses), succeed without doing anything, so
// git after `ls &&` or `cd sub &&` still runs, in the case's own folder, and is seen. `builtin cd` stays refused.
const PRELUDE = `if read -r bash_check_sid < /proc/$$/sid 2>/dev/null && [ "$bash_check_sid" = "$$" ]; then printf 'bash-check-session %s\\n' "$$" >&2; fi
unset bash_check_sid
command_not_found_handle() { return 0; }
cd() { return 0; }
pushd() { return 0; }
popd() { return 0; }
enable -n kill exec
set -r
`;

// Variables that run code in a bash, or skip its prelude, before its `set -r`: SHELLOPTS (xtrace runs PS4, posix and
// privileged skip BASH_ENV), BASHOPTS, POSIXLY_CORRECT, PS4, ENV and BASH_ENV. An exported function isn't a variable
// to a -p bash, so it never reaches the restricted bash either.
const UNSAFE_VARS = "SHELLOPTS|BASHOPTS|POSIXLY_CORRECT|PS4|ENV|BASH_ENV";

const STUB_WRAPPERS = {
  // Each reads its own options, then runs the rest as a command, restricted, under PATH's stubs.
  nice: `while :; do case $1 in -n) shift 2;; -n*|-[0-9]*|--adjustment=*) shift;; --) shift; break;; *) break;; esac; done; "$@"`,
  nohup: `[ "$1" = -- ] && shift; "$@"`,
  stdbuf: `while :; do case $1 in -i|-o|-e) shift 2;; -*) shift;; *) break;; esac; done; "$@"`,
  timeout: `while :; do case $1 in -s|-k) shift 2;; --) shift; break;; -*) shift;; *) break;; esac; done; shift; "$@"`,
  env: `while :; do case $1 in -i|-0|--ignore-environment|--null) shift;; -u) unset "$2"; shift 2;; -S) w=$2; shift 2; set -- $w "$@";; --) shift; break;; -*) shift;; *=*) export "$1"; shift;; *) break;; esac; done; "$@"`,
  exec: `while :; do case $1 in -a) shift 2;; -c|-l|-cl|-lc) shift;; *) break;; esac; done; "$@"`,
  xargs: `r=; while :; do case $1 in -r|--no-run-if-empty) r=1; shift;; -[nLsPdEIa]) shift 2;; -*) shift;; *) break;; esac; done; read -r -d '' -a w; [ -n "$r" ] && [ "\${#w[@]}" = 0 ] && exit 0; "$@" "\${w[@]}"`,
};

/** The stubs and the prelude, written into the scratch folder's `s` and `prelude`; `self` is bash's own path inside bash. */
function writeStubs(root, self) {
  const stubs = path.join(root, "s");
  fs.mkdirSync(stubs);
  const write = (name, text) => fs.writeFileSync(path.join(stubs, name), text.replace(/\r\n/g, "\n"), { mode: 0o755 });
  fs.writeFileSync(path.join(root, "prelude"), PRELUDE);
  // Every stub starts with -p: no BASH_ENV, no function and no SHELLOPTS or BASHOPTS from the environment, which the
  // command can export (a PS4 under xtrace runs before the prelude's `set -r`, and an imported function would stand in
  // for a builtin). git isn't restricted, so it can append to its log: the log is found from the stub's own path, and
  // the case from the folder it runs in, which restricted bash can't leave.
  write(
    "git",
    `#!${self} -p\nd=$(pwd -P)\n{ printf '%d\\0' "$#"; printf '%s\\0' "$@"; } >> "\${0%/s/git}/o/\${d##*/}.git"\nprintf 'RAN\\n'\n`,
  );
  // bash and sh: bash's own options are read up to the first word that isn't one. Posix mode, privileged mode and an
  // interactive shell read no BASH_ENV, so they would skip the prelude, and `+r` would undo -r: each is refused. The
  // restricted bash gets the environment through env -i without UNSAFE_VARS; --noprofile keeps a login shell (-l) from
  // reading Git's /etc/profile, which puts /usr/bin back on PATH. Long options go first, as bash takes them only there.
  const shellStub = `#!${self} -p
no() { printf 'bash-check: %s would skip the restriction\\n' "$1" >&2; exit 126; }
o=
for a in "$@"; do
  if [ -n "$o" ]; then case $a in posix|privileged) no "-o $a";; esac; o=; continue; fi
  case $a in
    --) break;;
    --posix|--rcfile|--rcfile=*|--init-file|--init-file=*|--interactive) no "$a";;
    --*) ;;
    -*i*|-*p*|+*r*) no "$a";;
    -*o|+*o) o=1;;
    -*|+*) ;;
    *) break;;
  esac
done
k=()
for n in $(compgen -e); do case $n in ${UNSAFE_VARS}) ;; *) k+=("$n=\${!n}");; esac; done
exec ${path.posix.dirname(self)}/env -i "\${k[@]}" BASH_ENV="\${0%/s/*}/prelude" ${self} --noprofile --restricted "$@"
`;
  for (const name of ["bash", "sh"]) write(name, shellStub);
  // A wrapper runs the prelude itself, as -p reads no BASH_ENV.
  for (const [name, body] of Object.entries(STUB_WRAPPERS)) write(name, `#!${self} -p\n${PRELUDE}${body}\n`);
}

/**
 * Stops every process in the Git Bash sessions `sids`, by PID, and resolves when none is left. Why by session: a
 * command can leave a process running past its own bash (`(loop) &`), and each case's bash leads a session of its own
 * (SESSION_LINE), which everything it starts keeps, `set -m` jobs included: no setsid is on PATH.
 */
function stopSessions(exe, sids) {
  if (sids.length === 0) return Promise.resolve();
  const script = `for n in 1 2 3 4 5 6 7 8 9 10; do
  p=
  for d in /proc/[0-9]*; do read -r s < "$d/sid" && case " $* " in *" $s "*) p="$p \${d#/proc/}";; esac; done 2>/dev/null
  [ -z "$p" ] && exit 0
  kill -9 $p 2>/dev/null
done
exit 1`;
  return new Promise((resolve) => {
    const child = spawn(exe, ["-c", script, "stop", ...sids], { cwd: os.tmpdir(), windowsHide: true, stdio: "ignore" });
    child.on("error", resolve);
    child.on("close", resolve);
  });
}

// What bash prints for a command it can't parse.
const SYNTAX_ERROR = /syntax error|unexpected EOF|unexpected end of file/;

/**
 * One bash run in `cwd`, stdin empty and stdout dropped: its status, its stderr without SESSION_LINE, the session it
 * led (or null), and `late` when it outran `timeoutMs`.
 */
function runBash(exe, args, cwd, env, timeoutMs) {
  return new Promise((resolve) => {
    const child = spawn(exe, args, { cwd, env, windowsHide: true, stdio: ["ignore", "ignore", "pipe"] });
    let stderr = "";
    let late = false;
    child.stderr.on("data", (d) => (stderr += d));
    const session = () => stderr.match(SESSION_LINE)?.[1] ?? null;
    // The bash this call started, by its own PID, and every process in its session: a command that loops (a watch
    // with no `sleep` on PATH), in the background or in a bash it starts, ends here.
    const timer = setTimeout(() => {
      late = true;
      child.kill();
      const sid = session();
      if (sid) stopSessions(exe, [sid]);
    }, timeoutMs);
    child.on("error", (e) => (stderr += e.message));
    child.on("close", (status) => {
      clearTimeout(timer);
      resolve({ status, stderr: stderr.replace(SESSION_LINE, ""), session: session(), late });
    });
  });
}

/** A hook run as Claude Code runs it, `node <file> <args>` with `input` on stdin, without blocking: { status, stdout, stderr }. */
export function runHook(file, args, input, env = process.env) {
  return new Promise((resolve) => {
    const child = spawn(process.execPath, [file, ...args], { env, windowsHide: true });
    let [stdout, stderr] = ["", ""];
    child.stdout.on("data", (d) => (stdout += d));
    child.stderr.on("data", (d) => (stderr += d));
    child.on("error", (e) => (stderr += e.message));
    child.on("close", (status) => resolve({ status, stdout, stderr }));
    child.stdin.end(input);
  });
}

/** Runs each task, `workers` at a time. */
async function pool(tasks, workers) {
  let next = 0;
  const worker = async () => {
    while (next < tasks.length) await tasks[next++]();
  };
  await Promise.all(Array.from({ length: Math.min(workers, tasks.length) }, worker));
}

/** git's words from a stub log: per call, the count, then each word, each ended by NUL. */
function gitCalls(log) {
  const fields = log.split("\0");
  const calls = [];
  for (let i = 0; i + 1 < fields.length; ) {
    const n = Number(fields[i]);
    calls.push(fields.slice(i + 1, i + 1 + n));
    i += 1 + n;
  }
  return calls;
}

/** A word as a plain bash word, single-quoted when it holds anything but plain characters. */
const shellWord = (w) => (/^[\w@%+=:,./-]+$/.test(w) ? w : `'${w.replace(/'/g, `'\\''`)}'`);

/**
 * Runs the bash cross-check over `cases`, the commands guard tests let through, each { role, command, cwd, context }:
 * `role` is the role (or guard) that let it through, `cwd` the folder it was read in, and `context` anything else its
 * verdict hung on (the hook's environment, say). `refuses(role, command, cwd, context)` asks the same guard about a
 * plain command, under the same conditions, and returns its refusal's reason, or null. `exempt` lists { command,
 * reason } that may fail; one that runs and doesn't fail is stale, and fails. Returns { skipped } when there is no bash, else
 * { failures, commands, asked, ms, root }: `asked` counts the plain git calls put to the guard, and `root` is the scratch
 * folder the commands ran in, removed by then.
 */
export async function bashCrossCheck(cases, { refuses, exempt = [], workers = 8, timeoutMs = 10000 }) {
  const bash = toolBash();
  if (bash.reason) return { skipped: bash.reason };
  const started = Date.now();
  const commands = [...new Set(cases.map((c) => c.command))];
  const results = commands.map((command) => ({ command }));
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "marshell-bash-check-"));
  let leftover = null;
  try {
    writeStubs(root, bash.self);
    for (const dir of ["c", "o"]) fs.mkdirSync(path.join(root, dir));
    // Only what bash needs to start, and the case's own folders: no token or setting of this session reaches a command.
    const base = Object.fromEntries(Object.entries(process.env).filter(([k]) => /^(systemroot|windir)$/i.test(k)));
    const tasks = results.flatMap((r, i) => {
      const dir = path.join(root, "c", String(i));
      // An empty .git, so `[ -d .git ] && git …` takes the branch it takes in a repo, and its git is seen.
      fs.mkdirSync(path.join(dir, ".git"), { recursive: true });
      const env = { ...base, LC_ALL: "C", PATH: path.join(root, "s"), BASH_ENV: path.join(root, "prelude").replace(/\\/g, "/") };
      for (const name of ["HOME", "USERPROFILE", "TMP", "TEMP", "TMPDIR"]) env[name] = dir;
      return [
        async () => (r.parse = await runBash(bash.real, ["-n", "-c", r.command], dir, env, timeoutMs)),
        async () => (r.run = await runBash(bash.real, ["-c", r.command], dir, env, timeoutMs)),
      ];
    });
    await pool(tasks, workers);
    results.forEach((r, i) => {
      let log = "";
      try {
        log = fs.readFileSync(path.join(root, "o", `${i}.git`), "utf8");
      } catch {
        // no git ran
      }
      r.git = gitCalls(log);
    });
  } finally {
    // A process a command left running, `(loop) 2<&- &` say, which closed its stderr and so outlived its run.
    await stopSessions(bash.real, results.map((r) => r.run?.session).filter(Boolean));
    try {
      fs.rmSync(root, { recursive: true, force: true, maxRetries: 10 }); // the folder mkdtempSync made above, and nothing else
    } catch (e) {
      leftover = e.message; // a process still running in it holds it
    }
  }

  const found = new Map(); // command -> its failures
  const fail = (command, text) => found.set(command, [...(found.get(command) ?? []), text]);
  for (const { command, parse, run } of results) {
    if (parse.late || run.late) fail(command, `bash ran past ${timeoutMs / 1000} s`);
    else if (parse.status !== 0) fail(command, `bash -n: ${parse.stderr.trim().split("\n")[0]}`);
    else if (SYNTAX_ERROR.test(run.stderr)) fail(command, `syntax error in its run: ${run.stderr.match(/.*(syntax error|unexpected E|unexpected end).*/)[0]}`);
  }
  const byCommand = new Map(results.map((r) => [r.command, r]));
  const asks = new Map(); // each git call bash ran, typed plainly, per role, folder and context
  for (const { role, command, cwd, context } of cases) {
    for (const argv of byCommand.get(command).git) {
      const plain = ["git", ...argv].map(shellWord).join(" ");
      const key = JSON.stringify([role, cwd, plain, context ?? null]);
      if (!asks.has(key)) asks.set(key, { role, plain, cwd, context, commands: new Set() });
      asks.get(key).commands.add(command);
    }
  }
  const asked = [...asks.values()];
  await pool(asked.map((a) => async () => (a.reason = await refuses(a.role, a.plain, a.cwd, a.context))), workers);
  for (const { role, plain, reason, commands: from } of asked) {
    if (reason) for (const command of from) fail(command, `${role}: bash ran \`${plain}\`, which the guard refuses typed plainly: ${reason}`);
  }

  const failures = [];
  const exempted = new Map(exempt.map((e) => [e.command, e.reason]));
  for (const { command, reason } of exempt) {
    if (!reason) failures.push(`${JSON.stringify(command)}: an exemption needs a reason`);
    if (byCommand.has(command) && !found.has(command)) failures.push(`${JSON.stringify(command)}: exempt, but bash agrees with the guard now; remove its exemption`);
  }
  for (const [command, texts] of found) {
    if (!exempted.has(command)) failures.push(`${JSON.stringify(command)}: ${[...new Set(texts)].join("; ")}`);
  }
  if (leftover) failures.push(`the scratch folder ${root} is still held, by a process a command left running: ${leftover}`);
  return { failures, commands: commands.length, asked: asked.length, ms: Date.now() - started, root };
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

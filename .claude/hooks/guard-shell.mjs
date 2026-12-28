// PreToolUse guard for Bash, PowerShell and Monitor. Rules S1 to S9 hold SCOPE.md and the live-check rules; S10
// (discards of uncommitted work) and S11 (global and system git config writes) are spec #266's, for every session.
// A rule matches only where a command word starts a segment, so mentioning a command is never running it.
// Its git rules (S3, S7, S8, S10, S11) read git as git-calls.mjs does, which git-guard.mjs shares: through `bash -c`,
// `pwsh -c`, `cmd /c`, `iex`, script files and the like too.
import fs from "node:fs";
import { spawnSync } from "node:child_process";
import { P, ask, canon, deny, findGitRoot, homeKey, isStackadeRoot, key, runHook, toAbs } from "./lib.mjs";
import { ASSIGNMENT, commandIndex, commandOf, cargoWord, isTauriDev, programName, stripBodies, tokenize } from "./shell-words.mjs";
import { UNKNOWN, parseGitWords, parts as gitArgs, readGit, treeDiscard } from "./git-calls.mjs";

// Why Monitor: the lead and general-purpose agents hold it and it runs a shell command, so its rules must reach it.
// Its command is read like Bash's, as git-guard.mjs and route-cargo.mjs read it; this guard reads every tool's alike.
const SHELL_TOOLS = new Set(["Bash", "PowerShell", "Monitor"]);

const S1 = "Stop processes by PID only, after listing the tree: real harnesses run on this machine (SCOPE.md).";
const S2 = "Don't delete a variable-built path recursively. Use a literal scratch path, and ask before cleaning scratch folders.";
const S3 = 'The stash is shared with other sessions. Use a WIP commit, or git stash push -u -m "<tag>" and apply by SHA.';
const S3D =
  "The stash is shared by every session and worktree, so clear or an unnamed drop can destroy another session's work. Drop a stash by its SHA, and only your own.";
const S4 = "Credential files and the real StackADE token are off limits (SCOPE.md). A live check reads its scratch home's token.";
const S5 = "Don't name a test binary like a real CLI. Use a name like codex-stackade-test.exe.";
const S6 =
  "The app starts only in a live check, with STACKADE_HOME, STACKADE_DEFAULT_FOLDER, STACKADE_DOWNLOADS, STACKADE_CLAUDE_SETTINGS, CLAUDE_CONFIG_DIR, CODEX_HOME, COPILOT_HOME, QWEN_HOME and USERPROFILE set to scratch folders (AGENTS.md), each exported or set on the start itself: run .claude/skills/stackade-live-check/live-check.ps1 start, as the stackade-live-check skill says.";
const S6OLD =
  "This starts the app under its old name, or from a folder whose src-tauri/Cargo.toml doesn't show it is stackade-app. The old app reads its own variables, so the scratch set doesn't move it off the owner's real data: no session starts it (SCOPE.md). Start StackADE from its own checkout, named by a literal path.";
const S6U =
  "stade uninstall with --yes, -y or piped input writes the real harness configs, Codex's ~/.agents skill, ~/.gemini and the WSL distros, which no scratch variable fully redirects, so no session runs it. Plain stade uninstall only shows what would change; the uninstall code is tested in-process with temporary homes.";
const S7 = "This can't be undone. Confirm with the user first.";
const S8 = "Run cargo fmt --all before a Rust commit.";
const S9 = `Run agy only through the agy-ask skill's script (node .claude/skills/agy-ask/run.mjs <brief file> <output file>), which starts it read-only with no shell; from the shell itself only agy --version, --help or models. Text that mentions agy is fine as a message: -m, --grep, --title or --body, or a quoted heredoc, in git commit, tag, notes, log or show, or gh pr or issue. To search for the word, use the Grep tool.`;
// S10 and S11 hold in every session, the lead's and general-purpose agents' included, which no roster git guard covers.
const S10 =
  "Uncommitted work in a tree may be the owner's or another agent's, and a worker once wiped the lead's, so no session discards it: no checkout or restore of files from git, and no forced checkout or switch. Unstage with git restore --staged <path>, change branch with git switch <branch>, and set your own work aside with a WIP commit.";
const S11 =
  "Global and system git config is shared by every repo on this PC, so no session writes it: git config --global or --system, or a --file that is the global config. Reads pass (--get, --list, a key alone), and so do writes to a clone's own config (git config user.email <address>) and to a scratch file (git config --file <scratch file>).";

// S9: any shell command that names agy as a program (agy, agy.exe, .cmd, .bat or .ps1, with or without a path) is
// refused unless it is `agy --version`, `--help` or `models` on its own. A headless run goes through
// .claude/skills/agy-ask/run.mjs, which passes the fixed read-only flags from an argument list, so no prompt text, flag
// or redirect of a run ever reaches the shell. The user's agy allow list runs exact commands even in plan mode.
// This catches mistakes, not deliberate evasion: a name built at run time (`x=ag; ${x}y`) can't be read from the text,
// and CLAUDE.md forbids reaching a refused end another way.
const AGY_WORD = /(?:^|[\s;&|()`'"\\/=<>{!:,+])agy(?:\.(?:exe|cmd|bat|ps1))?(?=$|[\s;&|()`'"<>{,])/i;
const AGY_INFO = new Set(["--version", "--help", "models"]);
const REDIRECT = /^(\d|\*)?>>?(&\d)?$/;

/** The program name a segment runs, without its folder or a Windows extension. */
function segmentProgram(words) {
  const cmd = commandOf(words);
  return cmd ? programName(cmd.word, true) : "";
}

// Text that only mentions agy is data in a message slot of a message command: the value of -m, --message, --grep,
// --title or --body in git commit, tag, notes, log or show, or in gh pr or gh issue, and a heredoc body fed to one of
// those. Anywhere else git or gh can start a program (-c alias.x='!agy', GIT_EDITOR=agy, rebase -x, bisect run,
// submodule foreach, config), so a mention there counts as running agy.
const FOLDER_CHANGES = new Set(["cd", "chdir", "pushd", "popd", "sl", "set-location", "push-location", "pop-location"]);
const GIT_MESSAGE = new Set(["commit", "tag", "notes", "log", "show"]);
const GH_MESSAGE = new Set(["pr", "issue"]);
const MESSAGE_FLAGS = new Set(["-m", "--message", "--grep", "--title", "-t", "--body", "-b"]);

/** The text as the shell may read it: also with backslash escapes dropped and brace expansions spelled out (at most 64). */
function spellings(text) {
  const out = new Set();
  const expand = (s) => {
    const m = /\{([^{}\s]*,[^{}\s]*)\}/.exec(s);
    if (!m || out.size >= 64) {
      out.add(s);
      return;
    }
    for (const alt of m[1].split(",")) expand(s.slice(0, m.index) + alt + s.slice(m.index + m[0].length));
  };
  for (const s of [text, text.replace(/\\(?=\w)/g, "")]) expand(s);
  return [...out];
}

const mentionsAgy = (text) => spellings(text).some((v) => AGY_WORD.test(v));

/** Whether the word at `i` is the text of a message flag: `-m <text>` or `--message=<text>`. */
function messageText(words, i) {
  if (i > 0 && MESSAGE_FLAGS.has(words[i - 1])) return true;
  const eq = words[i].indexOf("=");
  return words[i].startsWith("--") && eq > 0 && MESSAGE_FLAGS.has(words[i].slice(0, eq));
}

/** Whether a segment is a folder change or a message command, with no VAR=value prefix (GIT_EDITOR=agy git commit). */
function messageSegment(seg) {
  const words = seg.words.map((w) => w.t);
  if (ASSIGNMENT.test(words[0] ?? "")) return false;
  const name = segmentProgram(seg.words);
  if (FOLDER_CHANGES.has(name)) return true;
  if (name === "git") return GIT_MESSAGE.has(parseGitWords(words.slice(1)).sub);
  if (name === "gh") return GH_MESSAGE.has((words[1] ?? "").toLowerCase());
  return false;
}

/** S9: whether a command names agy as a program, or mentions it anywhere other than a message slot. */
function namesAgy(command, body, segs) {
  if (segs.some((s) => segmentProgram(s.words) === "agy")) return true;
  if (!mentionsAgy(body) && !mentionsAgy(command)) return false;
  if (!segs.every(messageSegment)) return true;
  // Nothing in the command may start another command: no `$(` or backtick outside heredoc bodies, and none inside a
  // heredoc or here-string that expands (an unquoted `<<EOF`, `@"`).
  if (/`|\$\(/.test(body)) return true;
  const expands = /<<-?[ \t]*[A-Za-z_]/.test(body) || /@"/.test(command);
  if (expands && /`|\$\(/.test(command)) return true;
  for (const seg of segs) {
    const words = seg.words.map((w) => w.t);
    for (let i = 1; i < words.length; i++) if (mentionsAgy(words[i]) && !messageText(words, i)) return true;
  }
  return false;
}

/** S9: `agy --version`, `--help` or `models`, alone, with output redirects at most. */
function agyInfoOnly(segs) {
  if (segs.length !== 1 || segmentProgram(segs[0].words) !== "agy") return false;
  const words = segs[0].words.map((w) => w.t);
  const args = [];
  for (let i = 1; i < words.length; i++) {
    if (REDIRECT.test(words[i])) {
      if (!/&\d$/.test(words[i])) i++;
      continue;
    }
    args.push(words[i]);
  }
  return args.length === 1 && AGY_INFO.has(args[0]);
}

// ---- reading the command -----------------------------------------------------------------------------------------

// stripBodies, tokenize, commandOf and programName are in shell-words.mjs, shared with git-guard.mjs and
// route-cargo.mjs; parseGitWords and readGit are in git-calls.mjs, shared with git-guard.mjs.

/** The value of `--flag=value` or `-Flag:value`, else the word itself. */
const pathPart = (a) => (a.startsWith("-") ? a.replace(/^-+[^=:]*[=:]/, "") : a);
const lastSegment = (a) => key(pathPart(a)).split("/").pop();

// ---- rules -------------------------------------------------------------------------------------------------------

const REMOVE_ITEM = new Set(["rm", "remove-item", "ri", "rmdir", "rd", "del", "erase"]);

/** Whether a pipeline starts from `Get-Process` without -Id, so what it feeds on is chosen by name or is everything. */
function listsProcessesByName(cmd) {
  if (!cmd || !["get-process", "gps"].includes(cmd.name)) return false;
  return !cmd.args.some((a) => /^-id(:|$)/i.test(a));
}

const RM_FLAGS =/^-[rRfiIvdx]*[rR][rRfiIvdx]*$|^--recursive$|^-r(e(c(u(r(s(e)?)?)?)?)?)?$/i;
// The app's name until 2026-12-28, as its programs and its folders have it. Why it is guarded too: that app may still be
// installed on this PC, and its homes keep the owner's data as the backup.
const OLD_NAME = "marshell";
const OLD_FOLDER = "Marshell";
/** The app's real homes: a release build's and a dev build's, under both names. */
const APP_HOMES = [".stackade", ".stackade-dev", `.${OLD_NAME}`, `.${OLD_NAME}-dev`];
// Codex's sign-in, Antigravity's and Qwen Code's (both keep Gemini CLI's oauth_creds.json), and the app's token.
const SENSITIVE_SUFFIXES = [
  "/.codex/auth.json", "/.gemini/oauth_creds.json", "/.qwen/oauth_creds.json", ...APP_HOMES.map((home) => `/${home}/run/endpoint.json`),
];

function isEnvFile(base) {
  if (base === ".env") return true;
  return base.startsWith(".env.") && !/\.(example|sample|template|dist)$/.test(base);
}

// S4 looks only at file operands of commands that read or copy. These don't read what they are given:
const NON_READERS = new Set(["echo", "printf", "write-host", "write-output", "write-error", "write-warning", "write-verbose", "write-information"]);
const GIT_NON_READERS = new Set(["log", "commit", "status", "check-ignore", "ls-files", "shortlog", "rev-list", "whatchanged"]);
// These take a search pattern as the first positional argument; the rest are files.
const PATTERN_CMDS = new Set(["grep", "egrep", "fgrep", "rg", "ag", "ack", "findstr", "select-string", "sls"]);
const PATTERN_FLAG = /^(?:-e|--regexp|-pat(?:t(?:e(?:r(?:n)?)?)?)?)(?:[:=](.*))?$/i;
const FILE_FLAG = /^(?:-f|--file|-path|-literalpath)(?:[:=](.*))?$/i;
// Flags whose value is the next word (grep and rg are case sensitive; Select-String's are not, and are matched lower case).
const VALUE_FLAGS = new Set(["-A", "-B", "-C", "-m", "-d", "-D", "-g", "-t", "-T", "-j", "-M"]);
const LONG_VALUE_FLAGS = new Set([
  "--glob", "--type", "--type-not", "--include", "--exclude", "--exclude-dir", "--max-count", "--max-depth", "--threads",
  "--context", "--after-context", "--before-context", "--replace", "--max-columns", "--encoding", "--colors",
  "-context", "-encoding", "-include", "-exclude",
]);

/** The words of a pattern command that are files: its flags, and the pattern unless -e/-f/-Pattern gave one, are left out. */
function patternCmdFiles(name, args) {
  const files = [];
  let patternGiven = false;
  let rest = false;
  for (let i = 0; i < args.length; i++) {
    const a = args[i];
    if (!rest && a === "--") {
      rest = true;
      continue;
    }
    const isFlag = !rest && (name === "findstr" ? /^\/[a-z](?::|$)/i.test(a) : a.length > 1 && a.startsWith("-"));
    if (!isFlag) {
      if (patternGiven) files.push(a);
      else patternGiven = true;
      continue;
    }
    if (name === "findstr") {
      if (/^\/[cg]:/i.test(a)) patternGiven = true;
      continue;
    }
    let m;
    if ((m = PATTERN_FLAG.exec(a))) {
      patternGiven = true;
      if (m[1] === undefined) i++;
    } else if ((m = FILE_FLAG.exec(a))) {
      if (/^(-f|--file)/i.test(a)) patternGiven = true;
      if (m[1] !== undefined) files.push(m[1]);
      else if (i + 1 < args.length) files.push(args[++i]);
    } else if (VALUE_FLAGS.has(a) || LONG_VALUE_FLAGS.has(a.toLowerCase()) || (name === "rg" && a === "-r")) i++;
    // other flags (-rn, -i, --include=x, -SimpleMatch ...) carry no file
  }
  return files;
}

/** The operands of a command that it reads or copies, for S4. */
function readOperands(name, args) {
  if (NON_READERS.has(name)) return [];
  if (name === "git") return GIT_NON_READERS.has(parseGitWords(args).sub) ? [] : args;
  if (PATTERN_CMDS.has(name)) return patternCmdFiles(name, args);
  return args;
}

function touchesSensitiveFile(name, args) {
  return readOperands(name, args).some((a) => {
    const k = "/" + key(pathPart(a));
    const base = k.split("/").pop();
    return base === ".credentials.json" || isEnvFile(base) || SENSITIVE_SUFFIXES.some((s) => k.endsWith(s));
  });
}

// S6 and S6U read through the cargo-lock wrapper, the form AGENTS.md gives the other harnesses and route-cargo.mjs
// writes: `node <path>/cargo-lock.mjs <command>` runs <command>. No other wrapper is read; crafted forms are #265's.
// The command comes back under its bare name, as route-cargo reads it: pnpm.cmd and pnpm.ps1 run pnpm.
function throughLock(cmd) {
  const name = programName(cmd.word, true);
  if (name !== "node" || cmd.args.length < 2 || programName(cmd.args[0]) !== "cargo-lock.mjs") return { ...cmd, name };
  return { name: programName(cmd.args[1], true), word: cmd.args[1], args: cmd.args.slice(2) };
}

/**
 * `cargo run`'s targets (the values of -p, --package and --bin), its --manifest-path and the arguments after `--`;
 * null for other cargo commands.
 */
function cargoRun(name, args) {
  if (name !== "cargo") return null;
  const dash = args.indexOf("--");
  const own = dash < 0 ? args : args.slice(0, dash);
  // `r` is cargo's built-in alias for run.
  if (!["run", "r"].includes(own[cargoWord(own)])) return null;
  const targets = [];
  let manifest = null;
  for (let i = 0; i < own.length; i++) {
    const m = /^(?:--package=|--bin=|-p)(.+)$/.exec(own[i]);
    if (m) targets.push(m[1]);
    else if (["-p", "--package", "--bin"].includes(own[i]) && i + 1 < own.length) targets.push(own[++i]);
    else if (own[i].startsWith("--manifest-path=")) manifest = own[i].slice("--manifest-path=".length);
    else if (own[i] === "--manifest-path" && i + 1 < own.length) manifest = own[++i];
  }
  return { targets, manifest, rest: dash < 0 ? [] : args.slice(dash + 1) };
}

/**
 * Whether `dir` is a StackADE checkout's crate folder `crate` (its path from the root, as parts) or inside it, where
 * cargo run with no target runs that crate's binary.
 */
function inCrate(dir, crate) {
  const parts = dir.replace(/\\/g, "/").split("/");
  const low = parts.map((p) => p.toLowerCase());
  for (let at = low.length - crate.length; at > 0; at--) {
    if (crate.every((c, k) => low[at + k] === c) && isStackadeRoot(parts.slice(0, at).join("/"))) return true;
  }
  return false;
}
const APP_CRATE = ["src-tauri"];
const CLI_CRATE = ["crates", "cli"];

/** Whether a target-less `cargo run` run in `dir` runs the crate in `crate`: by its --manifest-path, else by `dir`. */
const runsCrate = (run, dir, crate) =>
  !!run && !run.targets.length && inCrate(run.manifest ? P.dirname(toAbs(run.manifest, dir)) : dir, crate);

const APPS = ["stackade-app", `${OLD_NAME}-app`];
const CLIS = ["stade", OLD_NAME];
const CLI_CRATES = ["stackade-cli", `${OLD_NAME}-cli`];
// Programs that start the program they are given: a word among their arguments that names the app starts it. cmd
// runs only the word after its /c or /k as a program (`cmd /c dir <app's path>` only lists it), and when that word is
// start, start's own arguments (`cmd /c start "" <app>`, cmd's detached start).
const LAUNCHERS = new Set(["start-process", "saps", "start", "invoke-item", "ii"]);
const launched = (cmd) => {
  if (LAUNCHERS.has(cmd.name)) return cmd.args;
  const c = cmd.name === "cmd" ? cmd.args.findIndex((a) => /^\/[ck]$/i.test(a)) : -1;
  if (c < 0) return [];
  const rest = cmd.args.slice(c + 1);
  return programName(rest[0] ?? "", true) === "start" ? rest.slice(1) : rest.slice(0, 1);
};

/**
 * The stade CLI's arguments when the command, run in `dir`, runs it: the binary, or cargo run of its crate (by name,
 * by its manifest, or in its folder); else null.
 */
function cliArgs(cmd, dir) {
  if (CLIS.includes(programName(cmd.word, true))) return cmd.args;
  const run = cargoRun(cmd.name, cmd.args);
  if (run?.targets.some((t) => CLI_CRATES.includes(t) || CLIS.includes(t))) return run.rest;
  return runsCrate(run, dir, CLI_CRATE) ? run.rest : null;
}

/**
 * S6: whether a command run in `dir` starts the app: `tauri dev`, the app binary run directly, cargo run of the app's
 * crate (by name, by its manifest, or in its folder), or `stade new|focus --start`, which launches the app with
 * the caller's env.
 */
function startsApp(cmd, dir) {
  if (isTauriDev(cmd.name, cmd.args) || APPS.includes(programName(cmd.word, true))) return true;
  if (launched(cmd).some((a) => APPS.includes(programName(pathPart(a), true)))) return true;
  const run = cargoRun(cmd.name, cmd.args);
  if (run?.targets.some((t) => APPS.includes(t))) return true;
  if (runsCrate(run, dir, APP_CRATE)) return true;
  const cli = cliArgs(cmd, dir);
  return !!cli && ["new", "focus"].includes((cli[0] ?? "").toLowerCase()) && cli.includes("--start");
}

// A runner's own flags that name the folder it runs in: pnpm's -C and --dir, npm's --prefix, yarn's --cwd, cargo's -C.
const FOLDER_FLAG = /^(?:-C|--dir|--prefix|--cwd)(?:=(.*))?$/;

/** The folder that a `tauri dev` or a `cargo run`, typed in `dir`, builds the app from. */
function buildFolder(cmd, dir, run) {
  if (run?.manifest) return P.dirname(toAbs(run.manifest, dir));
  // Only the words before the subcommand are the runner's: what follows `tauri dev` is the app's or the script's.
  const end = cmd.args.findIndex((a) => ["tauri", "run", "r"].includes(a.toLowerCase()));
  let from = dir;
  for (let i = 0; i < end; i++) {
    const m = FOLDER_FLAG.exec(cmd.args[i]);
    if (m) from = toAbs(m[1] ?? cmd.args[i + 1], dir);
  }
  return from;
}

/**
 * Whether the app built in `dir` may be the old one: the checkout around `dir` has an app crate that doesn't say it is
 * stackade-app (another name, or a manifest that can't be read), or `dir` holds a variable the guard can't read. Why:
 * a worktree cut before the rename still starts the old app, whose real homes the scratch set doesn't cover.
 */
function buildsOldApp(dir) {
  if (/[$`%]/.test(dir)) return true;
  let root = dir;
  while (!isStackadeRoot(root)) {
    const up = P.dirname(root);
    if (up === root) return false;
    root = up;
  }
  try {
    const name = /^name\s*=\s*["']([^"']*)["']/m.exec(fs.readFileSync(P.join(root, "src-tauri", "Cargo.toml"), "utf8"));
    return name?.[1] !== "stackade-app";
  } catch {
    return true;
  }
}

/**
 * S6OLD: whether a command that starts the app, run in `dir`, starts the one of the old name: it names that app's
 * program or crate, or it builds the app of a checkout that still has it.
 */
function startsOldApp(cmd, dir) {
  const run = cargoRun(cmd.name, cmd.args);
  const old = [OLD_NAME, `${OLD_NAME}-app`, `${OLD_NAME}-cli`];
  const named = [cmd.word, ...launched(cmd).map(pathPart), ...(run?.targets ?? [])];
  if (named.some((word) => old.includes(programName(word, true)))) return true;
  if (!run && !isTauriDev(cmd.name, cmd.args)) return false;
  return buildsOldApp(buildFolder(cmd, dir, run));
}

/** S6U: `stade uninstall`, run in `dir`, with consent: --yes, -y, or input piped (`piped`) or redirected in. */
function uninstallsWithConsent(cmd, dir, piped) {
  const cli = cliArgs(cmd, dir);
  if (!cli || (cli[0] ?? "").toLowerCase() !== "uninstall") return false;
  return piped || cli.slice(1).some((a) => a === "--yes" || a === "-y" || a.startsWith("<"));
}

// S6: the scratch set AGENTS.md lists for a live check, which the live-check script sets (setup-contract.test.mjs
// keeps the three equal). Why all of them: a brief that named four once let a run write the real
// ~/.claude/settings.json, and each of the others moves real files.
const SCRATCH_SET = [
  "STACKADE_HOME", "STACKADE_DEFAULT_FOLDER", "STACKADE_DOWNLOADS", "STACKADE_CLAUDE_SETTINGS", "CLAUDE_CONFIG_DIR", "CODEX_HOME",
  "COPILOT_HOME", "QWEN_HOME", "USERPROFILE",
];
// The real homes no scratch variable may name: the home folder itself, ~/.claude.json, and these folders in it with
// anything inside (the app's, each harness's, Codex's skills folder, the app's default folder and Downloads).
const REAL_DIRS = [...APP_HOMES, ".claude", ".codex", ".copilot", ".gemini", ".qwen", ".agents", "StackADE", OLD_FOLDER, "Downloads"];
// `$env:NAME = value` in PowerShell, which sets the process's environment wherever it stands in the command.
const PS_ASSIGN = new RegExp(`\\$\\{?env:(${SCRATCH_SET.join("|")})\\}?\\s*=(?!=)\\s*("([^"]*)"|'([^']*)'|[^\\s;&|)]*)`, "gi");
// USERPROFILE read in a value: the one the command set before it, if it set one (else lib.mjs reads the real one).
const PROFILE_READ = /%USERPROFILE%|\$\{(?:env:)?USERPROFILE\}|\$(?:env:)?USERPROFILE(?![A-Za-z0-9_])/gi;

/** Whether a value names a real home. */
function realHome(value) {
  const home = homeKey();
  const v = key(canon(toAbs(value)));
  if (v === home || v === `${home}/.claude.json`) return true;
  return REAL_DIRS.some((dir) => {
    const base = key(`${home}/${dir}`);
    return v === base || v.startsWith(`${base}/`);
  });
}

/**
 * The assignments that reach a start in Bash or Monitor, in order: `export NAME=value` (or `export NAME` of a plain
 * assignment) in an earlier segment, then the start's own prefix (`NAME=value cmd`, `env NAME=value cmd`). A plain
 * `NAME=value;` isn't exported, so the app doesn't see it.
 */
function bashAssignments(segs, at) {
  const plain = new Map();
  const out = [];
  const split = (w) => [w.slice(0, w.indexOf("=")), w.slice(w.indexOf("=") + 1)];
  for (const seg of segs.slice(0, at)) {
    const words = seg.words.map((w) => w.t);
    const cmd = commandOf(seg.words);
    if (!cmd && words.every((w) => ASSIGNMENT.test(w))) for (const w of words) plain.set(...split(w));
    else if (cmd?.name === "export") {
      for (const a of cmd.args) {
        if (ASSIGNMENT.test(a)) out.push(split(a));
        else if (plain.has(a)) out.push([a, plain.get(a)]);
      }
    }
  }
  const words = segs[at].words;
  const ci = commandIndex(words);
  for (const w of words.slice(0, ci < 0 ? words.length : ci)) if (ASSIGNMENT.test(w.t)) out.push(split(w.t));
  return out;
}

/** S6: whether the assignments, in order, set every variable of the scratch set to something non-empty and not real. */
function scratchSet(assignments) {
  const last = new Map();
  let profile = null;
  for (const [rawName, raw] of assignments) {
    const name = rawName.toUpperCase();
    if (!SCRATCH_SET.includes(name)) continue;
    const value = profile === null ? raw : raw.replace(PROFILE_READ, () => profile);
    last.set(name, value.trim() !== "" && !realHome(value));
    if (name === "USERPROFILE" && value.trim()) profile = value;
  }
  return SCRATCH_SET.every((name) => last.get(name) === true);
}

/**
 * The scratch assignments of a PowerShell command that come before its segment `at`, the start, in order. An
 * assignment's segment is the count of segments in the text before it.
 */
const psAssignments = (body, at) =>
  [...body.matchAll(PS_ASSIGN)].filter((m) => tokenize(body.slice(0, m.index)).length < at).map((m) => [m[1], m[3] ?? m[4] ?? m[2]]);

/** S8: whether `target` is a checkout of this repo with staged Rust files that `cargo fmt --all --check` rejects. */
function rustNeedsFmt(target) {
  if (!fs.existsSync(target)) return false;
  const root = findGitRoot(target);
  if (!root || !isStackadeRoot(root)) return false;
  const staged = spawnSync("git", ["-C", target, "diff", "--cached", "--name-only"], {
    encoding: "utf8",
    timeout: 3000,
    windowsHide: true,
  });
  if (staged.error || staged.status !== 0) return false;
  if (!staged.stdout.split(/\r?\n/).some((f) => /\.rs$/i.test(f.trim()))) return false;
  const fmt = spawnSync("cargo", ["fmt", "--all", "--check"], { cwd: target, encoding: "utf8", timeout: 10000, windowsHide: true });
  if (fmt.error || fmt.status === null) return false;
  return fmt.status !== 0;
}

// ---- S10: discards of uncommitted work ---------------------------------------------------------------------------
// Why: the lead's checkout holds uncommitted edits while general-purpose agents and the merger work in it, and a worker
// once wiped them. A discard there is refused in every session. SCOPE.md's ask-first discards (reset --hard, clean -f)
// stay S7's question, a bare stash stays S3's refusal, and #264's rulings stand: reset --keep, merge --abort,
// worktree remove and git rm -f pass (#265 lists git rm -f).

// The discards themselves are read in git-calls.mjs (treeDiscard), which git-guard.mjs shares.

// ---- S11: global and system git config writes ----------------------------------------------------------------------
// Why: global and system git config is shared by every repo on the PC, claude-setup and the wiki included. Reads pass,
// and so do writes to a clone's own config.

// git config's flags whose value is the next word, its subcommands (git 2.46 on) and the flags that read or write.
const CONFIG_VALUE = ["-f", "--file", "--blob", "-t", "--type", "--default", "--comment", "--value", "--url"];
const CONFIG_WRITE_SUBS = new Set(["set", "unset", "rename-section", "remove-section", "edit"]);
const CONFIG_READ_SUBS = new Set(["get", "list"]);
const CONFIG_WRITES = ["--add", "--replace-all", "--unset", "--unset-all", "--rename-section", "--remove-section", "--edit", "-e"];
const CONFIG_READS = ["--get", "--get-all", "--get-regexp", "--get-urlmatch", "--get-color", "--get-colorbool", "--list", "-l"];

/** Whether a config file is the global one (~/.gitconfig, ~/.config/git/config) or a system one (etc/gitconfig). */
function isMachineConfig(file, loc) {
  const v = key(canon(toAbs(file, loc === UNKNOWN ? undefined : loc)));
  const home = homeKey();
  return v === `${home}/.gitconfig` || v === `${home}/.config/git/config` || v.endsWith("/etc/gitconfig");
}

/** Where a legacy `git config` call's key stands: the first word that is no option or option value (after `--`, the next). */
function configKeyAt(rest) {
  for (let i = 0; i < rest.length; i++) {
    if (rest[i] === "--") return i + 1;
    if (!rest[i].startsWith("-") || rest[i] === "-") return i;
    if (CONFIG_VALUE.includes(rest[i])) i++;
  }
  return rest.length;
}

/** S11: whether a git call writes global or system git config. */
function writesMachineConfig(call) {
  if (call.sub !== "config") return false;
  const first = gitArgs(call.rest, CONFIG_VALUE).names[0];
  // The legacy form (no subcommand) reads no option after its key: every word from the key on is the key, a value or
  // a value pattern (`core.pager -R` writes `-R`; `user.name t --global` writes the clone's config). Probed with git.
  const legacy = !CONFIG_WRITE_SUBS.has(first) && !CONFIG_READ_SUBS.has(first);
  const at = legacy ? configKeyAt(call.rest) : call.rest.length;
  const options = call.rest.slice(0, at);
  const p = gitArgs(options, CONFIG_VALUE);
  const names = [...p.names, ...call.rest.slice(at)];
  const writes =
    CONFIG_WRITE_SUBS.has(first) ||
    (!CONFIG_READ_SUBS.has(first) && (p.has(...CONFIG_WRITES) || (!p.has(...CONFIG_READS) && names.length >= 2)));
  if (!writes) return false;
  if (p.has("--global", "--system")) return true;
  const files = [];
  options.forEach((a, i) => {
    if ((a === "-f" || a === "--file") && i + 1 < call.rest.length) files.push(call.rest[i + 1]);
    else if (a.startsWith("--file=")) files.push(a.slice("--file=".length));
  });
  return files.some((f) => isMachineConfig(f, call.loc));
}

/** `lang` is "PowerShell" or "Bash" (Monitor's commands run in Bash); only S6's reading of assignments differs. */
function evaluate(command, cwd, lang) {
  const body = stripBodies(command);
  const segs = tokenize(body);
  let denial = null;
  let question = null;
  const found = (d) => {
    if (d.decision === "deny") denial ??= d;
    else question ??= d;
  };
  const commitTargets = [];
  let dir = cwd;
  let head = null; // the first command of the current pipeline

  // S9: a command that names agy runs only as agy --version, --help or models; a headless run goes through run.mjs.
  if (namesAgy(command, body, segs) && !agyInfoOnly(segs)) found(deny(S9));

  for (const [at, seg] of segs.entries()) {
    const cmd = commandOf(seg.words);
    // A pipeline continues across | and across the parentheses of a script block or `(...).Method()`.
    if (seg.sep !== "|" && seg.sep !== "(" && seg.sep !== ")") head = cmd;
    else if (seg.sep === "(" && cmd && ["get-process", "gps"].includes(cmd.name)) head = cmd;
    if (!cmd) continue;
    const { name, args } = cmd;
    const lower = args.map((a) => a.toLowerCase());
    const plain = args.filter((a) => !a.startsWith("-"));

    // S1: killing by name
    if (name === "pkill" || name === "killall") found(deny(S1));
    else if (name === "taskkill" && args.some((a) => /^[/-]{1,2}im$/i.test(a))) found(deny(S1));
    else if (["stop-process", "spps", "kill"].includes(name)) {
      // `kill -n 9` is bash's signal flag, so for `kill` the name flag needs two letters.
      const byName = name === "kill" ? /^-(na(m(e)?)?|processname)(:|$)/i : /^-(n(a(m(e)?)?)?|processname)(:|$)/i;
      if (args.some((a) => byName.test(a))) found(deny(S1));
      else if (seg.sep === "|" && listsProcessesByName(head)) found(deny(S1));
    } else if (listsProcessesByName(head) && head !== cmd) {
      // (Get-Process x).Kill() and Get-Process x | ForEach-Object { $_.Kill() }
      const kills = name.startsWith(".kill") || args.some((a) => /\.kill\b/i.test(a));
      if (kills && (seg.sep === "|" || seg.sep === ")")) found(deny(S1));
    }

    // S2: recursive delete of a variable-built path
    if (REMOVE_ITEM.has(name) && args.some((a) => RM_FLAGS.test(a)) && args.some((a) => /[$`%]/.test(a))) {
      found(deny(S2));
    }

    // S4: credential files and the real StackADE token
    if (touchesSensitiveFile(name, args)) found(deny(S4));

    // S5: a test binary named like a real CLI
    if (["cp", "copy", "copy-item", "mv", "move", "move-item", "rename-item"].includes(name)) {
      if (args.some((a) => ["claude.exe", "codex.exe"].includes(lastSegment(a)))) found(deny(S5));
    }

    // S6: a start of the app without the whole scratch set; S6U: uninstall with consent, whatever the env. Both read
    // through the cargo-lock wrapper.
    const run = throughLock(cmd);
    if (startsApp(run, dir)) {
      if (startsOldApp(run, dir)) found(deny(S6OLD));
      else if (!scratchSet(lang === "PowerShell" ? psAssignments(body, at) : bashAssignments(segs, at))) found(deny(S6));
    }
    if (uninstallsWithConsent(run, dir, seg.sep === "|")) found(deny(S6U));

    // directory changes, for S6's cargo run in the app's crate and S8's commit folder
    if (["cd", "chdir", "set-location", "sl", "pushd", "push-location"].includes(name)) {
      const target = plain.find((a) => a.toLowerCase() !== "/d" && a !== "-");
      if (target && dir) dir = toAbs(target, dir);
    }

    // S8: a commit typed in the command is checked in this folder, which keeps its place across popd and expands
    // $HOME, where readGit gives up (#272's review); readGit adds the commits it reads in runners and scripts.
    if (name === "git") {
      const g = parseGitWords(args);
      if (g.sub === "commit") {
        let target = dir;
        for (const d of g.dirs) target = target ? toAbs(d, target) : toAbs(d);
        if (target) commitTargets.push(target);
      }
    }
  }

  // The git rules, on every git call the command makes, through runners and script files too (git-calls.mjs).
  const git = readGit(command, cwd, lang);
  // 2026-12-25: the owner took out the question asked here on git.problems (git the guard can't read). It stopped them
  // for harmless scratch scripts (`bash "$S/x.sh"`), and they accept that such a script may discard work unasked.
  for (const call of git.calls) {
    const { sub, rest } = call;
    const hasFlag = (re) => rest.some((a) => re.test(a));
    // S10: a discard can wipe uncommitted edits the owner or another agent left in the tree.
    if (treeDiscard(call)) found(deny(S10));
    // S11: global and system git config is shared by every repo on the PC.
    if (writesMachineConfig(call)) found(deny(S11));
    if (sub === "stash") {
      const opIdx = rest.findIndex((a) => !a.startsWith("-"));
      const op = opIdx < 0 ? "" : rest[opIdx].toLowerCase();
      const withMessage = hasFlag(/^(-m.*|--message(=.*)?)$/);
      if (op === "clear" || (op === "drop" && !rest.slice(opIdx + 1).some((a) => !a.startsWith("-")))) found(deny(S3D));
      else if (op === "pop" || op === "save" || ((op === "" || op === "push") && !withMessage)) found(deny(S3));
    } else if (sub === "push" && hasFlag(/^(--force(-with-lease(=.*)?)?|-[nvqud46]*f[nvqud46]*)$/)) found(ask(S7));
    else if (sub === "push" && (hasFlag(/^(--delete|-[nvqfu46]*d[nvqfu46]*)$/) || rest.some((a) => /^\+?:./.test(a)))) found(ask(S7));
    // SCOPE.md puts reset --hard and clean -f on its ask-first list, so they ask rather than refuse; reset --merge
    // drops staged work as --hard does.
    else if (sub === "reset" && (rest.includes("--hard") || rest.includes("--merge"))) found(ask(S7));
    else if (sub === "clean" && hasFlag(/^(--force|-[a-zA-Z]*f[a-zA-Z]*)$/)) found(ask(S7));
    else if (sub === "branch" && (hasFlag(/^-[a-zA-Z]*D[a-zA-Z]*$/) || (hasFlag(/^(--delete|-[a-zA-Z]*d[a-zA-Z]*)$/) && hasFlag(/^(--force|-[a-zA-Z]*f[a-zA-Z]*)$/)))) {
      found(ask(S7));
    } else if (sub === "commit" && call.loc !== UNKNOWN) commitTargets.push(call.loc);
  }

  // S8 last: it starts processes, so it runs only when nothing cheaper has already denied. Each folder is checked once.
  if (!denial) {
    for (const target of new Map(commitTargets.map((t) => [key(t), t])).values()) {
      if (rustNeedsFmt(target)) {
        found(deny(S8));
        break;
      }
    }
  }
  return denial ?? question;
}

runHook((input) => {
  if (!SHELL_TOOLS.has(input.tool_name)) return null;
  const command = input.tool_input?.command;
  if (typeof command !== "string" || !command.trim()) return null;
  const cwd = typeof input.cwd === "string" && input.cwd ? input.cwd : process.cwd();
  return evaluate(command, cwd, input.tool_name === "PowerShell" ? "PowerShell" : "Bash");
});

// PreToolUse guard for Bash and PowerShell, wired per agent with its role:
//   node .claude/hooks/git-guard.mjs builder | merger | scout | reviewer
// It refuses each git command outside the role's reach and names the role and the reason.
//
// builder:  every push; any checkout, restore, reset, stash, clean or plumbing that would discard changes in the tree
//           (the tree may hold another agent's or the owner's work). A branch switch, `checkout -b`, `restore --staged`,
//           a soft or mixed reset, `stash list|show` and `clean -n` pass, and so does `reset --hard <ref>` in a clean
//           tree whose commits are all on <ref>: a fresh worktree reset onto the integration branch.
// merger:   a commit, merge or other history change where main is checked out; a checkout or switch to main; a write
//           of main's ref; a push of main, every forced push, and every push but `git push [-u] origin <branch>`.
// scout:    the builder's discards, and every push but `git push [-u] origin research-<topic>`.
// reviewer: every git command that changes state (an allowlist of reads).
// Every role: a git alias set with -c or `git config`, and a subcommand git doesn't have (an alias), are refused,
// since the guard can't read what they run.
//
// It reads git run directly, by a path, through `bash -c`, `pwsh -c`, `cmd /c`, `iex`, `eval`, `Start-Process` and
// `xargs`/`find -exec`, so the obvious workaround after a refusal is refused too. It catches honest mistakes, not an
// agent set on getting round it: it is not a security boundary.
//
// Why it fails closed: an agent wired with this guard must not run git unchecked, so input it can't read, an unknown
// role or a crash of its own is a refusal. What it can't catch itself (node missing, a syntax error) the agent file's
// `onFailure: block` refuses.
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import { readInput, toAbs } from "./lib.mjs";
import { commandOf, stripBodies, tokenize } from "./shell-words.mjs";

const SHELL_TOOLS = new Set(["Bash", "PowerShell"]);
const ROLES = ["builder", "merger", "scout", "reviewer"];

// The reason beside each role's refusals.
const WHY = {
  builder:
    "a builder's branch reaches the remote only through the merger, and a discard can wipe work another agent or the owner left in the tree.",
  merger: "main changes only through a reviewed pull request, and a forced push can destroy another agent's commits.",
  scout:
    "a scout publishes only its research-* note branches, and a discard can wipe work another agent or the owner left in the tree.",
  reviewer: "a reviewer reads git and changes no repository.",
};

// Fail-closed reasons: each refuses because a git command could otherwise run unchecked.
const NO_ROLE =
  "The git guard was wired with no known role (builder, merger, scout or reviewer), so it refuses rather than let git run unchecked: fix the hook's argument.";
const NO_INPUT = "The git guard could not read its input, so it refuses rather than let a git command run unchecked.";
const CRASHED = (e) =>
  `The git guard failed (${e && e.message ? e.message : e}), so it refuses rather than let a git command run unchecked; report this to the lead.`;

const MAIN = new Set(["main", "master"]);
const UNKNOWN = Symbol("unknown folder");
const MAX_DEPTH = 4; // nested runners (`bash -c "pwsh -c ..."`) read this deep
const GIT_TIMEOUT = 5000; // one git call asking the repo's state

// Subcommands git ships. Anything else is an alias or an outside program the guard can't read.
const GIT_COMMANDS = new Set(
  (
    "add am annotate apply archive bisect blame branch bundle cat-file check-attr check-ignore check-mailmap " +
    "check-ref-format checkout checkout-index cherry cherry-pick citool clean clone column commit commit-graph " +
    "commit-tree config count-objects credential describe diagnose diff diff-files diff-index diff-tree difftool " +
    "fast-export fast-import fetch fetch-pack filter-branch fmt-merge-msg for-each-ref for-each-repo format-patch fsck " +
    "gc get-tar-commit-id grep gui hash-object help http-push index-pack init init-db instaweb interpret-trailers lfs " +
    "log ls-files ls-remote ls-tree mailinfo mailsplit maintenance merge merge-base merge-file merge-index merge-tree " +
    "mergetool mktag mktree multi-pack-index mv name-rev notes pack-objects pack-refs patch-id prune prune-packed pull " +
    "push range-diff read-tree rebase reflog remote repack replace request-pull rerere reset restore rev-list rev-parse " +
    "revert rm send-email send-pack shortlog show show-branch show-ref sparse-checkout stash status stripspace " +
    "submodule subtree switch symbolic-ref tag unpack-file unpack-objects update-index update-ref update-server-info " +
    "var verify-commit verify-pack verify-tag version whatchanged worktree write-tree"
  ).split(" "),
);

// git's global options that take the next word as their value.
const GLOBAL_VALUE = new Set(["--git-dir", "--work-tree", "--namespace", "--config-env", "--super-prefix", "--attr-source", "--exec-path"]);

// A reviewer's reads. Every other subcommand is refused, but for the read forms of the few in readForm().
const READS = new Set(
  (
    "status log show diff blame annotate grep ls-files ls-tree ls-remote rev-parse rev-list cat-file describe " +
    "shortlog merge-base for-each-ref show-ref show-branch name-rev count-objects check-ignore check-attr " +
    "check-ref-format check-mailmap whatchanged range-diff cherry var help version verify-commit verify-tag " +
    "diff-tree diff-files diff-index"
  ).split(" "),
);

const APPENDED = "\u0000appended"; // a word a runner (xargs, find -exec) adds at run time

// ---- reading the command -----------------------------------------------------------------------------------------

const toWords = (strings) => strings.map((t) => ({ t, q: false }));
const hasVariable = (s) => /[$%`]/.test(s);
const progName = (word) => word.replace(/\\/g, "/").split("/").pop().toLowerCase().replace(/\.exe$/, "");

/** A short flag cluster (`-fd`) holds the letter `c`. */
const shortHas = (a, c) => /^-[A-Za-z]+$/.test(a) && a.slice(1).includes(c);

/** git's global options, subcommand and the rest, from the words after `git`. */
function parseGitWords(args) {
  const dirs = [];
  const configs = [];
  let located = false;
  let i = 0;
  for (; i < args.length; i++) {
    const a = args[i];
    if (a === "-C") dirs.push(args[++i] ?? "");
    else if (a === "-c") configs.push(args[++i] ?? "");
    else if (GLOBAL_VALUE.has(a)) {
      if (a === "--config-env") configs.push(args[i + 1] ?? "");
      if (a === "--git-dir" || a === "--work-tree") located = true;
      i++;
    } else if (a.startsWith("--") && GLOBAL_VALUE.has(a.split("=")[0])) {
      const [name, value] = [a.split("=")[0], a.slice(a.indexOf("=") + 1)];
      if (name === "--config-env") configs.push(value);
      if (name === "--git-dir" || name === "--work-tree") located = true;
    } else if (!a.startsWith("-")) break;
  }
  return { dirs, configs, located, sub: (args[i] ?? "").toLowerCase(), rest: args.slice(i + 1) };
}

/** The folder a `cd` moves to, or UNKNOWN when it can't be read (a variable, `-`, no argument). */
function cdTarget(args, dir) {
  const target = args.find((a) => !a.startsWith("-") && a.toLowerCase() !== "/d");
  if (!target || hasVariable(target) || dir === UNKNOWN) return UNKNOWN;
  return toAbs(target, dir);
}

/**
 * Every git call a command makes, as `{ sub, rest, configs, loc }` (`loc`: the folder git acts in, or UNKNOWN), and the
 * problems met while reading it (a runner the guard can't read).
 */
function collect(text, cwd, envLocated) {
  const calls = [];
  const problems = [];
  const readText = (src, dir, depth) => {
    if (depth > MAX_DEPTH) {
      problems.push("a command nested deeper than the guard reads");
      return;
    }
    const body = stripBodies(src);
    let d = dir;
    for (const seg of tokenize(body)) {
      const cmd = commandOf(seg.words);
      if (!cmd) continue;
      if (["cd", "chdir", "set-location", "sl", "pushd", "push-location"].includes(cmd.name)) d = cdTarget(cmd.args, d);
      else if (["popd", "pop-location"].includes(cmd.name)) d = UNKNOWN;
      else readCall(cmd.name, cmd.args, d, depth, src, seg.sep === "|");
    }
  };
  const readCall = (name, args, d, depth, src, piped) => {
    if (name === "git") {
      const g = parseGitWords(args);
      let loc = g.located || envLocated ? UNKNOWN : d;
      for (const sub of g.dirs) loc = loc === UNKNOWN || hasVariable(sub) ? UNKNOWN : toAbs(sub, loc);
      calls.push({ sub: g.sub, rest: g.rest, configs: g.configs, loc });
      return;
    }
    if (name === "git-lfs") return readCall("git", ["lfs", ...args], d, depth, src, piped);
    // A PowerShell script block after a cmdlet (`ForEach-Object { git ... }`, `Invoke-Command -ScriptBlock { ... }`).
    const block = args.indexOf("{");
    if (block >= 0) {
      const inner = args.slice(block + 1).filter((a) => a !== "}");
      const cmd = commandOf(toWords(inner));
      if (cmd) readCall(cmd.name, cmd.args, d, depth + 1, src, piped);
    }
    // Wrappers that run the rest of their words as a command.
    if (["command", "exec", "builtin", "nice", "sudo", "wsl", "call", "start-job"].includes(name)) {
      const rest = args.filter((a, i) => !(i === 0 && a.startsWith("-")));
      const cmd = commandOf(toWords(rest));
      if (cmd) readCall(cmd.name, cmd.args, d, depth + 1, src, piped);
      return;
    }
    // Shells that take their script as an argument, or read it from stdin.
    if (["bash", "sh", "zsh", "dash", "ksh"].includes(name)) {
      const k = args.findIndex((a) => shortHas(a, "c"));
      if (k >= 0 && k + 1 < args.length) return readText(args[k + 1], d, depth + 1);
      if (!args.some((a) => !a.startsWith("-")) && mentionsGit(src)) problems.push(STDIN_SCRIPT);
      return;
    }
    if (["pwsh", "powershell"].includes(name)) {
      const k = args.findIndex((a) => /^-c(o(m(m(a(n(d)?)?)?)?)?)?$/i.test(a));
      if (k >= 0) return readText(args.slice(k + 1).join(" "), d, depth + 1);
      if (args.some((a) => /^-(e|ec|enc|encodedcommand)$/i.test(a)) && mentionsGit(src)) problems.push(ENCODED);
      else if (name === "powershell" && args.some((a) => !a.startsWith("-"))) readText(args.filter((a) => !a.startsWith("-")).join(" "), d, depth + 1);
      else if (!args.some((a) => /^-f(ile)?$/i.test(a)) && piped && mentionsGit(src)) problems.push(STDIN_SCRIPT);
      return;
    }
    if (name === "cmd") {
      const k = args.findIndex((a) => /^\/[ck]$/i.test(a));
      if (k >= 0) readText(args.slice(k + 1).join(" "), d, depth + 1);
      return;
    }
    if (["iex", "invoke-expression", "eval"].includes(name)) {
      readText(args.filter((a) => !/^-command$/i.test(a)).join(" "), d, depth + 1);
      return;
    }
    if (["start-process", "saps", "start"].includes(name)) {
      let file = null;
      const list = [];
      for (let i = 0; i < args.length; i++) {
        const a = args[i];
        if (/^-(filepath|path)$/i.test(a)) file = args[++i];
        else if (/^-(argumentlist|args)$/i.test(a)) list.push(args[++i] ?? "");
        else if (a.startsWith("-")) {
          if (/^-(workingdirectory|verb|windowstyle|redirectstandard\w+)$/i.test(a)) i++;
        } else if (file === null) file = a;
        else list.push(a);
      }
      if (file) {
        const cmd = commandOf(toWords([file, ...list.join(" ").split(/[\s,]+/).filter(Boolean)]));
        if (cmd) readCall(cmd.name, cmd.args, d, depth + 1, src, piped);
      }
      return;
    }
    // Runners that append words to the command they start.
    if (["xargs", "parallel", "find", "fd"].includes(name)) {
      const k = args.findIndex((a) => progName(a) === "git" || progName(a) === "git-lfs");
      if (k < 0) return;
      let tail = args.slice(k + 1);
      const end = tail.findIndex((a) => a === ";" || a === "+" || a === "\\;");
      if (end >= 0) tail = tail.slice(0, end);
      readCall(progName(args[k]), [...tail, APPENDED], d, depth + 1, src, piped);
    }
  };
  readText(text, cwd, 0);
  return { calls, problems };
}

const STDIN_SCRIPT = "a shell that reads its script from stdin, which the guard can't read; run git directly";
const ENCODED = "an encoded PowerShell command, which the guard can't read; run git directly";
const mentionsGit = (s) => /(^|[^\w.-])git(\.exe)?([^\w-]|$)/i.test(s);

// ---- reading git's arguments -------------------------------------------------------------------------------------

/** The positional words and the flags of a subcommand's arguments; `values` are flags whose value is the next word. */
function parts(args, values = []) {
  const names = [];
  const flags = [];
  let dashdash = -1;
  for (let i = 0; i < args.length; i++) {
    const a = args[i];
    if (a === "--") {
      dashdash = names.length;
      names.push(...args.slice(i + 1));
      break;
    }
    if (a.startsWith("-") && a.length > 1) {
      flags.push(a);
      if (values.includes(a)) i++;
    } else names.push(a);
  }
  const has = (...fs) => flags.some((f) => fs.includes(f.split("=")[0]));
  const short = (c) => flags.some((f) => shortHas(f, c));
  return { names, flags, has, short, paths: dashdash < 0 ? [] : names.slice(dashdash), dashdash };
}

const isMain = (ref) => MAIN.has(String(ref).toLowerCase().replace(/^refs\/heads\//, "").replace(/^heads\//, ""));
const PREVIOUS = /^(-|@\{-\d+\})$/;
const PLAIN_BRANCH = /^[\w.-]+(\/[\w.-]+)*$/;

// ---- asking git --------------------------------------------------------------------------------------------------

function git(loc, args) {
  if (loc === UNKNOWN || !fs.existsSync(loc)) return null;
  const r = spawnSync("git", ["-C", loc, ...args], { encoding: "utf8", timeout: GIT_TIMEOUT, windowsHide: true });
  if (r.error || r.status === null) return null;
  return r;
}

/** The branch checked out where git acts: its name, "" on a detached HEAD, or UNKNOWN. */
function branchAt(loc) {
  const r = git(loc, ["symbolic-ref", "-q", "--short", "HEAD"]);
  if (!r) return UNKNOWN;
  if (r.status === 0) return r.stdout.trim();
  return r.status === 1 ? "" : UNKNOWN;
}

/** Whether `reset --hard <target>` discards nothing: a clean tree whose commits are all on <target>. */
function discardsNothing(loc, target) {
  if (hasVariable(target)) return false;
  const status = git(loc, ["status", "--porcelain"]);
  if (!status || status.status !== 0 || status.stdout.trim()) return false;
  const ancestor = git(loc, ["merge-base", "--is-ancestor", "HEAD", target]);
  return Boolean(ancestor) && ancestor.status === 0;
}

// ---- the rules ---------------------------------------------------------------------------------------------------

/** Rules for every role: aliases and subcommands git doesn't have hide what runs. */
function aliasProblem(call) {
  if (call.configs.some((c) => /^alias\./i.test(c))) return "a git alias set with -c, which hides the command from the guard";
  if (call.sub === APPENDED) return "a git subcommand a runner adds at run time, which the guard can't read";
  if (call.sub && !GIT_COMMANDS.has(call.sub)) return `git ${call.sub}, which git doesn't have (an alias?), so the guard can't read it`;
  if (call.sub === "config") {
    const p = parts(call.rest, ["-f", "--file", "--blob", "--type", "--default", "--comment", "--value"]);
    const names = p.names[0] === "set" ? p.names.slice(1) : p.names;
    const reads = p.has("--get", "--get-all", "--get-regexp", "--list", "-l", "--unset", "--unset-all") || p.names[0] === "get";
    if (!reads && /^alias\./i.test(names[0] ?? "") && (names.length >= 2 || p.has("--add", "--replace-all"))) {
      return "setting a git alias, which hides the command from the guard";
    }
  }
  return null;
}

/** git calls that publish to a remote. */
function publishes(call) {
  const { sub, rest } = call;
  if (["push", "send-pack", "http-push"].includes(sub)) return true;
  const first = parts(rest, ["-P", "--prefix", "-m", "--message", "-b", "--branch"]).names[0];
  if (sub === "subtree") return first === "push";
  if (sub === "lfs") return first === "push" || first === "pre-push";
  return false;
}

const PUSH_PLAIN_FLAGS = new Set(["-u", "--set-upstream", "-q", "--quiet", "-v", "--verbose", "--progress", "--no-progress", "--porcelain"]);

/** One push form only: `git push [-u] origin <branch>`; `allow(branch)` gives the role's own problem with the branch. */
function pushProblem(call, form, allow) {
  if (call.sub !== "push") return `a push (git ${call.sub}); push only with ${form}`;
  const positional = [];
  let other = null;
  for (const a of call.rest) {
    const name = a.split("=")[0];
    if (!a.startsWith("-") || a === "-") positional.push(a);
    else if (["--force", "--force-with-lease", "--force-if-includes", "--mirror"].includes(name) || shortHas(a, "f")) return "a forced push";
    else if (["--all", "--branches", "--tags"].includes(name)) return `a push of every branch or tag (${name})`;
    else if (name === "--delete" || shortHas(a, "d")) return "deleting a remote branch";
    else if (!PUSH_PLAIN_FLAGS.has(a)) other ??= name;
  }
  for (const spec of positional.slice(1)) {
    if (spec.startsWith("+")) return "a forced push";
    if (spec.startsWith(":")) return "deleting a remote branch";
    if (spec.split(":").some(isMain)) return "a push of main";
  }
  if (other) return `a push with ${other}; push only with ${form}`;
  const branch = positional[1];
  if (positional.length !== 2 || positional[0] !== "origin" || !PLAIN_BRANCH.test(branch) || /^(refs\/|HEAD$|@$)/.test(branch)) {
    return `a push of ${positional.join(" ") || "the current branch"}; push only with ${form}`;
  }
  return allow(branch);
}

/** The builder's and the scout's discards: commands that can overwrite or drop changes in the tree. */
function discardProblem(call) {
  const { sub, rest, loc } = call;
  if (sub === "checkout") {
    const c = parts(rest, ["-b", "-B", "--orphan", "--pathspec-from-file", "--conflict"]);
    const creates = c.has("-b") || c.flags.some((f) => /^-b./.test(f));
    const forced = c.has("--force", "--patch", "-B", "--orphan", "--pathspec-from-file") || c.short("f") || c.short("p") || c.short("B");
    // `checkout -b <name> [<start>]` only starts a branch; anything else may overwrite files.
    if (creates && !forced && c.dashdash < 0 && c.names.length <= 1 && !c.names.includes(APPENDED)) return null;
    return "git checkout, which can overwrite files in the tree; change branch with git switch <branch>, start one with git switch -c <name>";
  }
  if (sub === "switch") {
    if (p(rest).has("--force", "--discard-changes", "--force-create", "--orphan") || p(rest).short("f") || p(rest).short("C")) {
      return "a forced git switch, which discards changes in the tree or resets a branch";
    }
    return null;
  }
  if (sub === "restore") {
    const r = p(rest, ["-s", "--source", "--pathspec-from-file"]);
    const staged = r.has("--staged") || r.short("S");
    const worktree = r.has("--worktree") || r.short("W");
    if (staged && !worktree) return null;
    return "git restore, which overwrites files in the tree; to unstage, use git restore --staged <path>";
  }
  if (sub === "reset") {
    const r = p(rest);
    if (!r.has("--hard", "--merge", "--keep")) return null;
    const target = r.names[0] ?? "HEAD";
    if (r.names.length <= 1 && discardsNothing(loc, target)) return null;
    return `git reset --hard, which would discard uncommitted work or commits that aren't on ${target}; it runs only in a clean tree whose commits are all on the target, such as a fresh worktree`;
  }
  if (sub === "stash") {
    const op = p(rest).names[0];
    if (op === "list" || op === "show") return null;
    return "git stash, which takes every change out of the tree, other people's too; commit your own work instead";
  }
  if (sub === "clean") {
    const r = p(rest, ["-e", "--exclude"]);
    if (r.has("--dry-run") || r.short("n")) return null;
    return "git clean, which deletes untracked files, other people's too";
  }
  if (sub === "checkout-index") return "git checkout-index, which overwrites files in the tree";
  if (sub === "read-tree" && (p(rest).has("--reset") || p(rest).short("u"))) return "git read-tree -u, which overwrites files in the tree";
  return null;
}
const p = (args, values) => parts(args, values);

function builderProblem(call) {
  if (publishes(call)) return `a push (git ${call.sub}); commit on your branch and report: the merger carries it`;
  return discardProblem(call);
}

const SCOUT_PUSH = "`git push [-u] origin research-<topic>`";
function scoutProblem(call) {
  if (publishes(call)) {
    return pushProblem(call, SCOUT_PUSH, (b) => (b.startsWith("research-") ? null : `a push of ${b}; a scout pushes only research-* branches`));
  }
  return discardProblem(call);
}

/** The reviewer: an allowlist of reads. */
function reviewerProblem(call) {
  const { sub, rest } = call;
  if (!sub || READS.has(sub) || readForm(sub, rest)) return null;
  return `a git command that changes state (git ${sub}); a reviewer only reads`;
}

function readForm(sub, rest) {
  if (sub === "branch") {
    const r = p(rest, ["--contains", "--no-contains", "--merged", "--no-merged", "--points-at", "--format", "--sort", "-u", "--set-upstream-to"]);
    const writes = r.has("-d", "-D", "--delete", "-m", "-M", "--move", "-c", "-C", "--copy", "-f", "--force", "-u", "--set-upstream-to", "--unset-upstream", "--edit-description") || ["d", "D", "m", "M", "c", "C", "f"].some((c) => r.short(c));
    const lists = r.has("-l", "--list", "--show-current", "--contains", "--no-contains", "--merged", "--no-merged", "--points-at");
    return !writes && (lists || r.names.length === 0);
  }
  if (sub === "tag") {
    const r = p(rest, ["--contains", "--no-contains", "--merged", "--no-merged", "--points-at", "--sort", "--format", "-m", "--message", "-F", "--file", "-u", "--local-user"]);
    const writes = r.has("-d", "--delete", "-a", "--annotate", "-s", "--sign", "-u", "--local-user", "-f", "--force", "-m", "--message", "-F", "--file", "-e", "--edit") || ["d", "a", "s", "f", "m", "F", "e"].some((c) => r.short(c));
    return !writes && (r.names.length === 0 || r.has("-l", "--list", "--contains", "--points-at", "-v", "--verify"));
  }
  const first = p(rest).names[0];
  if (sub === "stash") return first === "list" || first === "show";
  if (sub === "worktree") return first === "list";
  if (sub === "remote") return first === undefined || first === "show" || first === "get-url";
  if (sub === "reflog") return first === undefined || first === "show";
  if (sub === "config") {
    const r = p(rest, ["-f", "--file", "--blob", "--type", "--default"]);
    const writes = r.has("--unset", "--unset-all", "--add", "--replace-all", "--rename-section", "--remove-section", "-e", "--edit");
    return !writes && (r.has("--get", "--get-all", "--get-regexp", "--list", "-l") || first === "get" || first === "list" || r.names.length === 1);
  }
  if (sub === "notes") return first === undefined || first === "list" || first === "show";
  return false;
}

// The merger.
const MERGER_PUSH = "`git push [-u] origin <branch>`";
const HISTORY = new Set(["commit", "merge", "pull", "rebase", "cherry-pick", "revert", "am", "reset"]);
const UNKNOWN_BRANCH =
  "changing history where the guard can't tell the branch (a folder from a variable, `cd -`, --git-dir, GIT_DIR, a folder git can't read, or a branch move in the same command); run it on its own in the integration branch's checkout, with a plain path";

/** Whether a checkout or switch moves HEAD (a checkout of paths only restores files). */
function movesHead(call) {
  if (call.sub === "switch") return true;
  if (call.sub !== "checkout") return false;
  return p(call.rest, ["-b", "-B", "--orphan"]).paths.length === 0;
}

function mergerCallProblem(call) {
  const { sub, rest } = call;
  if (publishes(call)) return pushProblem(call, MERGER_PUSH, (b) => (isMain(b) ? "a push of main" : null));
  if (movesHead(call)) {
    const r = p(rest, ["-b", "-B", "--orphan", "-c", "-C", "--create", "--force-create"]);
    const named = [...r.names, ...r.flags.filter((f) => f.includes("=")).map((f) => f.split("=")[1])];
    // `-b main` and `-c main` create main; their value is the word after the flag.
    for (let i = 0; i < rest.length; i++) if (["-b", "-B", "--orphan", "-c", "-C", "--create", "--force-create"].includes(rest[i])) named.push(rest[i + 1] ?? "");
    if (named.some((n) => PREVIOUS.test(n))) return "switching to the previous branch (`-`, `@{-N}`), which the guard can't resolve; name the branch";
    if (named.some(hasVariable)) return "switching to a branch named by a variable, which the guard can't resolve; name the branch";
    if (named.some(isMain)) return "moving to main; the merger stays on the integration branch";
  }
  if (sub === "branch") {
    const r = p(rest, ["-u", "--set-upstream-to", "--contains", "--no-contains", "--merged", "--no-merged", "--points-at", "--format", "--sort"]);
    const renames = r.has("-m", "-M", "--move", "-c", "-C", "--copy", "-d", "-D", "--delete") || ["m", "M", "c", "C", "d", "D"].some((c) => r.short(c));
    const lists = r.has("-l", "--list", "--show-current", "--contains", "--no-contains", "--merged", "--no-merged", "--points-at");
    const written = renames ? r.names : lists ? [] : r.names.slice(0, 1);
    if (written.some(isMain)) return "moving main's ref (git branch)";
  }
  if (sub === "update-ref") {
    if (rest.includes("--stdin")) return "git update-ref --stdin, whose refs the guard can't see";
    const target = p(rest, ["-m"]).names[0] ?? "";
    if (isMain(target) || /^refs\/heads\/(main|master)$/i.test(target)) return `moving main's ref (git update-ref ${target})`;
  }
  if (sub === "rebase") {
    const r = p(rest, ["--onto", "-s", "--strategy", "-X", "--strategy-option", "-x", "--exec"]);
    const branch = r.has("--root") ? r.names[0] : r.names[1];
    if (branch && isMain(branch)) return "moving to main (git rebase checks it out first); the merger stays on the integration branch";
  }
  if (sub === "fetch" || sub === "pull") {
    for (const a of rest) if (!a.startsWith("-") && a.includes(":") && isMain(a.split(":").pop())) return `fetching into main (${a})`;
  }
  if (sub === "symbolic-ref") {
    const names = p(rest, ["-m"]).names;
    if (names.length >= 2 && isMain(names[1])) return "moving to main (git symbolic-ref); the merger stays on the integration branch";
  }
  return null;
}

function mergerProblem(calls) {
  for (const call of calls) {
    const problem = mergerCallProblem(call);
    if (problem) return problem;
  }
  const history = calls.filter((c) => HISTORY.has(c.sub) || (c.sub === "stash" && p(c.rest).names[0] === "pop"));
  if (!history.length) return null;
  // The branch is read before the command runs, so after a branch move in it the guard can't tell where a commit lands.
  if (calls.some(movesHead)) return UNKNOWN_BRANCH;
  for (const call of history) {
    const branch = branchAt(call.loc);
    if (branch === UNKNOWN) return UNKNOWN_BRANCH;
    if (isMain(branch)) return `git ${call.sub} on main, the branch checked out where git acts; work in the integration branch's checkout`;
  }
  return null;
}

const PER_CALL = { builder: builderProblem, scout: scoutProblem, reviewer: reviewerProblem };

function evaluate(role, command, cwd) {
  const envLocated = /(\$env:|\b)GIT_(DIR|WORK_TREE|COMMON_DIR)\s*=/i.test(command);
  const { calls, problems } = collect(command, cwd, envLocated);
  if (problems.length) return problems[0];
  for (const call of calls) {
    const problem = aliasProblem(call);
    if (problem) return problem;
  }
  if (role === "merger") return mergerProblem(calls);
  for (const call of calls) {
    const problem = PER_CALL[role](call);
    if (problem) return problem;
  }
  return null;
}

// ---- the hook ----------------------------------------------------------------------------------------------------

function emitDeny(reason) {
  const out = { hookSpecificOutput: { hookEventName: "PreToolUse", permissionDecision: "deny", permissionDecisionReason: reason } };
  process.stdout.write(JSON.stringify(out));
}

function main() {
  const role = process.argv[2];
  if (!ROLES.includes(role)) return emitDeny(NO_ROLE);
  const input = readInput();
  if (!input) return emitDeny(NO_INPUT);
  if (!SHELL_TOOLS.has(input.tool_name)) return;
  const command = input.tool_input?.command;
  if (typeof command !== "string") return emitDeny(NO_INPUT);
  if (!command.trim()) return;
  const cwd = typeof input.cwd === "string" && input.cwd ? input.cwd : process.cwd();
  const problem = evaluate(role, command, cwd);
  if (problem) {
    emitDeny(`Refused by the git guard (${role}): ${problem}. Why: ${WHY[role]} If you need the command itself, report it; don't route around the guard.`);
  }
}

try {
  main();
} catch (e) {
  // fail closed: a crash must not let a git command through unchecked
  emitDeny(CRASHED(e));
}

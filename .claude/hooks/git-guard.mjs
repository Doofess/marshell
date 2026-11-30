// PreToolUse guard for Bash and PowerShell, wired per agent with its role:
//   node .claude/hooks/git-guard.mjs builder | merger | scout | reviewer
// It refuses each git command outside the role's reach and names the role and the reason.
//
// builder:  every push; any checkout, restore, reset, stash, clean or plumbing that would discard changes in the tree
//           (the tree may hold another agent's or the owner's work). A branch switch, `checkout -b`, `restore --staged`,
//           a soft or mixed reset, `stash list|show` and `clean -n` pass, and so does `reset --hard <ref>` in a clean
//           tree whose commits are all on <ref>: a fresh worktree reset onto the integration branch.
// merger:   a commit, merge or other history change where main is checked out; a checkout or switch to main; a write
//           of main's ref; a push of main, every forced push, and every push but `git push [-u] origin <branch>`;
//           every `git worktree` but `list` (the lead removes builder worktrees after the PR merges).
// scout:    the builder's discards, and every push but `git push [-u] origin research-<topic>`.
// reviewer: every git command that changes state (an allowlist of reads).
// Every role: a git alias set with -c or `git config`, and a subcommand git doesn't have (an alias), are refused,
// since the guard can't read what they run.
// gh: the builder, scout and reviewer only read (issue view|list, pr view|list|diff|checks, repo view, label list,
// gh api with GET and no fields); the merger gets no gh at all (the owner's decision, 2026-11-30).
//
// It reads git run directly, by a path, through `bash -c`, `pwsh -c`, `cmd /c`, `iex`, `eval`, `Start-Process` and
// `xargs`/`find -exec`, so the obvious workaround after a refusal is refused too. It catches honest mistakes, not an
// agent set on getting round it: it is not a security boundary.
//
// Why it fails closed: an agent wired with this guard must not run git unchecked, so input it can't read, an unknown
// role, a helper module that fails to load (imported inside the try at the end) or a crash of its own is a refusal.
// What it can't catch itself (node missing, a syntax error in this file) the agent file's `onFailure: block` refuses.
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

// Set from lib.mjs and shell-words.mjs inside the hook's try, so a load failure is a refusal.
let readInput, toAbs, commandOf, stripBodies, tokenize;

const SHELL_TOOLS = new Set(["Bash", "PowerShell"]);
const ROLES = ["builder", "merger", "scout", "reviewer"];

// The reason beside each role's refusals.
const WHY = {
  builder:
    "a builder's branch reaches the remote only through the merger, a discard can wipe work another agent or the owner left in the tree, and writes to GitHub are the lead's.",
  merger:
    "main changes only through a reviewed pull request, a forced push can destroy another agent's commits, and GitHub is the lead's.",
  scout:
    "a scout publishes only its research-* note branches, a discard can wipe work another agent or the owner left in the tree, and writes to GitHub are the lead's.",
  reviewer: "a reviewer reads git and GitHub and changes neither.",
};

// Fail-closed reasons: each refuses because a git command could otherwise run unchecked.
const NO_ROLE =
  "The git guard was wired with no known role (builder, merger, scout or reviewer), so it refuses rather than let git run unchecked: fix the hook's argument.";
const NO_INPUT = "The git guard could not read its input, so it refuses rather than let a git command run unchecked.";
const CRASHED = (e) =>
  `The git guard failed (${String(e && e.message ? e.message : e).replace(/\s+/g, " ")}), so it refuses rather than let a git command run unchecked; report this to the lead.`;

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
    "revert rm send-email send-pack shortlog show show-branch show-ref sparse-checkout stage stash status stripspace " +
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
function collect(text, cwd, envLocated, tool) {
  const calls = [];
  const ghCalls = []; // each gh call's words after `gh`
  const problems = [];
  // `lang` is the language the text is in (Bash, PowerShell or cmd), which says what quotes, escapes and substitutes.
  const readText = (src, dir, depth, lang = tool) => {
    if (depth > MAX_DEPTH) {
      problems.push("a command nested deeper than the guard reads");
      return;
    }
    const body = stripBodies(src);
    // `$(...)` and Bash backticks run their command wherever they stand, inside double quotes too.
    for (const s of substitutions(body, lang)) {
      if (s.program) problems.push(SUBSTITUTED_PROGRAM);
      readText(s.inner, dir, depth + 1, lang);
    }
    // A file's text fed to a runner (`iex (Get-Content x)`, `eval "$(cat x)"`, `bash -c "$(cat x)"`) is read as a script.
    for (const m of body.matchAll(FED)) {
      // Only a runner standing as a command word feeds a script; one named in quoted text is prose.
      if (quotedAt(body, m.index + /^[\s;&|({]?/.exec(m[0])[0].length, lang)) continue;
      const reader = commandOf(tokenize(m[1])[0]?.words ?? []);
      if (reader && READERS.has(reader.name)) for (const f of reader.args.filter((a) => !a.startsWith("-"))) readScript(f, dir, depth);
    }
    let d = dir;
    let prev = null; // the command before a `|`, which feeds the next one's stdin
    for (const seg of tokenize(body)) {
      const cmd = commandOf(seg.words);
      const stdin = seg.sep === "|" ? prev : null;
      prev = cmd;
      if (!cmd) continue;
      if (["cd", "chdir", "set-location", "sl", "pushd", "push-location"].includes(cmd.name)) d = cdTarget(cmd.args, d);
      else if (["popd", "pop-location"].includes(cmd.name)) d = UNKNOWN;
      else readCall(cmd, d, depth, src, stdin, lang);
    }
  };
  /** A script file a shell runs, read as if its commands were typed, in its extension's language; refused when it can't be read. */
  const readScript = (file, d, depth) => {
    if (!file || hasVariable(file) || (d === UNKNOWN && !/^([a-z]:)?[\\/]/i.test(file))) {
      problems.push(UNREADABLE_SCRIPT(file || "from stdin"));
      return;
    }
    let content;
    try {
      const abs = toAbs(file, d === UNKNOWN ? undefined : d);
      if (fs.statSync(abs).size > MAX_SCRIPT) throw new Error("too large");
      content = fs.readFileSync(abs, "utf8");
    } catch {
      problems.push(UNREADABLE_SCRIPT(file));
      return;
    }
    const lang = /\.ps(m?)1$/i.test(file) ? "PowerShell" : /\.(cmd|bat)$/i.test(file) ? "cmd" : "Bash";
    // A PowerShell `<# ... #>` block is help text, not commands.
    readText(lang === "PowerShell" ? content.replace(/<#[\s\S]*?#>/g, "") : content, d, depth + 1, lang);
  };
  /** What a runner reading stdin runs: a file `cat` or `Get-Content` feeds it, text `echo` feeds it, or a string literal. */
  const readStdin = (stdin, d, depth, src, lang) => {
    if (stdin && READERS.has(stdin.name)) {
      for (const f of stdin.args.filter((a) => !a.startsWith("-"))) readScript(f, d, depth);
    } else if (stdin && ["echo", "printf", "write-output", "write-host"].includes(stdin.name)) {
      readText(stdin.args.filter((a) => !a.startsWith("-")).join(" "), d, depth + 1, lang);
    } else if (stdin && stdin.quoted && !stdin.args.length) {
      readText(stdin.word, d, depth + 1, lang);
    } else if (stdin || mentionsGit(src)) problems.push(STDIN_SCRIPT);
  };
  const readCall = (cmd, d, depth, src, stdin, lang) => {
    const { name, args } = cmd;
    const again = (words) => {
      const inner = commandOf(toWords(words));
      if (inner) readCall(inner, d, depth + 1, src, stdin, lang);
    };
    if (name === "git") {
      const g = parseGitWords(args);
      let loc = g.located || envLocated ? UNKNOWN : d;
      for (const sub of g.dirs) loc = loc === UNKNOWN || hasVariable(sub) ? UNKNOWN : toAbs(sub, loc);
      calls.push({ sub: g.sub, rest: g.rest, configs: g.configs, loc });
      return;
    }
    if (name === "git-lfs") return again(["git", "lfs", ...args]);
    if (name === "gh") return ghCalls.push(args);
    // A script run by its path (`./x.sh`, `& ./x.ps1`), or sourced (`. ./x.ps1`, `source x.sh`). A bare name
    // (`pnpm.cmd`) is a program found on PATH, not a file here.
    const scriptPath = /[\\/]/.test(cmd.word) && (/\.(sh|bash|ps1|cmd|bat)$/.test(name) || isShebangScript(cmd.word, d));
    if (scriptPath) return readScript(cmd.word, d, depth);
    if (name === "." || name === "source") return readScript(args[0], d, depth);
    // A PowerShell script block after a cmdlet (`ForEach-Object { git ... }`, `Invoke-Command -ScriptBlock { ... }`).
    const block = args.indexOf("{");
    if (block >= 0) again(args.slice(block + 1).filter((a) => a !== "}"));
    // Wrappers that run the rest of their words as a command.
    if (["command", "exec", "builtin", "nice", "sudo", "wsl", "call", "start-job"].includes(name)) {
      return again(args.filter((a, i) => !(i === 0 && a.startsWith("-"))));
    }
    // Shells that take their script as an argument, as a file, or from stdin.
    if (["bash", "sh", "zsh", "dash", "ksh"].includes(name)) {
      const k = args.findIndex((a) => shortHas(a, "c"));
      if (k >= 0 && k + 1 < args.length) return readText(args[k + 1], d, depth + 1, "Bash");
      const redirect = args.findIndex((a) => a.startsWith("<") && !a.startsWith("<<"));
      if (redirect >= 0) return readScript(args[redirect] === "<" ? args[redirect + 1] : args[redirect].slice(1), d, depth);
      const file = args.find((a, i) => !a.startsWith("-") && !a.startsWith("<<") && !["-o", "-O", "+O", "--rcfile", "--init-file"].includes(args[i - 1]));
      if (file) return readScript(file, d, depth);
      // Only a pipe or a heredoc feeds it a script; flags alone (`bash --version`) run none.
      if (stdin || args.some((a) => a.startsWith("<<"))) readStdin(stdin, d, depth, src, "Bash");
      return;
    }
    if (["pwsh", "powershell"].includes(name)) {
      // An encoded command can't be read at all, so it is refused whatever it holds.
      if (args.some((a) => ENCODED_FLAG.test(a))) return problems.push(ENCODED);
      const f = args.findIndex((a) => /^-f(i(l(e)?)?)?$/i.test(a));
      if (f >= 0) return readScript(args[f + 1], d, depth);
      const k = args.findIndex((a) => /^-c(o(m(m(a(n(d)?)?)?)?)?)?$/i.test(a));
      if (k >= 0 && args[k + 1] === "-") return readStdin(stdin, d, depth, src, "PowerShell");
      if (k >= 0) return readText(args.slice(k + 1).join(" "), d, depth + 1, "PowerShell");
      const positional = args.filter((a, i) => !a.startsWith("-") && !PWSH_VALUE.test(args[i - 1] ?? ""));
      // pwsh takes a bare word as a script file; Windows PowerShell takes it as a command.
      if (positional.length && name === "pwsh") return readScript(positional[0], d, depth);
      if (positional.length) return readText(positional.join(" "), d, depth + 1, "PowerShell");
      if (stdin) return readStdin(stdin, d, depth, src, "PowerShell");
      return;
    }
    if (name === "cmd") {
      const k = args.findIndex((a) => /^\/[ck]$/i.test(a));
      if (k >= 0) readText(args.slice(k + 1).join(" "), d, depth + 1, "cmd");
      return;
    }
    if (["iex", "invoke-expression", "eval"].includes(name)) {
      const runs = name === "eval" ? "Bash" : "PowerShell";
      const text = args.filter((a) => !/^-command$/i.test(a)).join(" ");
      if (text.trim()) readText(text, d, depth + 1, runs);
      else if (stdin) readStdin(stdin, d, depth, src, runs);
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
      if (file) again([file, ...list.join(" ").split(/[\s,]+/).filter(Boolean)]);
      return;
    }
    // Runners that append words to the command they start.
    if (["xargs", "parallel", "find", "fd"].includes(name)) {
      const k = args.findIndex((a) => ["git", "git-lfs", "gh"].includes(progName(a)));
      if (k < 0) return;
      let tail = args.slice(k + 1);
      const end = tail.findIndex((a) => a === ";" || a === "+" || a === "\\;");
      if (end >= 0) tail = tail.slice(0, end);
      again([args[k], ...tail, APPENDED]);
    }
  };
  readText(text, cwd, 0);
  return { calls, ghCalls, problems };
}

const STDIN_SCRIPT = "a shell that reads its script from stdin, which the guard can't read; run git directly";
const ENCODED = "an encoded PowerShell command, which the guard can't read; run git directly";
// pwsh options whose value is the next word, not a script or a command.
const PWSH_VALUE = /^-(executionpolicy|ep|ex|workingdirectory|wd|outputformat|of|o|inputformat|if|windowstyle|w|configurationname|config|settingsfile|custompipename|version|v)$/i;
const ENCODED_FLAG =/^-(ec|e(n(c(o(d(e(d(c(o(m(m(a(n(d)?)?)?)?)?)?)?)?)?)?)?)?)?)(:.*)?$/i;
const UNREADABLE_SCRIPT = (file) => `a script the guard can't read (${file}), so it can't tell what git it runs`;
const SUBSTITUTED_PROGRAM = "a program named by a substitution (`$(...)` or backticks), which the guard can't read; run git by name";
const MAX_SCRIPT = 1024 * 1024; // a script bigger than this is no script the guard reads
// Commands that print a file, so what they feed a runner is that file's text.
const READERS = new Set(["cat", "type", "get-content", "gc"]);
// A runner given a file's text in parentheses: `iex (Get-Content x)`, `eval "$(cat x)"`, `bash -c "$(cat x)"`.
const FED = /(?:^|[\s;&|({])(?:iex|invoke-expression|eval|(?:ba|z|da|k)?sh\s+-\w*c|pwsh\s+-c(?:ommand)?|powershell\s+-c(?:ommand)?)\s+["']?\$?\(([^()]*)\)/gi;
const mentionsGit = (s) => /(^|[^\w.-])git(\.exe)?([^\w-]|$)/i.test(s);

/** Whether a `./x` or `.\x` program with no extension is a script: its file starts with `#!`. */
function isShebangScript(word, d) {
  if (!/^\.{1,2}[\\/]/.test(word) || /\.\w+$/.test(word) || d === UNKNOWN) return false;
  try {
    const fd = fs.openSync(toAbs(word, d), "r");
    const head = Buffer.alloc(2);
    fs.readSync(fd, head, 0, 2, 0);
    fs.closeSync(fd);
    return head.toString() === "#!";
  } catch {
    return false;
  }
}

/**
 * The command substitutions in a command: `$(...)` (Bash and PowerShell) and backticks (Bash), outside single quotes,
 * as `{ inner, program }`; `program` when the substitution stands where a program does and has arguments after it.
 */
function substitutions(body, lang) {
  const out = [];
  let quote = null;
  const add = (start, end, inner) => {
    const before = body.slice(0, start);
    const program = !quote && /(^|[;&|({\n]|\b(then|do|else|elif|if|while|until|time|nohup))\s*$/.test(before) && /^[ \t]+[^\s;&|)#]/.test(body.slice(end));
    out.push({ inner, program });
  };
  for (let i = 0; i < body.length; i++) {
    const c = body[i];
    if (quote === "'") {
      if (c === "'") quote = null;
    } else if ((c === "\\" && lang === "Bash") || (c === "`" && lang === "PowerShell")) i++;
    else if (c === '"') quote = quote ? null : '"';
    else if (c === "'" && !quote) quote = "'"; // inside double quotes a ' is only a character
    else if (c === "$" && body[i + 1] === "(") {
      const j = closingParen(body, i + 1);
      add(i, j + 1, body.slice(i + 2, j));
      i = j;
    } else if (c === "`" && lang === "Bash") {
      const j = body.indexOf("`", i + 1);
      if (j < 0) break;
      add(i, j + 1, body.slice(i + 1, j));
      i = j;
    }
  }
  return out;
}

/** Whether position `at` in `s` lies inside single or double quotes. */
function quotedAt(s, at, lang) {
  let quote = null;
  for (let i = 0; i < at; i++) {
    const c = s[i];
    if (quote === "'") {
      if (c === "'") quote = null;
    } else if ((c === "\\" && lang === "Bash") || (c === "`" && lang === "PowerShell")) i++;
    else if (c === '"') quote = quote ? null : '"';
    else if (c === "'" && !quote) quote = "'";
  }
  return quote !== null;
}

/** The index of the `)` that closes the `(` at `open`, past quoted text; the end of `s` when none does. */
function closingParen(s, open) {
  let depth = 0;
  for (let j = open; j < s.length; j++) {
    const c = s[j];
    if (c === "'" || c === '"') {
      const k = s.indexOf(c, j + 1);
      if (k < 0) return s.length;
      j = k;
    } else if (c === "(") depth++;
    else if (c === ")" && --depth === 0) return j;
  }
  return s.length;
}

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

/**
 * Whether `reset --hard <target>` discards nothing: a clean tree whose commits are all on <target>, or all reachable
 * from a ref other than the branch checked out (main, origin/*, another branch or a tag), so none is lost.
 */
function discardsNothing(loc, target) {
  if (hasVariable(target)) return false;
  const status = git(loc, ["status", "--porcelain"]);
  if (!status || status.status !== 0 || status.stdout.trim()) return false;
  const ancestor = git(loc, ["merge-base", "--is-ancestor", "HEAD", target]);
  if (ancestor && ancestor.status === 0) return true;
  const branch = branchAt(loc);
  if (branch === UNKNOWN) return false;
  const exclude = branch ? [`--exclude=${branch}`] : [];
  const own = git(loc, ["rev-list", "HEAD", "--not", ...exclude, "--branches", "--remotes", "--tags"]);
  return Boolean(own) && own.status === 0 && !own.stdout.trim();
}

/** Whether `name` names a local branch or a remote-tracking branch (`origin/x`, or `x` that checkout creates from it). */
function isBranch(loc, name) {
  if (!name || hasVariable(name) || name.startsWith("-")) return false;
  const r = git(loc, ["for-each-ref", "--format=%(refname)", "refs/heads/", "refs/remotes/"]);
  if (!r || r.status !== 0) return false;
  return r.stdout
    .split(/\r?\n/)
    .some((ref) => ref === `refs/heads/${name}` || ref === `refs/remotes/${name}` || (ref.startsWith("refs/remotes/") && ref.split("/").slice(3).join("/") === name));
}

/** Whether `name` names a tag; UNKNOWN when the folder can't be read. */
function isTag(loc, name) {
  if (loc === UNKNOWN) return UNKNOWN;
  const r = git(loc, ["show-ref", "--verify", "--quiet", `refs/tags/${name}`]);
  return Boolean(r) && r.status === 0;
}

/** Whether a merge is in progress and every name is a file git lists as unmerged (no `.`, folder, glob or magic). */
function onlyConflicted(loc, names) {
  const merging = git(loc, ["rev-parse", "-q", "--verify", "MERGE_HEAD"]);
  if (!merging || merging.status !== 0) return false;
  const prefix = git(loc, ["rev-parse", "--show-prefix"]);
  const unmerged = git(loc, ["diff", "--name-only", "--diff-filter=U"]);
  if (!prefix || prefix.status !== 0 || !unmerged || unmerged.status !== 0) return false;
  const conflicted = new Set(unmerged.stdout.split(/\r?\n/).filter(Boolean));
  return names.every((n) => {
    if (n === APPENDED || hasVariable(n) || /[*?[\]:]/.test(n)) return false;
    return conflicted.has(path.posix.normalize(prefix.stdout.trim() + n.replace(/\\/g, "/")));
  });
}

const pathExists = (loc, name) => loc !== UNKNOWN && fs.existsSync(toAbs(name, loc));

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

/**
 * One push form only: `git push [-u] origin <branch>`, a branch and never a tag (a tag push starts the release
 * workflow); `allow(branch)` gives the role's own problem with the branch.
 */
function pushProblem(call, form, allow) {
  if (call.sub !== "push") return `a push (git ${call.sub}); push only with ${form}`;
  const positional = [];
  let other = null;
  for (const a of call.rest) {
    const name = a.split("=")[0];
    if (!a.startsWith("-") || a === "-") positional.push(a);
    else if (name === "--mirror") return "a mirror push, which pushes every ref, tags too";
    else if (["--tags", "--follow-tags"].includes(name)) return `a push of tags (${name}), which starts the release workflow`;
    else if (["--force", "--force-with-lease", "--force-if-includes"].includes(name) || shortHas(a, "f")) return "a forced push";
    else if (["--all", "--branches"].includes(name)) return `a push of every branch (${name})`;
    else if (name === "--delete" || shortHas(a, "d")) return "deleting a remote branch";
    else if (!PUSH_PLAIN_FLAGS.has(a)) other ??= name;
  }
  for (const spec of positional.slice(1)) {
    if (spec.startsWith("+")) return "a forced push";
    if (spec.startsWith(":")) return "deleting a remote branch";
    if (spec.split(":").some((s) => /^refs\/tags\//i.test(s))) return `a push of a tag (${spec}), which starts the release workflow`;
    if (spec.split(":").some(isMain)) return "a push of main";
  }
  if (other) return `a push with ${other}; push only with ${form}`;
  const branch = positional[1];
  if (positional.length !== 2 || positional[0] !== "origin" || !PLAIN_BRANCH.test(branch) || /^(refs\/|HEAD$|@$)/.test(branch)) {
    return `a push of ${positional.join(" ") || "the current branch"}; push only with ${form}`;
  }
  const tag = isTag(call.loc, branch);
  if (tag === UNKNOWN) return `a push from a folder the guard can't read, so it can't tell whether ${branch} is a tag; push from the checkout, with a plain path`;
  if (tag) return `a push of a tag (${branch}), which starts the release workflow`;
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
    // `checkout <branch>` and `checkout -t <remote>/<branch>` only switch, as long as the name is no path too.
    const [name] = c.names;
    if (!creates && !forced && c.dashdash < 0 && c.names.length === 1 && isBranch(loc, name) && !pathExists(loc, name)) return null;
    // `checkout --ours|--theirs <path>` picks a side of a conflict: only conflicted files, never `.` or a folder.
    if (c.has("--ours", "--theirs") && !forced && c.names.length > 0 && onlyConflicted(loc, c.names)) return null;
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
    return `git reset --hard, which would discard uncommitted work or commits that are on no other branch; it runs only in a clean tree whose commits are all on ${target} or another ref, such as a fresh worktree. To start from ${target} without discarding anything, use git switch -c <name> <ref>`;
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
  if (sub === "worktree") {
    const op = p(rest, ["-b", "-B", "--reason", "--expire"]).names[0];
    if (op === "remove") return "git worktree remove, which deletes a worktree and any work left in it, another agent's too";
    if (op === "prune") return "git worktree prune, which drops the records of other worktrees";
  }
  if (sub === "update-ref") return "git update-ref, which moves a branch's ref under whoever works on it";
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
  if (sub === "update-ref") return "git update-ref, which moves a ref outside a merge; the merger moves the integration branch only by merging";
  // Why: the lead removes builder worktrees after the PR merges, and a review fix resumes the builder in its own.
  if (sub === "worktree" && p(rest, ["-b", "-B", "--reason", "--expire"]).names[0] !== "list") {
    return "git worktree, which the merger only lists: the lead removes builder worktrees after the PR merges, and a review fix resumes the builder in its own";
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

// gh is read-only for the builder, scout and reviewer (the owner's decision, 2026-11-30): these reads only, since a
// list of reads stays right when gh adds a new write. The merger gets no gh at all.
const GH_READS = new Set(["issue view", "issue list", "pr view", "pr list", "pr diff", "pr checks", "repo view", "label list"]);
const GH_VALUE = new Set(["-R", "--repo", "--hostname"]);

/** Why a gh call is refused, or null for a read. */
function ghProblem(role, args) {
  const shown = ["gh", ...args.filter((a) => a !== APPENDED)].join(" ");
  if (role === "merger") return `a gh command (${shown}); the merger uses no gh`;
  const words = [];
  for (let i = 0; i < args.length && words.length < 2; i++) {
    if (GH_VALUE.has(args[i])) i++;
    else if (!args[i].startsWith("-")) words.push(args[i]);
  }
  const [group, verb] = words;
  if (group === "api") return ghApiProblem(args.slice(args.indexOf("api") + 1), shown);
  if (group && verb && verb !== APPENDED && GH_READS.has(`${group} ${verb}`)) return null;
  const what = group && group !== APPENDED ? `gh ${group}${verb && verb !== APPENDED ? ` ${verb}` : ""}` : "gh with no command the guard can read";
  return `${what}, which is no gh read; gh is read-only here (issue view|list, pr view|list|diff|checks, repo view, label list, api with GET)`;
}

/** `gh api` reads only with GET: no other -X/--method, and no field or --input, which make gh send POST. */
function ghApiProblem(args, shown) {
  let method = null;
  let field = null;
  for (let i = 0; i < args.length; i++) {
    const a = args[i];
    if (a === "-X" || a === "--method") method = args[++i] ?? "";
    else if (a.startsWith("--method=")) method = a.slice("--method=".length);
    else if (/^-X./.test(a)) method = a.slice(2);
    else if (a.split("=")[0] === "--input") return `gh api with --input (${shown}), which sends a request body; gh api reads with GET only`;
    else if (/^(-[fF]|--field|--raw-field)(=|$)/.test(a) || /^-[fF]./.test(a)) field ??= a.split("=")[0].slice(0, a.startsWith("--") ? undefined : 2);
  }
  if (method !== null && method.toUpperCase() !== "GET") return `gh api with -X ${method} (${shown}), a GitHub write; gh api reads with GET only`;
  // With fields gh sends POST, unless GET is explicit: then the fields go as query parameters.
  if (field && method === null) return `gh api with ${field} and no -X GET (${shown}), which makes gh send POST; add -X GET to read`;
  const endpoint = args.find((a, i) => !a.startsWith("-") && !["-X", "--method", "-H", "--header", "-q", "--jq", "-t", "--template", "-p", "--preview", "--hostname", "--cache"].includes(args[i - 1]));
  if (!endpoint || endpoint === APPENDED) return `gh api with no endpoint the guard can read (${shown})`;
  if (/^(https?:\/\/[^/]+\/(api\/)?)?graphql\/?$/i.test(endpoint)) return `gh api graphql (${shown}), which gh sends as POST; read with gh api and GET`;
  return null;
}

const PER_CALL = { builder: builderProblem, scout: scoutProblem, reviewer: reviewerProblem };

function evaluate(role, command, cwd, tool) {
  const envLocated = /(\$env:|\b)GIT_(DIR|WORK_TREE|COMMON_DIR)\s*=/i.test(command);
  const { calls, ghCalls, problems } = collect(command, cwd, envLocated, tool);
  if (problems.length) return problems[0];
  for (const args of ghCalls) {
    const problem = ghProblem(role, args);
    if (problem) return problem;
  }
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
  // No tool name means the guard can't tell a shell call from another tool's, so it refuses.
  if (!input || typeof input.tool_name !== "string") return emitDeny(NO_INPUT);
  if (!SHELL_TOOLS.has(input.tool_name)) return;
  const command = input.tool_input?.command;
  if (typeof command !== "string") return emitDeny(NO_INPUT);
  if (!command.trim()) return;
  const cwd = typeof input.cwd === "string" && input.cwd ? input.cwd : process.cwd();
  const problem = evaluate(role, command, cwd, input.tool_name);
  if (problem) {
    emitDeny(`Refused by the git guard (${role}): ${problem}. Why: ${WHY[role]} If you need the command itself, report it; don't route around the guard.`);
  }
}

try {
  ({ readInput, toAbs } = await import("./lib.mjs"));
  ({ commandOf, stripBodies, tokenize } = await import("./shell-words.mjs"));
  main();
} catch (e) {
  // fail closed: a crash must not let a git command through unchecked
  emitDeny(CRASHED(e));
}

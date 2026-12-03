// Reading the git calls a shell command makes, for the guards: git run directly, by a path, through `bash -c`,
// `pwsh -c`, `cmd /c`, `iex`, `eval`, `Start-Process`, `xargs`/`find -exec` and script files, so the obvious workaround
// after a refusal is read too. Shared by git-guard.mjs (each role's git) and guard-shell.mjs (every session's), so the
// two read git one way. It catches honest mistakes, not an agent set on getting round it: it is not a security boundary.
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { toAbs } from "./lib.mjs";
import { GIT_GLOBAL_VALUE, commandOf, programName, readable, substitutions, tokenize } from "./shell-words.mjs";

export const UNKNOWN = Symbol("unknown folder");
export const APPENDED = "\u0000appended"; // a word a runner (xargs, find -exec) adds at run time
const MAX_DEPTH = 4; // nested runners (`bash -c "pwsh -c ..."`) read this deep
const GIT_TIMEOUT = 5000; // one git call asking the repo's state

// ---- reading the command -----------------------------------------------------------------------------------------

const toWords = (strings) => strings.map((t) => ({ t, q: false }));
export const hasVariable = (s) => /[$%`]/.test(s);

/** A short flag cluster (`-fd`) holds the letter `c`. */
export const shortHas = (a, c) => /^-[A-Za-z]+$/.test(a) && a.slice(1).includes(c);

/** git's global options, subcommand and the rest, from the words after `git`. */
export function parseGitWords(args) {
  const dirs = [];
  const configs = [];
  let located = false;
  let i = 0;
  for (; i < args.length; i++) {
    const a = args[i];
    if (a === "-C") dirs.push(args[++i] ?? "");
    else if (a === "-c") configs.push(args[++i] ?? "");
    else if (GIT_GLOBAL_VALUE.has(a)) {
      if (a === "--config-env") configs.push(args[i + 1] ?? "");
      if (a === "--git-dir" || a === "--work-tree") located = true;
      i++;
    } else if (a.startsWith("--") && GIT_GLOBAL_VALUE.has(a.split("=")[0])) {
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
 * Every git call a command makes, as `{ sub, rest, configs, loc }` (`loc`: the folder git acts in, or UNKNOWN), every
 * gh call's words after `gh`, and the problems met while reading it (a runner the guard can't read). `lang` is the
 * language the command is in: "Bash" (Monitor's too) or "PowerShell".
 */
export function readGit(command, cwd, lang) {
  const envLocated = /(\$env:|\b)GIT_(DIR|WORK_TREE|COMMON_DIR)\s*=/i.test(command);
  const calls = [];
  const ghCalls = [];
  const problems = [];
  // Each reader's `lang` is the language its text is in (Bash, PowerShell or cmd), which says what quotes, escapes
  // and substitutes: the command's own, or a runner's (`cmd /c`, `pwsh -c`, a script's extension).
  const readText = (src, dir, depth, lang) => {
    if (depth > MAX_DEPTH) {
      problems.push("a command nested deeper than the guard reads");
      return;
    }
    const found = [];
    const body = readable(src, lang, found);
    const segs = tokenize(body);
    // Each heredoc body belongs to the segment whose `<<` opened it, so a shell reached through a wrapper
    // (`exec bash <<A`) reads its own body and no call takes another's. Why: a shared queue let a wrapped shell take the
    // next shell's body (#265).
    const bodies = segs.map(() => []);
    const subs = substitutions(body, lang);
    let mark = "\u0001"; // a word the text doesn't hold, so only the probe below can make it
    while (body.includes(mark)) mark += "\u0001";
    for (const f of found) {
      const prefix = body.slice(0, f.at);
      // Whether tokenize reads this `<<` as a word of its segment: not in a comment (`bash;#<<A`) or a quoted word.
      const probe = tokenize(`${prefix}<<${mark} ${mark}`);
      const words = probe.at(-1)?.words ?? [];
      const word = words.at(-1)?.t === mark && words.at(-2)?.t.endsWith(`<<${mark}`);
      // A `<<` inside `$(...)` or backticks: its body goes to a command that starts inside the substitution
      // (`x=$(bash <<A`), never to the one around it, and one tokenize reads as a word of the command around it is read
      // two ways. One tokenize reads as quoted text (`echo "$(bash <<A`) adds nothing here, and the substitution's
      // reading below gets its text with the body already stripped, so that body goes unread: a known gap, on #265.
      // A `$(` the tokenizer reads in a comment (`true;# $( <<A`) opens none: its marker is dropped with the comment.
      const sub = subs.find((s) => s.start < f.at && f.at < s.end);
      const around = sub ? tokenize(`${body.slice(0, sub.start)}$${mark}`) : [];
      if (around.at(-1)?.words.at(-1)?.t.endsWith(`$${mark}`)) {
        const outside = around.length - 1; // the segment around the substitution
        if (word && probe.length - 1 > outside) bodies[probe.length - 1]?.push(f.body);
        else if (word) problems.push(TWO_WAYS);
      } else if (word && body.startsWith("<<", f.at) && !escaped(prefix, lang) && !inBraces(prefix, lang)) {
        bodies[probe.length - 1]?.push(f.body);
      } else {
        // Why: where the stripper and the tokenizer disagree on a `<<`, a crafted command hid what ran (the owner's
        // ruling on #265: fail closed). Also a `<<` blanked in a `<# #>`, escaped, or in an open `${...}`.
        problems.push(TWO_WAYS);
      }
    }
    // `$(...)` and Bash backticks run their command wherever they stand, inside double quotes too.
    for (const s of subs) {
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
    for (const [i, seg] of segs.entries()) {
      const cmd = commandOf(withoutOutputRedirects(seg.words, lang));
      const stdin = seg.sep === "|" ? prev : null;
      prev = cmd;
      if (!cmd) continue;
      if (["cd", "chdir", "set-location", "sl", "pushd", "push-location"].includes(cmd.name)) d = cdTarget(cmd.args, d);
      else if (["popd", "pop-location"].includes(cmd.name)) d = UNKNOWN;
      else readCall(cmd, d, depth, src, stdin, lang, bodies[i]);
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
  const readCall = (cmd, d, depth, src, stdin, lang, bodies) => {
    const { name, args } = cmd;
    const again = (words) => {
      const inner = commandOf(toWords(words));
      if (inner) readCall(inner, d, depth + 1, src, stdin, lang, bodies);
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
    // Wrappers that run the rest of their words as a command.
    if (["command", "exec", "builtin", "nice", "sudo", "wsl", "call", "start-job"].includes(name)) {
      return again(args.filter((a, i) => !(i === 0 && a.startsWith("-"))));
    }
    // Shells that take their script as an argument, as a file, or from stdin.
    if (SHELLS.includes(name)) {
      const heredocs = args.filter((a) => a.startsWith("<<") && !a.startsWith("<<<")).length;
      const own = bodies ?? []; // the bodies of this call's own heredocs (readText)
      const k = args.findIndex((a) => shortHas(a, "c"));
      if (k >= 0 && k + 1 < args.length) return readText(args[k + 1], d, depth + 1, "Bash");
      const redirect = args.findIndex((a) => a.startsWith("<") && !a.startsWith("<<"));
      if (redirect >= 0) return readScript(args[redirect] === "<" ? args[redirect + 1] : args[redirect].slice(1), d, depth);
      // A heredoc's delimiter (`<< EOF`) and a here-string's text (`<<< text`) are no script file.
      const file = args.find((a, i) => !a.startsWith("-") && !a.startsWith("<<") && !/^<<[-<]?$/.test(args[i - 1] ?? "") && !["-o", "-O", "+O", "--rcfile", "--init-file"].includes(args[i - 1]));
      if (file) return readScript(file, d, depth);
      // A here-string (`<<<"text"`, `<<< text`) is the shell's script; one from a variable can't be read.
      const herestring = args.findIndex((a) => a.startsWith("<<<"));
      if (herestring >= 0) {
        const text = args[herestring] === "<<<" ? args[herestring + 1] : args[herestring].slice(3);
        if (text !== undefined && !hasVariable(text)) return readText(text, d, depth + 1, "Bash");
        return readStdin(stdin, d, depth, src, "Bash");
      }
      // Only a pipe or a heredoc feeds it a script; flags alone (`bash --version`) run none.
      // Why: a discard typed into `bash <<'EOF'` passed S10 while the same line typed alone was refused (PR #274's round 3).
      // The heredoc wins over a pipe into the same shell: the redirect replaces the piped stdin (round 4).
      if (own.length) {
        for (const body of own) readText(body, d, depth + 1, "Bash");
        return;
      }
      if (stdin || heredocs) readStdin(stdin, d, depth, src, "Bash");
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
      const k = args.findIndex((a) => ["git", "git-lfs", "gh"].includes(programName(a)));
      if (k < 0) return;
      let tail = args.slice(k + 1);
      const end = tail.findIndex((a) => a === ";" || a === "+" || a === "\\;");
      if (end >= 0) tail = tail.slice(0, end);
      again([args[k], ...tail, APPENDED]);
    }
  };
  readText(command, cwd, 0, lang);
  return { calls, ghCalls, problems };
}

// An unquoted output redirect: `>`, `>>`, `2>`, `&>`, alone (its target the next word), with its target attached
// (`2>/dev/null`, `2>$null`) or onto another stream (`2>&1`). `*>` is one only in PowerShell: in Bash and cmd the `*`
// is a glob or a pathspec that git gets (`git checkout x *>/dev/null` overwrites every top-level path).
const REDIRECT = { any: /^(?:\d+|&)?>>?/, bare: /^(?:\d+|&)?>>?$/ };
const PS_REDIRECT = { any: /^(?:\d+|&|\*)?>>?/, bare: /^(?:\d+|&|\*)?>>?$/ };

/**
 * A segment's words without its output redirects, which are the shell's and never an argument; `lang` is the text's
 * language. Why: `git checkout x 2>&1` read `2>&1` as a path, and `git config --global k 2>&1` as a value to write
 * (#272's review). An input redirect (`<`) stays: a shell reads its script from it.
 */
function withoutOutputRedirects(words, lang) {
  const re = lang === "PowerShell" ? PS_REDIRECT : REDIRECT;
  const out = [];
  for (let i = 0; i < words.length; i++) {
    const w = words[i];
    if (w.q || !re.any.test(w.t)) out.push(w);
    else if (re.bare.test(w.t)) i++; // its target is the next word
  }
  return out;
}

const SHELLS = ["bash", "sh", "zsh", "dash", "ksh"]; // shells that take their script as an argument, a file or stdin
const STDIN_SCRIPT ="a shell that reads its script from stdin, which the guard can't read; run git directly";
const ENCODED = "an encoded PowerShell command, which the guard can't read; run git directly";
// pwsh options whose value is the next word, not a script or a command.
const PWSH_VALUE = /^-(executionpolicy|ep|ex|workingdirectory|wd|outputformat|of|o|inputformat|if|windowstyle|w|configurationname|config|settingsfile|custompipename|version|v)$/i;
const ENCODED_FLAG =/^-(ec|e(n(c(o(d(e(d(c(o(m(m(a(n(d)?)?)?)?)?)?)?)?)?)?)?)?)?)(:.*)?$/i;
const UNREADABLE_SCRIPT = (file) => `a script the guard can't read (${file}), so it can't tell what git it runs`;
const SUBSTITUTED_PROGRAM = "a program named by a substitution (`$(...)` or backticks), which the guard can't read; run git by name";
const TWO_WAYS = "a `<<` the guard reads both as a heredoc and as text (in a comment, a quote, an escape or an open `${...}`), so it can't tell what the command runs; give each heredoc plainly to its command";
const MAX_SCRIPT = 1024 * 1024; // a script bigger than this is no script the guard reads
// Commands that print a file, so what they feed a runner is that file's text.
const READERS = new Set(["cat", "type", "get-content", "gc"]);
// A runner given a file's text in parentheses: `iex (Get-Content x)`, `eval "$(cat x)"`, `bash -c "$(cat x)"`.
const FED = /(?:^|[\s;&|({])(?:iex|invoke-expression|eval|(?:ba|z|da|k)?sh\s+-\w*c|pwsh\s+-c(?:ommand)?|powershell\s+-c(?:ommand)?)\s+["']?\$?\(([^()]*)\)/gi;
export const mentionsGit = (s) => /(^|[^\w.-])git(\.exe)?([^\w-]|$)/i.test(s);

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

/** Whether `s` ends in an odd run of escapes (`\` in Bash, a backtick in PowerShell), which escapes what follows. */
function escaped(s, lang) {
  const esc = lang === "PowerShell" ? "`" : "\\";
  let n = 0;
  while (n < s.length && s[s.length - 1 - n] === esc) n++;
  return n % 2 === 1;
}

/**
 * Whether the end of `s` lies inside an open `${...}`; its word starts its quoting afresh, as bash reads it, but a `'`
 * in one opened inside double quotes is text. Why: `echo "${x:-it's}"` read as an open quote refused a later heredoc
 * (#278's review).
 */
function inBraces(s, lang) {
  const outer = []; // for each open `${`, the quote outside it and whether double quotes hold it
  let quote = null;
  let dq = false; // inside a `${` that double quotes hold
  for (let i = 0; i < s.length; i++) {
    const c = s[i];
    if (quote === "'") {
      if (c === "'") quote = null;
    } else if ((c === "\\" && lang === "Bash") || (c === "`" && lang === "PowerShell")) i++;
    else if (c === '"') quote = quote ? null : '"';
    else if (c === "'" && !quote && !dq) quote = "'";
    else if (c === "$" && s[i + 1] === "{") {
      outer.push({ quote, dq });
      dq = dq || quote === '"';
      quote = null;
      i++;
    } else if (c === "}" && !quote && outer.length) ({ quote, dq } = outer.pop());
  }
  return outer.length > 0;
}

// ---- reading git's arguments -------------------------------------------------------------------------------------

/** The positional words and the flags of a subcommand's arguments; `values` are flags whose value is the next word. */
export function parts(args, values = []) {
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

// ---- asking git --------------------------------------------------------------------------------------------------

/** git run in `loc` with `args`, or null when the folder can't be read or git doesn't answer. */
export function git(loc, args) {
  if (loc === UNKNOWN || !fs.existsSync(loc)) return null;
  const r = spawnSync("git", ["-C", loc, ...args], { encoding: "utf8", timeout: GIT_TIMEOUT, windowsHide: true });
  if (r.error || r.status === null) return null;
  return r;
}

/** Whether `name` names a local branch or a remote-tracking branch (`origin/x`, or `x` that checkout creates from it). */
export function isBranch(loc, name) {
  if (!name || hasVariable(name) || name.startsWith("-")) return false;
  const r = git(loc, ["for-each-ref", "--format=%(refname)", "refs/heads/", "refs/remotes/"]);
  if (!r || r.status !== 0) return false;
  return r.stdout
    .split(/\r?\n/)
    .some((ref) => ref === `refs/heads/${name}` || ref === `refs/remotes/${name}` || (ref.startsWith("refs/remotes/") && ref.split("/").slice(3).join("/") === name));
}

/** Whether a merge is in progress and every name is a file git lists as unmerged (no `.`, folder, glob or magic). */
export function onlyConflicted(loc, names) {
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

export const pathExists = (loc, name) => loc !== UNKNOWN && fs.existsSync(toAbs(name, loc));

// ---- discards of uncommitted work --------------------------------------------------------------------------------
// The one reading of the checkout, restore, switch, checkout-index and read-tree calls that overwrite or drop
// uncommitted changes in the tree. guard-shell.mjs's S10 refuses them in every session; git-guard.mjs refuses them for
// its roles and adds its role-only refusals on top. Why one: two readings had drifted (#266's end review).

export const PREVIOUS = /^(-|@\{-\d+\})$/; // `checkout -` and `@{-N}`: the branch before
/** A short flag cluster in `flags` holds `c`; a cluster that starts with a flag in `valued` is that flag's value (`-bnew`). */
const clusterHas = (flags, c, valued) => flags.some((f) => !valued.some((v) => f.startsWith(v) && f.length > v.length) && shortHas(f, c));

/**
 * The words with each short cluster split as git reads it: one flag per letter, until a letter in `valued` (the flags
 * that take a value), which keeps the rest of the cluster as its value (`-qbnew` is `-q -bnew`) or, ending the
 * cluster, takes the next word (`-qb new` is `-q -b new`). Why: `-qb <new>` read `<new>` as a checkout target (PR #274's
 * review). Words after `--` are paths, left whole.
 */
export function splitShort(words, valued) {
  const out = [];
  let paths = false;
  for (const w of words) {
    if (w === "--") paths = true;
    if (paths || !/^-[A-Za-z]{2,}$/.test(w) || valued.includes(w[1])) {
      out.push(w);
      continue;
    }
    for (let i = 1; i < w.length; i++) {
      if (valued.includes(w[i])) {
        out.push(`-${w.slice(i)}`);
        break;
      }
      out.push(`-${w[i]}`);
    }
  }
  return out;
}

// The short flags of checkout and switch whose value is the next word, or the rest of their cluster.
export const SHORT_VALUED = { checkout: "bB", switch: "cC", restore: "s" };

/** Whether `git checkout <name>`, with nothing else, only moves HEAD: the name is a branch or a commit and no path. */
function switchesTo(loc, name) {
  if (PREVIOUS.test(name)) return true;
  // Unread, git may take the name as a path; so may we not.
  if (loc === UNKNOWN || name === APPENDED || hasVariable(name) || pathExists(loc, name)) return false;
  if (isBranch(loc, name)) return true;
  const r = git(loc, ["rev-parse", "--verify", "--quiet", "--end-of-options", `${name}^{commit}`]);
  return Boolean(r) && r.status === 0;
}

const CHECKOUT_DISCARD = "git checkout, which can overwrite files in the tree; change branch with git switch <branch>, start one with git switch -c <name>";

/** Why a git call can overwrite or drop uncommitted changes in the tree, or null when it can't. */
export function treeDiscard(call) {
  const { sub, loc } = call;
  const rest = SHORT_VALUED[sub] ? splitShort(call.rest, SHORT_VALUED[sub]) : call.rest;
  if (sub === "checkout") {
    const c = parts(rest, ["-b", "-B", "--orphan", "--pathspec-from-file", "--conflict"]);
    const has = (ch) => clusterHas(c.flags, ch, ["-b", "-B"]);
    // A forced switch drops local changes; --patch and a pathspec file restore files.
    if (c.has("--force", "--patch", "--pathspec-from-file") || has("f") || has("p")) return CHECKOUT_DISCARD;
    // `--ours`/`--theirs` picks a side of a conflict: only on files git lists as unmerged, never `.` or a folder.
    if (c.has("--ours", "--theirs")) return c.names.length > 0 && onlyConflicted(loc, c.names) ? null : CHECKOUT_DISCARD;
    const before = c.dashdash < 0 ? c.names : c.names.slice(0, c.dashdash);
    // Paths after `--`, or a second word (`checkout <tree-ish> <path>`), restore files from git.
    if (c.paths.length || before.length > 1) return CHECKOUT_DISCARD;
    const creates = c.has("-b", "-B", "--orphan") || c.flags.some((f) => /^-[bB]./.test(f));
    if (creates || before.length === 0) return null;
    return switchesTo(loc, before[0]) ? null : CHECKOUT_DISCARD;
  }
  if (sub === "restore") {
    const r = parts(rest, ["-s", "--source", "--pathspec-from-file"]);
    const has = (ch) => clusterHas(r.flags, ch, ["-s"]);
    // Only the index (--staged alone) leaves the tree's files alone.
    if ((r.has("--staged") || has("S")) && !(r.has("--worktree") || has("W"))) return null;
    return "git restore, which overwrites files in the tree; to unstage, use git restore --staged <path>";
  }
  if (sub === "switch") {
    const r = parts(rest, ["-c", "-C", "--create", "--force-create", "--orphan"]);
    if (r.has("--force", "--discard-changes") || clusterHas(r.flags, "f", ["-c", "-C"])) {
      return "a forced git switch, which discards changes in the tree";
    }
    return null;
  }
  // Plumbing: checkout-index -f overwrites files in the tree; read-tree --reset drops staged work, with -u the tree's too.
  if (sub === "checkout-index" && (parts(rest, ["--prefix", "--stage"]).has("--force") || parts(rest).short("f"))) {
    return "git checkout-index -f, which overwrites files in the tree";
  }
  if (sub === "read-tree" && parts(rest, ["--prefix", "--index-output", "--exclude-per-directory"]).has("--reset")) {
    return "git read-tree --reset, which drops staged changes, and with -u the tree's";
  }
  return null;
}

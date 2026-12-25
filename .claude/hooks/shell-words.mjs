// Reading a shell command for the hooks: segments, words and the command word, for Bash and PowerShell alike.
// Shared by guard-shell.mjs, git-guard.mjs, route-cargo.mjs and cargo-stages.mjs, so they read a command the same way.

/**
 * A command's text as tokenize reads it, its bodies dropped (stripBodies). PowerShell text gets two fix-ups first: a
 * backslash escapes nothing there (`"C:\dir\"` ends at its last quote), so it reads as a slash; and a script block's
 * braces outside quotes start and end commands (`%{git push}`), so each gets a `;` beside it. The owner's rule
 * (2026-12-01): a `{` opens a script block unless it directly follows `@`, `$` or `/`; then it and its matching `}`
 * are text, and the word stays whole (`HEAD@{1}`, `${env:X}`, `repos/{owner}`). Every other `}` closes a block.
 * `bodies` collects the heredoc bodies dropped, as stripBodies says, each `at` an index in the text returned.
 */
export function readable(text, lang, bodies) {
  if (lang !== "PowerShell") return stripBodies(text, bodies);
  const found = [];
  const s = stripBodies(text.replace(/\\/g, "/"), found);
  const { code, comment } = scan(s, lang);
  const open = []; // for each `{` still open, whether it is text in a word
  const moved = []; // each index of s, as an index of out
  let out = "";
  for (let i = 0; i < s.length; i++) {
    moved[i] = out.length;
    const c = code[i];
    // A comment's text is dropped: an apostrophe in it would open a quote for tokenize.
    if (comment[i]) out += c;
    else if (c === "{") {
      const text = i > 0 && /[@$/]/.test(s[i - 1]);
      open.push(text);
      out += text ? c : "{;";
    } else if (c === "}") out += open.pop() ? c : ";}";
    else out += s[i];
  }
  for (const f of found) bodies?.push({ ...f, at: moved[f.at] ?? out.length });
  return out;
}

/**
 * `body` with every character that isn't code blanked to a space (newlines kept, so offsets hold), and which of them
 * are comments: quoted text with its quotes, escaped characters with their escape (`\` in Bash, a backtick in
 * PowerShell), and comments. Run it on a body whose heredocs and here-strings stripBodies already dropped.
 */
function scan(body, lang) {
  const esc = lang === "PowerShell" ? "`" : "\\";
  const out = body.split("");
  const comment = new Array(body.length).fill(false);
  const blank = (from, to, isComment = false) => {
    for (let k = from; k < to && k < out.length; k++) {
      if (out[k] !== "\n") out[k] = " ";
      comment[k] = isComment;
    }
  };
  let quote = null;
  for (let i = 0; i < body.length; i++) {
    const c = body[i];
    if (quote === "'") {
      blank(i, i + 1);
      if (c === "'") quote = null;
    } else if (c === esc) {
      blank(i, i + 2);
      i++;
    } else if (quote === '"') {
      blank(i, i + 1);
      if (c === '"') quote = null;
    } else if (c === "'" || c === '"') {
      blank(i, i + 1);
      quote = c;
    } else if (lang === "PowerShell" && c === "<" && body[i + 1] === "#") {
      const end = body.indexOf("#>", i + 2);
      const stop = end < 0 ? body.length : end + 2;
      blank(i, stop, true);
      i = stop - 1;
    } else if (c === "#" && (i === 0 || /[\s;&|(){}]/.test(body[i - 1]))) {
      const end = body.indexOf("\n", i);
      const stop = end < 0 ? body.length : end;
      blank(i, stop, true);
      i = stop - 1;
    }
  }
  return { code: out.join(""), comment };
}

/**
 * The command substitutions in a command: `$(...)` (Bash and PowerShell) and backticks (Bash), outside single quotes,
 * as `{ inner, program, start, end }`; `program` when the substitution stands where a program does and has arguments
 * after it, and `start` and `end` its span in `body`.
 */
export function substitutions(body, lang) {
  const out = [];
  let quote = null;
  const add = (start, end, inner) => {
    const before = body.slice(0, start);
    const program = !quote && /(^|[;&|({\n]|\b(then|do|else|elif|if|while|until|time|nohup))\s*$/.test(before) && /^[ \t]+[^\s;&|)#]/.test(body.slice(end));
    out.push({ inner, program, start, end });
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

/**
 * Joins continuation lines and drops heredoc bodies (bash) and here-strings (PowerShell). With `bodies`, each heredoc
 * body it drops is pushed there in order, as `{ at, body }`: `at` is its `<<`'s index in the text returned, which says
 * what reads the body (git-calls.mjs gives each body to the call whose segment holds it).
 */
export function stripBodies(command, bodies) {
  let s = command.replace(/\r\n?/g, "\n").replace(/\\\n/g, " ").replace(/`\n/g, " ");
  s = s.replace(/@(['"])[ \t]*\n[\s\S]*?\n[ \t]*\1@/g, '""');
  const out = [];
  let length = 0; // where the next line pushed to out starts in the text returned
  const pending = [];
  const opened = []; // each pending heredoc's `at`, in step with `pending`
  let lines = []; // the body of pending[0] so far
  let quote = null; // a quote left open at the end of the previous line
  // Each `$(` opened inside double quotes, with its count of open parentheses: inside it is code again, so a heredoc
  // there (Claude Code's `git commit -m "$(cat <<'EOF'`) is one, and its `)` returns to the double quotes.
  const frames = [];
  for (const line of s.split("\n")) {
    if (pending.length) {
      if (line.trim() === pending[0]) {
        pending.shift();
        bodies?.push({ at: opened.shift(), body: lines.join("\n") });
        lines = [];
      } else lines.push(line);
      continue;
    }
    out.push(line);
    const start = length;
    length += line.length + 1;
    // A `<<EOF` inside quotes or after a comment opens no heredoc: the shell runs the next lines, so they stay.
    const code = new Array(line.length).fill(false);
    for (let i = 0; i < line.length; i++) {
      const c = line[i];
      if (quote) {
        if (quote === '"' && c === "$" && line[i + 1] === "(") {
          frames.push(0);
          quote = null;
          i++;
        } else if (quote === '"' && (c === "\\" || c === "`")) i++;
        else if (c === quote) quote = null;
        continue;
      }
      if (frames.length && (c === "(" || c === ")")) {
        if (c === "(") frames[frames.length - 1]++;
        else if (frames[frames.length - 1] === 0) {
          frames.pop();
          quote = '"';
          continue;
        } else frames[frames.length - 1]--;
      }
      if (c === "'" || c === '"') quote = c;
      else if (c === "#" && (i === 0 || /\s/.test(line[i - 1]))) break;
      else code[i] = true;
    }
    const opener = /(?<!<)<<-?[ \t]*(['"]?)([A-Za-z_][\w.-]*)\1(?!<)/g;
    for (let m = opener.exec(line); m; m = opener.exec(line)) {
      if (code[m.index]) {
        pending.push(m[2]);
        opened.push(start + m.index);
      }
    }
  }
  // A heredoc the text never closes runs to its end, as bash reads it.
  if (pending.length) bodies?.push({ at: opened.shift(), body: lines.join("\n") });
  return out.join("\n");
}

/**
 * Splits a command into segments at ; && || | & newline and parentheses. Quoted text stays inside its word, so a
 * quoted string never starts a command. Each segment is `{ sep, words: [{ t, q }] }`, `sep` being the separator before it.
 */
export function tokenize(s) {
  const segs = [];
  let words = [];
  let sep = "";
  let cur = "";
  let has = false;
  let quoted = false;
  const endWord = () => {
    if (has) words.push({ t: cur, q: quoted });
    cur = "";
    has = false;
    quoted = false;
  };
  const endSeg = (next, soft = false) => {
    endWord();
    const had = words.length > 0;
    if (had) segs.push({ sep, words });
    words = [];
    if (had || !soft) sep = next;
  };
  for (let i = 0; i < s.length; i++) {
    const c = s[i];
    if (c === " " || c === "\t") endWord();
    else if (c === "\n") endSeg("\n");
    else if (c === ";") endSeg(";");
    else if (c === "|") {
      if (s[i + 1] === "|") {
        i++;
        endSeg("||");
      } else {
        if (s[i + 1] === "&") i++;
        endSeg("|");
      }
    } else if (c === "&") {
      if (s[i + 1] === "&") {
        i++;
        endSeg("&&");
      } else if ((has && /[<>]$/.test(cur)) || s[i + 1] === ">") {
        cur += c;
        has = true;
      } else if (has || words.length > 0) endSeg("&");
      // else: PowerShell's call operator at the start of a segment, dropped
    } else if (c === "(" || c === ")") endSeg(c, true);
    else if (c === "#" && !has) {
      const nl = s.indexOf("\n", i);
      i = nl === -1 ? s.length : nl - 1;
    } else if (c === "'") {
      const end = s.indexOf("'", i + 1);
      const stop = end === -1 ? s.length : end;
      cur += s.slice(i + 1, stop);
      has = quoted = true;
      i = stop;
    } else if (c === '"') {
      let j = i + 1;
      let buf = "";
      while (j < s.length && s[j] !== '"') {
        if ((s[j] === "\\" || s[j] === "`") && s[j + 1] === '"') {
          buf += '"';
          j += 2;
        } else buf += s[j++];
      }
      cur += buf;
      has = quoted = true;
      i = j;
    } else {
      cur += c;
      has = true;
    }
  }
  endSeg("");
  return segs;
}

export const ASSIGNMENT = /^[A-Za-z_][A-Za-z0-9_]*=/;

/** Shell keywords and wrappers that come before the real command word: `do rm`, `then git`, `try { git`, `time git`. */
const KEYWORDS = new Set(["do", "then", "else", "elif", "if", "while", "until", "time", "nohup", "!", "{", "}", "try", "catch", "finally"]);
const PS_VARIABLE = /^\$[\w:]+$/;
const PS_ASSIGN = /^[-+*/]?=$/;
const ENV_VALUE_FLAGS = new Set(["-u", "--unset", "-C", "--chdir", "-S", "--split-string"]);
const TIMEOUT_VALUE_FLAGS = new Set(["-s", "--signal", "-k", "--kill-after"]);

/** git's global options whose value is the next word (`git -C <dir> push`), shared by every reader of a git call. */
export const GIT_GLOBAL_VALUE = new Set(["-C", "-c", "--git-dir", "--work-tree", "--namespace", "--config-env", "--super-prefix", "--attr-source"]);

/** A program word's name: lower case, no folder, no .exe; with `bare`, no .cmd, .bat or .ps1 either. */
export function programName(word, bare = false) {
  const name = String(word).replace(/\\/g, "/").split("/").pop().toLowerCase().replace(/\.exe$/, "");
  return bare ? name.replace(/\.(cmd|bat|ps1)$/, "") : name;
}

const JS_RUNNERS = new Set(["pnpm", "npm", "npx", "yarn", "bun", "bunx", "pnpx"]);
// cargo's own options that take the next word as their value; `--flag=value` is one word.
const CARGO_VALUE_FLAGS = new Set(["--color", "--config", "-Z", "--manifest-path", "-C"]);

/** The index of cargo's subcommand: past its own options, their values and a `+toolchain`. -1 when none. */
export function cargoWord(args) {
  for (let i = 0; i < args.length; i++) {
    if (CARGO_VALUE_FLAGS.has(args[i])) i++;
    else if (!args[i].startsWith("-") && !args[i].startsWith("+")) return i;
  }
  return -1;
}

// A redirection word (`2>&1`, `10>`, `>&`, `&>>`, `*>&1`, `<<<`, `<in`); a bare operator takes the next word as its target.
const REDIRECT = /^(?:\d+|[*&])?(?:>>?|<<<|<)&?(.*)$/;
// A word that names a test file or folder: Vitest then runs only what it names.
const TEST_FILE = /[\\/]|\.(?:tsx?|jsx?|mjs|cjs)$/i;

/**
 * Whether `pnpm test`'s own arguments, past redirections and their targets, name no test file. One reading for
 * route-cargo.mjs, which routes such a run, and cargo-stages.mjs, which gives it the run stage.
 */
export function namesNoTestFile(args) {
  let positional = false;
  let value = false;
  for (let i = 0; i < args.length; i++) {
    const word = args[i];
    const redirect = REDIRECT.exec(word);
    if (redirect) {
      if (!redirect[1]) i++;
      value = false;
    } else if (!positional && word === "--") {
      positional = true;
      value = false;
    }
    // Why a word after a flag with no `=` is its value, with no list of Vitest flags: a flag that takes none then hides
    // the file after it (`--run src/foo.test.ts`), which costs a wait; a value read as a file would skip the lock.
    else if (!positional && word.startsWith("-")) value = !word.includes("=");
    else if (value) value = false;
    else if (TEST_FILE.test(word)) return false;
  }
  return true;
}

// tauri's options that take a value, so `tauri --config dev build` runs build.
const TAURI_VALUE_FLAGS = new Set(["-c", "--config", "-f", "--features", "-t", "--target"]);

/** Whether tauri's own words, from the start of `rest`, name dev first, past flags and the values of tauri's value flags. */
function tauriSubIsDev(rest) {
  for (let j = 0; j < rest.length; j++) {
    if (TAURI_VALUE_FLAGS.has(rest[j])) j++;
    else if (!rest[j].startsWith("-")) return rest[j] === "dev";
  }
  return false;
}

/**
 * Whether a command (its programName and arguments) runs `tauri dev`. One reading for guard-shell.mjs's S6 and
 * route-cargo.mjs's Monitor hint, split by runner (the owner's ruling, 2026-12-01).
 */
export function isTauriDev(name, args) {
  const words = args.map((a) => a.toLowerCase());
  if (name === "tauri" || name === "cargo-tauri") return tauriSubIsDev(words);
  // JS runners read broadly, a tauri word anywhere then dev: their option and alias spellings can't all be listed,
  // and no JS lookup command in this repo takes `tauri dev` as its arguments.
  if (JS_RUNNERS.has(name)) return words.some((w, i) => w === "tauri" && tauriSubIsDev(words.slice(i + 1)));
  // cargo reads narrowly, tauri as its subcommand: its package, profile and filter arguments name tauri and dev
  // (`cargo tree -i tauri -e dev`).
  if (name === "cargo") {
    const i = cargoWord(args);
    return i >= 0 && words[i] === "tauri" && tauriSubIsDev(words.slice(i + 1));
  }
  return false;
}

/**
 * The index of a segment's command word, past what runs it: shell keywords, VAR=value prefixes, PowerShell's
 * `$out = `, `env` with its options, and `timeout` with its options and duration. -1 when there is none.
 */
export function commandIndex(words) {
  let i = 0;
  while (i < words.length) {
    const { t, q } = words[i];
    const low = t.toLowerCase();
    if (!q && KEYWORDS.has(low)) {
      i++;
      if (low === "time") while (i < words.length && words[i].t.startsWith("-")) i++;
      if (low === "catch") while (i < words.length && words[i].t.startsWith("[")) i++;
    } else if (ASSIGNMENT.test(t)) i++;
    else if (!q && PS_VARIABLE.test(t) && PS_ASSIGN.test(words[i + 1]?.t ?? "")) i += 2;
    else if (!q && /^\$[\w:]+[-+*/]?=$/.test(t)) i++;
    else if (!q && low === "env") {
      i++;
      while (i < words.length && (words[i].t.startsWith("-") || ASSIGNMENT.test(words[i].t))) {
        i += ENV_VALUE_FLAGS.has(words[i].t) ? 2 : 1;
      }
    } else if (!q && low === "timeout") {
      i++;
      while (i < words.length && words[i].t.startsWith("-")) i += TIMEOUT_VALUE_FLAGS.has(words[i].t) ? 2 : 1;
      i++; // the duration
    } else return i;
  }
  return -1;
}

/**
 * The command word of a segment (programName) and its arguments, past what commandIndex skips. `word` is the command
 * word as written (a script's path, say), and `quoted` says it was quoted (a PowerShell string literal at the head of
 * a pipeline).
 */
export function commandOf(words) {
  const i = commandIndex(words);
  if (i < 0) return null;
  // PowerShell's `$r=git push`: one word, the program after its `=`.
  const word = words[i].q ? words[i].t : words[i].t.replace(/^\$[\w:]+[-+*/]?=(?=.)/, "");
  return { name: programName(word), word, quoted: words[i].q, args: words.slice(i + 1).map((w) => w.t) };
}

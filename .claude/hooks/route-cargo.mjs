// PreToolUse hook for Bash, PowerShell and Monitor (#259): every cargo command, and every pnpm script that builds Rust,
// runs through the machine-wide cargo lock (cargo-lock.mjs). For Bash and PowerShell it rewrites the command in place,
// putting `node '<lock>'` in front of each such segment, and allows it; Monitor's rewrites aren't documented, so there it
// refuses with the same command as a hint. Plain Node, no Claude Code variables: Copilot CLI loads this hook too.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const LOCK = path.join(path.dirname(fileURLToPath(import.meta.url)), "cargo-lock.mjs").replace(/\\/g, "/");
const PREFIX = `node '${LOCK}' `;
const REWRITTEN = new Set(["Bash", "PowerShell"]);
const MONITOR =
  `Monitor commands can't be rerouted, so run cargo there through the machine-wide cargo lock, which keeps parallel builds from running rustc out of memory: ${PREFIX}cargo <args>, or ${PREFIX}pnpm <script>.`;

// The package.json scripts that run cargo; route-cargo.test.mjs fails when package.json gains one that isn't listed.
const RUST_SCRIPTS = new Set(["build:hook", "build:hook:release"]);
const TAURI_BUILDS = new Set(["dev", "build"]);

/** Shell keywords and wrappers that come before the command word: `do cargo`, `time cargo`, `{ cargo`. */
const KEYWORDS = new Set(["do", "then", "else", "elif", "if", "while", "until", "time", "nohup", "!", "try", "catch", "finally"]);
const ASSIGNMENT = /^[A-Za-z_][A-Za-z0-9_]*=/;

/**
 * Splits a Bash or PowerShell command into segments at ; & && | || newline ( ) and a word-leading { or }, skipping
 * comments, heredoc bodies and here-strings. Each word is `{ start, value, quoted }`, `start` being its offset in the
 * command, so a rewrite can insert text in front of it.
 */
function segments(s) {
  const segs = [];
  let words = [];
  let word = null;
  const heredocs = [];
  const endWord = () => {
    if (word) words.push(word);
    word = null;
  };
  const endSeg = () => {
    endWord();
    if (words.length) segs.push(words);
    words = [];
  };
  const add = (i, text, quoted = false) => {
    word ??= { start: i, value: "", quoted: false };
    word.value += text;
    if (quoted) word.quoted = true;
  };
  for (let i = 0; i < s.length; i++) {
    const c = s[i];
    if (c === "\n") {
      endSeg();
      // Heredoc bodies are text, not commands: skip each up to its terminator line.
      while (heredocs.length) {
        const tag = heredocs.shift();
        for (;;) {
          const nl = s.indexOf("\n", i + 1);
          const lineEnd = nl === -1 ? s.length : nl;
          const line = s.slice(i + 1, lineEnd).replace(/\r$/, "");
          i = lineEnd;
          if (line.trim() === tag || nl === -1) break;
        }
      }
      continue;
    }
    if (c === " " || c === "\t" || c === "\r") endWord();
    else if (c === "@" && !word && (s[i + 1] === "'" || s[i + 1] === '"') && /^[ \t]*\r?\n/.test(s.slice(i + 2))) {
      // A PowerShell here-string: text up to a line starting with '@ or "@.
      const close = new RegExp(`\\n[ \\t]*${s[i + 1]}@`, "g");
      close.lastIndex = i;
      const m = close.exec(s);
      add(i, "", true);
      i = m ? m.index + m[0].length - 1 : s.length;
    } else if (c === "<" && s[i + 1] === "<" && s[i + 2] !== "<") {
      const m = /^<<-?[ \t]*(['"]?)([A-Za-z_][\w.-]*)\1/.exec(s.slice(i));
      if (m) {
        heredocs.push(m[2]);
        endWord();
        i += m[0].length - 1;
      } else add(i, c);
    } else if (c === "#" && !word) {
      const nl = s.indexOf("\n", i);
      i = (nl === -1 ? s.length : nl) - 1;
    } else if (c === "'") {
      const end = s.indexOf("'", i + 1);
      const stop = end === -1 ? s.length : end;
      add(i, s.slice(i + 1, stop), true);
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
      add(i, buf, true);
      i = j;
    } else if (c === "`" || (c === "\\" && s[i + 1] === "\n")) {
      // An escape or a line continuation: the next character belongs to the word.
      if (s[i + 1] !== "\n") add(i, s[i + 1] ?? "");
      i++;
    } else if (c === ";" || c === "(" || c === ")" || c === "|") endSeg();
    else if ((c === "{" || c === "}") && !word) endSeg();
    else if (c === "&") {
      // `2>&1` and `&>` are redirects; any other & ends a segment (PowerShell's call operator included).
      if ((word && /[<>]$/.test(word.value)) || s[i + 1] === ">") add(i, c);
      else endSeg();
    } else add(i, c);
  }
  endSeg();
  return segs;
}

/** The index of a segment's command word, past keywords, VAR=value prefixes and `env`, or -1. */
function commandIndex(words) {
  let i = 0;
  while (i < words.length) {
    const { value, quoted } = words[i];
    if (!quoted && KEYWORDS.has(value.toLowerCase())) i++;
    else if (ASSIGNMENT.test(value)) i++;
    else if (!quoted && value.toLowerCase() === "env") {
      i++;
      while (i < words.length && (words[i].value.startsWith("-") || ASSIGNMENT.test(words[i].value))) i++;
    } else return i;
  }
  return -1;
}

const programName = (value) =>
  value.replace(/\\/g, "/").split("/").pop().toLowerCase().replace(/\.(exe|cmd|bat|ps1)$/, "");

/** Whether a command builds Rust: cargo other than fmt, `pnpm tauri dev|build`, or a pnpm script that runs cargo. */
function buildsRust(name, args) {
  if (name === "cargo") {
    // cargo fmt compiles nothing, and the lock exists for memory, so it runs at once.
    return args.find((a) => !a.startsWith("-") && !a.startsWith("+")) !== "fmt";
  }
  if (name !== "pnpm") return false;
  const rest = args[0] === "run" || args[0] === "exec" ? args.slice(1) : args;
  if (rest[0] === "tauri") return TAURI_BUILDS.has(rest[1]);
  return args[0] !== "exec" && RUST_SCRIPTS.has(rest[0]);
}

/** The offsets of the command words to put the lock in front of. */
function routeStarts(command) {
  const starts = [];
  for (const words of segments(command)) {
    const at = commandIndex(words);
    if (at < 0) continue;
    const args = words.slice(at + 1).map((w) => w.value);
    if (buildsRust(programName(words[at].value), args)) starts.push(words[at].start);
  }
  return starts;
}

function emit(hookSpecificOutput) {
  process.stdout.write(JSON.stringify({ hookSpecificOutput: { hookEventName: "PreToolUse", ...hookSpecificOutput } }));
}

function main() {
  let input;
  try {
    input = JSON.parse(fs.readFileSync(0, "utf8"));
  } catch {
    return;
  }
  const tool = input?.tool_name;
  const toolInput = input?.tool_input;
  const command = toolInput?.command;
  if (!REWRITTEN.has(tool) && tool !== "Monitor") return;
  if (typeof command !== "string" || !command.trim()) return;
  try {
    const starts = routeStarts(command);
    if (!starts.length) return;
    if (!REWRITTEN.has(tool) || LOCK.includes("'")) {
      emit({ permissionDecision: "deny", permissionDecisionReason: MONITOR });
      return;
    }
    let rewritten = command;
    for (const at of starts.sort((a, b) => b - a)) rewritten = rewritten.slice(0, at) + PREFIX + rewritten.slice(at);
    emit({ permissionDecision: "allow", updatedInput: { ...toolInput, command: rewritten } });
  } catch (e) {
    // Fail closed for a command that may build Rust: a bug here must not let a build past the lock.
    if (/cargo|pnpm/i.test(command)) emit({ permissionDecision: "deny", permissionDecisionReason: `route-cargo failed (${e?.message}). ${MONITOR}` });
  }
}

main();

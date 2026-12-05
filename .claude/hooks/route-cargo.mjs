// PreToolUse hook for Bash, PowerShell and Monitor (#259): every cargo command, every pnpm script that builds Rust, and
// a `pnpm test` that names no test file (#296) run through the machine-wide cargo lock (cargo-lock.mjs). For Bash and PowerShell it rewrites the command in place,
// putting `node '<lock>'` in front of each such segment, and leaves the decision to the normal permission flow;
// Monitor's rewrites aren't documented, so there it refuses with the same command as a hint (for a tauri dev, the
// live-check script). Plain Node, no Claude Code variables: Copilot CLI loads this hook too.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

// Why it fails open, where the guards fail closed: it is a router, not a guard, and a broken router must not refuse every
// shell call. A helper that won't load, or a command it can't read, leaves the call unrouted with a note on stderr.
// Set from shell-words.mjs inside the try at the end, so a load failure is caught there.
let commandIndex, isTauriDev, programName, readable, tokenize;

const LOCK = path.join(path.dirname(fileURLToPath(import.meta.url)), "cargo-lock.mjs").replace(/\\/g, "/");
// The lock's path in single quotes, for each shell: Bash closes and reopens the quote around a ', PowerShell doubles it.
const QUOTED = { Bash: `'${LOCK.replace(/'/g, "'\\''")}'`, PowerShell: `'${LOCK.replace(/'/g, "''")}'` };
const prefix = (tool) => `node ${QUOTED[tool]} `;
const REWRITTEN = new Set(["Bash", "PowerShell"]);
const MONITOR =
  `Monitor commands can't be rerouted, so run cargo there through the machine-wide cargo lock, which keeps parallel builds from running rustc out of memory: ${prefix("Bash")}cargo <args>, or ${prefix("Bash")}pnpm <script>.`;
// Why a full pnpm test gets its own reason: the lock is there for Vitest timeouts, not rustc's memory.
const MONITOR_TEST =
  `Monitor commands can't be rerouted, so run a full pnpm test there through the machine-wide cargo lock, which keeps two full Vitest suites from timing each other out: ${prefix("Bash")}pnpm test <args>.`;
// Why a tauri dev gets its own hint: the bare wrapper would start the dev app against the real homes, which
// guard-shell.mjs's S6 refuses; the live-check script takes the lock and sets every scratch home.
const MONITOR_DEV =
  "The dev app runs only in a live check, through the live-check script, which takes the machine-wide cargo lock and sets every home to a scratch folder: from the checkout's root, pwsh -NoProfile -File .claude/skills/marshell-live-check/live-check.ps1 start -Scratch <new folder>, as the marshell-live-check skill says.";

// The package.json scripts that build Rust. route-cargo.test.mjs fails when an unlisted one runs cargo, a tauri dev or
// build, or calls such a script through pnpm or npm; it reads no other form (cargo-tauri, a node script).
const RUST_SCRIPTS = new Set(["build:hook", "build:hook:release", "build:installer"]);
const TAURI_BUILDS = new Set(["dev", "build"]);
// A redirection word (`2>&1`, `10>`, `>&`, `&>>`, `*>&1`, `<<<`, `<in`); a bare operator takes the next word as its target.
const REDIRECT = /^(?:\d+|[*&])?(?:>>?|<<<|<)&?(.*)$/;
// A word that names a test file or folder: Vitest then runs only what it names.
const TEST_FILE = /[\\/]|\.(?:tsx?|jsx?|mjs|cjs)$/i;

/** Whether `pnpm test`'s own arguments, past redirections and their targets, name no test file. */
function namesNoTestFile(args) {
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

// A word that may be a cargo or pnpm command word, with or without a folder, an extension or quotes. Each one found gets
// a marker, and shell-words.mjs (the guards' own reader) decides which of them are command words of code: words in
// heredoc bodies, here-strings, comments and quoted text never are.
const NAME = String.raw`(?:cargo|pnpm)(?:\.exe|\.cmd|\.bat|\.ps1)?`;
const CANDIDATE = new RegExp(
  String.raw`(?<=^|[\s;&|(){}])(?:"(?:[^"]*[\\/])?${NAME}"|'(?:[^']*[\\/])?${NAME}'|(?:[^\s;&|(){}'"<>]*[\\/])?${NAME})(?=$|[\s;&|()<>])`,
  "gi",
);
const MARKER = /^\u0001(\d+)\u0001/;
const MARKERS = /\u0001\d+\u0001/g;

/**
 * Why a command takes the lock: "rust" for cargo other than fmt, `pnpm tauri dev|build` or a pnpm script that builds
 * Rust; "test" for a `pnpm test` that names no test file; null when it runs at once.
 */
function lockKind(name, args) {
  if (name === "cargo") {
    // cargo fmt compiles nothing, and the lock exists for memory, so it runs at once.
    return args.find((a) => !a.startsWith("-") && !a.startsWith("+")) !== "fmt" ? "rust" : null;
  }
  if (name !== "pnpm") return null;
  const rest = args[0] === "run" || args[0] === "exec" ? args.slice(1) : args;
  if (rest[0] === "tauri") return TAURI_BUILDS.has(rest[1]) ? "rust" : null;
  if (args[0] === "exec") return null;
  // Why a pnpm test locks unless it names a test file (#296): two full Vitest suites at once starve each other into
  // timeouts, and failing toward the lock costs a wait where failing away from it brings the timeouts back.
  if (rest[0] === "test") return namesNoTestFile(rest.slice(1)) ? "test" : null;
  return RUST_SCRIPTS.has(rest[0]) ? "rust" : null;
}

/**
 * `starts`: the offsets in `command` of the command words to put the lock in front of; `dev`: whether one is a tauri
 * dev; `rust`: whether one builds Rust.
 */
function routeStarts(command, tool) {
  const candidates = [...command.matchAll(CANDIDATE)].map((m) => m.index);
  const starts = [];
  let dev = false;
  let rust = false;
  if (!candidates.length) return { starts, dev, rust };
  let marked = command;
  for (let k = candidates.length - 1; k >= 0; k--) {
    marked = `${marked.slice(0, candidates[k])}\u0001${k}\u0001${marked.slice(candidates[k])}`;
  }
  for (const seg of tokenize(readable(marked, tool))) {
    const at = commandIndex(seg.words);
    if (at < 0) continue;
    const m = MARKER.exec(seg.words[at].t);
    const name = programName(seg.words[at].t.replace(MARKERS, ""), true);
    const args = seg.words.slice(at + 1).map((w) => w.t.replace(MARKERS, ""));
    const kind = m ? lockKind(name, args) : null;
    if (kind) {
      starts.push(candidates[Number(m[1])]);
      if (kind === "rust") rust = true;
      if (isTauriDev(name, args)) dev = true;
    }
  }
  return { starts, dev, rust };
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
  const { starts, dev, rust } = routeStarts(command, tool);
  if (!starts.length) return;
  if (!REWRITTEN.has(tool)) {
    emit({ permissionDecision: "deny", permissionDecisionReason: dev ? MONITOR_DEV : rust ? MONITOR : MONITOR_TEST });
    return;
  }
  let rewritten = command;
  for (const at of [...new Set(starts)].sort((a, b) => b - a)) {
    rewritten = rewritten.slice(0, at) + prefix(tool) + rewritten.slice(at);
  }
  // The rewrite alone, with no permission decision: the normal permission flow (another hook's ask or deny, the
  // settings' rules) decides every call, so routing never approves what runs (the owner's decision, review round 2).
  emit({ updatedInput: { ...toolInput, command: rewritten } });
}

try {
  ({ commandIndex, isTauriDev, programName, readable, tokenize } = await import("./shell-words.mjs"));
  main();
} catch (e) {
  // fail open (see the top): the call runs unrouted
  process.stderr.write(`route-cargo: not routed, ${String(e?.message ?? e).split("\n")[0]}\n`);
}

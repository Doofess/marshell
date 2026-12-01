// PreToolUse hook for Bash, PowerShell and Monitor (#259): every cargo command, and every pnpm script that builds Rust,
// runs through the machine-wide cargo lock (cargo-lock.mjs). For Bash and PowerShell it rewrites the command in place,
// putting `node '<lock>'` in front of each such segment, and allows it when nothing else runs beside it (otherwise it
// leaves the decision to the normal permission flow); Monitor's rewrites aren't documented, so there it
// refuses with the same command as a hint. Plain Node, no Claude Code variables: Copilot CLI loads this hook too.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

// Why it fails open, where the guards fail closed: it is a router, not a guard, and a broken router must not refuse every
// shell call. A helper that won't load, or a command it can't read, leaves the call unrouted with a note on stderr.
// Set from shell-words.mjs inside the try at the end, so a load failure is caught there.
let codeOnly, commandIndex, programName, readable, substitutions, tokenize;

const LOCK = path.join(path.dirname(fileURLToPath(import.meta.url)), "cargo-lock.mjs").replace(/\\/g, "/");
// The lock's path in single quotes, for each shell: Bash closes and reopens the quote around a ', PowerShell doubles it.
const QUOTED = { Bash: `'${LOCK.replace(/'/g, "'\\''")}'`, PowerShell: `'${LOCK.replace(/'/g, "''")}'` };
const prefix = (tool) => `node ${QUOTED[tool]} `;
const REWRITTEN = new Set(["Bash", "PowerShell"]);
const MONITOR =
  `Monitor commands can't be rerouted, so run cargo there through the machine-wide cargo lock, which keeps parallel builds from running rustc out of memory: ${prefix("Bash")}cargo <args>, or ${prefix("Bash")}pnpm <script>.`;

// The package.json scripts that run cargo; route-cargo.test.mjs fails when package.json gains one that isn't listed.
const RUST_SCRIPTS = new Set(["build:hook", "build:hook:release"]);
const TAURI_BUILDS = new Set(["dev", "build"]);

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

// A redirect operator outside quotes, whatever its target; joining one stream to another (`2>&1`) writes no file.
const JOINED = /[<>]&\d/g;
// env's options that carry a command of their own (`env -S "rm -rf x" cargo test`).
const CARRIES = /^(-S|--split-string)/;

/**
 * The offsets in `command` of the command words to put the lock in front of, and whether the command is those routed
 * calls alone (`all`): no other command, no substitution, no redirect to a file, no env -S.
 */
function routeStarts(command, tool) {
  const candidates = [...command.matchAll(CANDIDATE)].map((m) => m.index);
  if (!candidates.length) return { starts: [], all: false };
  let marked = command;
  for (let k = candidates.length - 1; k >= 0; k--) {
    marked = `${marked.slice(0, candidates[k])}\u0001${k}\u0001${marked.slice(candidates[k])}`;
  }
  const body = readable(marked, tool);
  const starts = [];
  let all = substitutions(body, tool).length === 0 && !/[<>]/.test(codeOnly(body, tool).replace(JOINED, ""));
  for (const seg of tokenize(body)) {
    const at = commandIndex(seg.words);
    if (at < 0) continue;
    const m = MARKER.exec(seg.words[at].t);
    const args = seg.words.slice(at + 1).map((w) => w.t.replace(MARKERS, ""));
    if (m && buildsRust(programName(seg.words[at].t.replace(MARKERS, ""), true), args)) starts.push(candidates[Number(m[1])]);
    else all = false;
    if (seg.words.slice(0, at).some((w) => CARRIES.test(w.t))) all = false;
  }
  return { starts, all };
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
  const { starts, all } = routeStarts(command, tool);
  if (!starts.length) return;
  if (!REWRITTEN.has(tool)) {
    emit({ permissionDecision: "deny", permissionDecisionReason: MONITOR });
    return;
  }
  let rewritten = command;
  for (const at of [...new Set(starts)].sort((a, b) => b - a)) {
    rewritten = rewritten.slice(0, at) + prefix(tool) + rewritten.slice(at);
  }
  // Allow only a command made of routed calls alone: beside anything else, the normal permission flow (another hook's
  // ask or deny, the settings' rules) still decides, so routing cargo never approves what runs with it.
  emit({ ...(all ? { permissionDecision: "allow" } : {}), updatedInput: { ...toolInput, command: rewritten } });
}

try {
  ({ codeOnly, commandIndex, programName, readable, substitutions, tokenize } = await import("./shell-words.mjs"));
  main();
} catch (e) {
  // fail open (see the top): the call runs unrouted
  process.stderr.write(`route-cargo: not routed, ${String(e?.message ?? e).split("\n")[0]}\n`);
}

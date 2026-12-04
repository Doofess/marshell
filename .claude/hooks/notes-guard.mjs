// PreToolUse guard for Edit, Write, MultiEdit and NotebookEdit, wired on the scout with its notes folder:
//   node .claude/hooks/notes-guard.mjs docs/research
// It refuses a file write anywhere but that folder of the checkout the agent works in (the git root of its cwd), so a
// note can't land in another worktree or the lead's checkout either, and a scratch folder (below).
//
// Why: a scout's job is research notes, and its Write and Edit exist only for them; code, setup and plans are the
// builders' and writers'.
// The scratch folder: a path strictly under <os.tmpdir()>/marshell-scout/, shared by every scout, each in its own
// <topic> subfolder. The path has no segment named .git, and no folder from the file's up to marshell-scout holds a
// .git. Why: a probe needs files (a fake server, a recorder), and a scout with no way to write them wrote them through
// `node -e`, around this guard (SIM 0010, #295). Why one folder of the scouts' own: the rest of temp holds the lead's
// scratchpad, which it runs scripts from, and a live check's scratch homes, where a planted settings.json would run
// hooks. Why the .git rules: a checkout in it (a repo or worktree made there, or one a write of .git would make) stays
// out, and the walk stops at marshell-scout so a .git above temp (a dotfiles repo in the home folder) can't turn the
// rule off.
// What is compared: the file's longest existing prefix after realpath (8.3 short names and `..` resolved), against
// realpath(os.tmpdir()) joined with a literal marshell-scout.
// Outside this guard: hard links, and links a shell command makes at any time (dangling ones, loops, junctions planted
// before the check or between it and the write); the guards' promise covers honest calls (SIM 0005).
// Why it fails closed: input it can't read, a missing or climbing folder argument, a cwd in no checkout, a helper module
// that fails to load (imported inside the try at the end) or a crash of its own is a refusal, as a write must not land
// unchecked. What it can't catch itself (node missing, a syntax error here) the agent file's `onFailure: block` refuses.
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

// Set from lib.mjs inside the hook's try, so a load failure is a refusal.
let P, canon, findGitRoot, key, readInput, toAbs;

const FILE_TOOLS = new Set(["Edit", "Write", "MultiEdit", "NotebookEdit"]);
const WHY =
  "a scout writes only research notes, in its own worktree's notes folder, and a probe's files, in its scratch folder under the OS temp folder; code, setup and plans are the builders' and writers'.";
const SCRATCH = "marshell-scout";
const TAIL = " If you need a file elsewhere, report it; don't route around the guard.";

function emitDeny(reason) {
  const out = { hookSpecificOutput: { hookEventName: "PreToolUse", permissionDecision: "deny", permissionDecisionReason: reason } };
  process.stdout.write(JSON.stringify(out));
}

const refuse = (problem) => emitDeny(`Refused by the notes guard: ${problem}. Why: ${WHY}${TAIL}`);

function main() {
  const folder = process.argv[2] ?? "";
  const parts = folder.split(/[\\/]+/).filter(Boolean);
  if (!parts.length || path.isAbsolute(folder) || path.win32.isAbsolute(folder) || parts.some((s) => s === "." || s === "..")) {
    return refuse("it was wired with no notes folder inside the checkout, so it can't tell a note from any other file");
  }
  const input = readInput();
  if (!input || typeof input.tool_name !== "string") return refuse("it could not read its input");
  if (!FILE_TOOLS.has(input.tool_name)) return;
  const raw = input.tool_input?.file_path ?? input.tool_input?.notebook_path;
  if (typeof raw !== "string" || !raw.trim()) return refuse("the call names no file");
  const cwd = typeof input.cwd === "string" && input.cwd ? input.cwd : process.cwd();
  const root = findGitRoot(canon(toAbs(cwd)));
  if (!root) return refuse(`the working folder ${cwd} is in no checkout, so it has no notes folder`);
  const notes = key(canon(P.join(root, ...parts)));
  const file = canon(toAbs(raw, cwd));
  if (key(file).startsWith(`${notes}/`)) return;
  const scratch = P.join(canon(P.resolve(os.tmpdir())), SCRATCH);
  if (inScratch(file, scratch)) return;
  refuse(`${file} is outside the notes folder ${P.join(root, ...parts)} and outside the scratch folder ${scratch} (or in a checkout inside it)`);
}

/** True when the canonical `file` is below `scratch` and in no checkout inside it (header: scratch). */
function inScratch(file, scratch) {
  const base = key(scratch);
  if (!key(file).startsWith(`${base}/`)) return false;
  // Writing x/.git or x/.git/config would make a checkout there, which the walk below would then refuse too late.
  if (key(file).slice(base.length + 1).split("/").includes(".git")) return false;
  for (let dir = P.dirname(file); ; dir = P.dirname(dir)) {
    if (fs.existsSync(P.join(dir, ".git"))) return false; // a repo or worktree made in the scratch folder
    if (key(dir) === base) return true; // never above it: a .git over temp must not turn the rule off
    if (P.dirname(dir) === dir) return false; // can't happen past the prefix check; fail closed all the same
  }
}

try {
  ({ P, canon, findGitRoot, key, readInput, toAbs } = await import("./lib.mjs"));
  main();
} catch (e) {
  // fail closed: a crash must not let a write through unchecked
  emitDeny(`The notes guard failed (${String(e && e.message ? e.message : e).replace(/\s+/g, " ")}), so it refuses rather than let a write land unchecked; report this to the lead.`);
}

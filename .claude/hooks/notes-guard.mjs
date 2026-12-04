// PreToolUse guard for Edit, Write, MultiEdit and NotebookEdit, wired on the scout with its notes folder:
//   node .claude/hooks/notes-guard.mjs docs/research
// It refuses a file write anywhere but that folder of the checkout the agent works in (the git root of its cwd), so a
// note can't land in another worktree or the lead's checkout either, and a scratch folder (below).
//
// Why: a scout's job is research notes, and its Write and Edit exist only for them; code, setup and plans are the
// builders' and writers'.
// The scratch folder: a path under the OS temp folder (os.tmpdir()) whose folder is in no git checkout. Why: a probe
// needs files (a fake server, a recorder), and a scout with no way to write them wrote them through `node -e`, around
// this guard (SIM 0010, #295); no checkout means never the repo, a worktree or the wiki clone. Both sides are compared
// after realpath, so an 8.3 short name, a `..` or a junction can't move a path in or out. A temp folder that is a drive
// root, or is or holds the home folder, gives no scratch folder, as it would open real config (~/.claude) to the scout.
// Why it fails closed: input it can't read, a missing or climbing folder argument, a cwd in no checkout, a helper module
// that fails to load (imported inside the try at the end) or a crash of its own is a refusal, as a write must not land
// unchecked. What it can't catch itself (node missing, a syntax error here) the agent file's `onFailure: block` refuses.
import os from "node:os";
import path from "node:path";

// Set from lib.mjs inside the hook's try, so a load failure is a refusal.
let P, canon, findGitRoot, key, readInput, toAbs;

const FILE_TOOLS = new Set(["Edit", "Write", "MultiEdit", "NotebookEdit"]);
const WHY =
  "a scout writes only research notes, in its own worktree's notes folder, and probe files, in a scratch folder under the OS temp folder that is in no git checkout; code, setup and plans are the builders' and writers'.";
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
  if (inScratch(file)) return;
  refuse(`${file} is outside the notes folder ${P.join(root, ...parts)} and outside a scratch folder (under the temp folder, in no checkout)`);
}

/** True when the canonical `file` is under the OS temp folder and its folder is in no git checkout (header: scratch). */
function inScratch(file) {
  const temp = canon(P.resolve(os.tmpdir()));
  if (P.dirname(temp) === temp) return false; // a drive root holds every folder on its drive
  const home = canon(P.resolve(os.homedir()));
  if (key(home) === key(temp) || under(home, temp)) return false; // it would hold ~/.claude
  return under(file, temp) && findGitRoot(P.dirname(file)) === null;
}

/** True when `p` lies strictly below the folder `base`, both canonical. */
function under(p, base) {
  const b = key(base);
  return key(p).startsWith(b.endsWith("/") ? b : `${b}/`);
}

try {
  ({ P, canon, findGitRoot, key, readInput, toAbs } = await import("./lib.mjs"));
  main();
} catch (e) {
  // fail closed: a crash must not let a write through unchecked
  emitDeny(`The notes guard failed (${String(e && e.message ? e.message : e).replace(/\s+/g, " ")}), so it refuses rather than let a write land unchecked; report this to the lead.`);
}

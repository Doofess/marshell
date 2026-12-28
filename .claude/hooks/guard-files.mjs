// PreToolUse guard for Edit, Write, MultiEdit and NotebookEdit: rules F1, F3 and F4 of SCOPE.md's file protections.
// F2, which refused edits to SCOPE.md's owner files, was removed on the user's word (2026-11-28).
import { P, ask, canon, deny, findGitRoot, homeKey, isStackadeRoot, key, relKey, runHook, toAbs } from "./lib.mjs";

const FILE_TOOLS = new Set(["Edit", "Write", "MultiEdit", "NotebookEdit"]);

const F1 = "src/generated is written by ts-rs. Change crates/protocol and run cargo test -p stackade-protocol.";
const F3 = "Capabilities, the CSP and the API guard change only with the user's word (SCOPE.md).";
const F4 = "Real CLI configuration and StackADE data are off limits while developing (SCOPE.md).";

const ASK_FILES = new Set(["src-tauri/tauri.conf.json", "src-tauri/tauri.windows.conf.json", "crates/core/src/server/guard.rs"]);

// Why the old name's homes: they hold the owner's data from before the rename, which stays there as the backup.
const OLD_HOMES = [".marshell", ".marshell-dev"];
const REAL_DIRS = [".codex", ".stackade", ".stackade-dev", ...OLD_HOMES, ".claude", ".gemini", ".copilot", ".qwen"];

/**
 * F4: ~/.claude.json, or under REAL_DIRS (StackADE's homes, its homes under the old name, and the harnesses'), except
 * Claude's per-project memory, its settings.json (the advisor switch) and plan mode's plan files.
 */
function realConfig(fileKey) {
  const home = homeKey();
  if (fileKey === `${home}/.claude.json`) return deny(F4);
  for (const dir of REAL_DIRS) {
    const base = `${home}/${dir}`;
    if (fileKey !== base && !fileKey.startsWith(`${base}/`)) continue;
    if (dir === ".claude") {
      const rest = fileKey.slice(base.length + 1);
      if (rest === "settings.json" || /^projects\/[^/]+\/memory\/.+/.test(rest) || /^plans\/[^/]+\.md$/.test(rest)) {
        return null;
      }
    }
    return deny(F4);
  }
  return null;
}

/** F1 and F3, on a path relative to a checkout of this repo. */
function checkoutRule(rel) {
  if (rel.startsWith("src/generated/")) return deny(F1);
  if (rel.startsWith("src-tauri/capabilities/") || ASK_FILES.has(rel)) return ask(F3);
  return null;
}

runHook((input) => {
  if (!FILE_TOOLS.has(input.tool_name)) return null;
  const toolInput = input.tool_input;
  if (!toolInput || typeof toolInput !== "object") return null;
  const raw = toolInput.file_path ?? toolInput.notebook_path;
  if (typeof raw !== "string" || !raw) return null;

  const file = canon(toAbs(raw, typeof input.cwd === "string" ? input.cwd : undefined));
  const config = realConfig(key(file));
  if (config) return config;

  const root = findGitRoot(P.dirname(file));
  if (!root || !isStackadeRoot(root)) return null;
  const rel = relKey(root, file);
  return rel ? checkoutRule(rel) : null;
});

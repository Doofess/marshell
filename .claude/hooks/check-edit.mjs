// PostToolUse hook for the roster's agents that edit code: rustfmt's verdict on the Rust file the agent just edited.
//   node .claude/hooks/check-edit.mjs
// A .rs file rustfmt would change exits 2 with the diff on stderr, which Claude Code hands to the agent. Anything else,
// and anything it can't check (no rustfmt, a missing file, input it can't read), exits 0 silently.
//
// Why: the agent hears about a format finding on the edit that caused it, not from CI's format check. It is advice and
// never a refusal: the edit has already happened, and this script lets it stand whenever it cannot check it.
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

const MAX_LINES = 30;

function advice(file, diff) {
  let lines = diff.split(/\r?\n/).filter((line) => line.trim());
  if (lines.length > MAX_LINES) lines = [...lines.slice(0, MAX_LINES - 1), `... (${lines.length - MAX_LINES + 1} more lines)`];
  return [
    `rustfmt would reformat ${file} (advice: the edit stands). Fix it now, or run cargo fmt --all before you commit:`,
    ...lines.map((line) => line.replace("<stdin>", file)),
  ].join("\n");
}

/** The folder at or above `start` that holds `.git`: the checkout whose rustfmt.toml applies. */
function checkoutOf(start) {
  for (let dir = start; ; dir = path.dirname(dir)) {
    if (fs.existsSync(path.join(dir, ".git"))) return dir;
    if (path.dirname(dir) === dir) return null;
  }
}

/** The workspace's edition from the checkout's Cargo.toml, as cargo fmt would pass it. */
function editionOf(root) {
  try {
    const m = fs.readFileSync(path.join(root, "Cargo.toml"), "utf8").match(/^\s*edition\s*=\s*"(\d{4})"/m);
    if (m) return m[1];
  } catch {
    // no Cargo.toml: rustfmt's own default below
  }
  return "2021";
}

function main() {
  let input;
  try {
    input = JSON.parse(fs.readFileSync(0, "utf8"));
  } catch {
    return 0;
  }
  const given = input?.tool_input?.file_path;
  if (typeof given !== "string" || !given || path.extname(given).toLowerCase() !== ".rs") return 0;
  const file = path.resolve(typeof input.cwd === "string" && input.cwd ? input.cwd : process.cwd(), given);
  let text;
  try {
    text = fs.readFileSync(file, "utf8");
  } catch {
    return 0;
  }
  const root = checkoutOf(path.dirname(file)) ?? path.dirname(file);
  // Why stdin: rustfmt given a path also formats the modules it declares, which may be another agent's files.
  // On stdin, rustfmt reads rustfmt.toml from its working folder, and `--check` exits 0 even with a diff, so the diff
  // on stdout is the verdict.
  const r = spawnSync("rustfmt", ["--check", "--color", "never", "--edition", editionOf(root)], {
    cwd: root,
    input: text,
    encoding: "utf8",
    timeout: 30000,
  });
  if (r.error || typeof r.stdout !== "string" || !r.stdout.includes("Diff in")) return 0;
  process.stderr.write(advice(file, r.stdout));
  return 2;
}

let code = 0;
try {
  code = main();
} catch {
  code = 0; // advice only: a fault here never stands in the agent's way
}
process.exitCode = code;

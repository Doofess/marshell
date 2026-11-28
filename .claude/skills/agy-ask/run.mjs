// Runs Antigravity (agy) headless and read-only for the agy-ask skill:
//   node .claude/skills/agy-ask/run.mjs <brief file> <output file> [--timeout <seconds>]
// It starts agy itself, from an argument list with no shell and no stdin, so the brief's text and the flags never pass
// through Bash or PowerShell. The flags are fixed: plan mode, the sandbox, and a session-only empty allow list (the user's
// agy allow list would otherwise run exact commands even in plan mode). guard-shell's S9 refuses any other agy run.
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";

export const SETTINGS = '{"permissions":{"allow":[]}}';
// The Bash tool stops a call at 600 s. A run takes the timeout, plus 30 s of slack before spawnSync kills agy, plus up
// to 2 x 20 s of version checks, so 500 s keeps the whole script under 600 s.
export const DEFAULT_TIMEOUT = 500;
export const MAX_TIMEOUT = 500;

const sameFile = process.platform === "win32" ? (a, b) => a.toLowerCase() === b.toLowerCase() : (a, b) => a === b;

/** The real path of a folder, or null when it can't be resolved. */
function realDir(dir) {
  try {
    return fs.realpathSync.native(dir);
  } catch {
    return null;
  }
}

/** Whether `file` sits inside the system temp folder (the session scratchpad lives there). */
export function inTempFolder(file) {
  const tmp = realDir(os.tmpdir());
  const dir = realDir(path.dirname(file));
  if (!tmp || !dir) return false;
  const rel = path.relative(process.platform === "win32" ? tmp.toLowerCase() : tmp, process.platform === "win32" ? dir.toLowerCase() : dir);
  return rel === "" || (!rel.startsWith("..") && !path.isAbsolute(rel));
}

/** The argument list agy gets. The prompt only names the brief file, which agy reads with its file-read tool. */
export function agyArgs(brief, timeout = DEFAULT_TIMEOUT) {
  return [
    "--mode",
    "plan",
    "--sandbox",
    "--settings",
    SETTINGS,
    "--print-timeout",
    `${timeout}s`,
    "-p",
    `Read ${brief} and do what it asks. Use only your file-read, search and web tools: no file writes and no terminal commands.`,
  ];
}

/** Parses this script's own arguments, or returns an error message. */
export function parseArgs(argv) {
  const rest = [...argv];
  let timeout = DEFAULT_TIMEOUT;
  const t = rest.indexOf("--timeout");
  if (t !== -1) {
    timeout = Number(rest[t + 1]);
    rest.splice(t, 2);
    if (!Number.isInteger(timeout) || timeout < 30 || timeout > MAX_TIMEOUT) {
      return { error: `--timeout takes whole seconds from 30 to ${MAX_TIMEOUT}` };
    }
  }
  if (rest.length !== 2) return { error: "usage: node run.mjs <brief file> <output file> [--timeout <seconds>]" };
  const [brief, out] = rest.map((p) => path.resolve(p));
  if (!fs.existsSync(brief) || !fs.statSync(brief).isFile()) return { error: `no brief file at ${brief}` };
  if (!fs.existsSync(path.dirname(out))) return { error: `no folder for the output file: ${path.dirname(out)}` };
  if (fs.existsSync(out) && fs.statSync(out).isDirectory()) return { error: `the output path is a folder: ${out}` };
  // writeFileSync follows a link at the path itself, which could point at a repo file or real config.
  const link = (() => {
    try {
      return fs.lstatSync(out);
    } catch {
      return null;
    }
  })();
  if (link && (link.isSymbolicLink() || link.nlink > 1)) return { error: `the output file is a link: ${out}` };
  if (sameFile(out, brief)) return { error: "the output file can't be the brief" };
  // The answer is written with plain fs, out of the file guard's sight, so it goes only under the temp folder.
  if (!inTempFolder(out)) return { error: `the output file must be under the temp folder (${os.tmpdir()}), like the session scratchpad` };
  return { brief, out, timeout };
}

function version() {
  const r = spawnSync("agy", ["--version"], { encoding: "utf8", windowsHide: true, timeout: 20000, stdio: ["ignore", "pipe", "pipe"] });
  return r.error ? `unavailable (${r.error.code ?? r.error.message})` : r.stdout.trim();
}

function main() {
  const args = parseArgs(process.argv.slice(2));
  if (args.error) {
    process.stderr.write(`${args.error}\n`);
    process.exit(2);
  }
  const before = version();
  const r = spawnSync("agy", agyArgs(args.brief, args.timeout), {
    encoding: "utf8",
    windowsHide: true,
    stdio: ["ignore", "pipe", "pipe"],
    timeout: (args.timeout + 30) * 1000,
    maxBuffer: 16 * 1024 * 1024,
  });
  const text = `${r.stdout ?? ""}${r.stderr ? `\n${r.stderr}` : ""}`;
  fs.writeFileSync(args.out, text);
  const after = version();
  const status = r.error ? `failed to run: ${r.error.code ?? r.error.message}` : `exit ${r.status}`;
  process.stdout.write(`agy ${status}; answer in ${args.out} (${Buffer.byteLength(text)} bytes); version before ${before}, after ${after}\n`);
  if (before !== after) process.stdout.write("agy updated itself during the run: tell the user.\n");
  process.exit(r.error ? 1 : (r.status ?? 1));
}

if (process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href) main();

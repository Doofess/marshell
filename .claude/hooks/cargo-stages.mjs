// What cargo-lock.mjs needs to know about a command and the PC (#591): the stage each step takes, the target folder it
// uses, and the headroom for a second job. No queueing here. Plain Node, as the lock itself.
import { execFile } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { cargoWord, namesNoTestFile, programName } from "./shell-words.mjs";

// Why 8.6: the largest build measured took 5.6 GB of commit, and 3 GB stays in reserve; a job that has just begun hasn't claimed its memory yet, so whichever starts second needs it all.
export const NEED_FREE_GB = 8.6;
// Why under 60%: two busy jobs starve each other's tests into timeouts, and the owner works on this PC.
export const MAX_CPU = 60;

const BUILDS = new Set(["clippy", "check", "c", "build", "b"]);
const TESTS = new Set(["test", "t"]);
// The pnpm scripts that compile a dev build and nothing else.
const BUILD_SCRIPTS = new Set(["build:hook"]);

/** A command's own arguments, and those after `--`. */
function split(args) {
  const dash = args.indexOf("--");
  return dash < 0 ? [args, []] : [args.slice(0, dash), args.slice(dash + 1)];
}

function cargoNeeds(args) {
  const [own, rest] = split(args);
  const sub = own[cargoWord(own)];
  if (sub === "fmt") return [null];
  if (sub === "clean") return ["target"];
  const release = own.some((a) => a === "--release" || a === "-r" || /^--profile(=|$)/.test(a));
  if (release) return ["both"];
  if (BUILDS.has(sub)) return ["build"];
  if (!TESTS.has(sub)) return ["both"];
  if (own.includes("--no-run")) return ["build"];
  // Why alone: doc tests compile while they run, and the ignored tests are timing tests.
  if (own.includes("--doc") || rest.some((a) => a === "--ignored" || a === "--include-ignored")) return ["both"];
  return ["build", "run"];
}

function pnpmNeeds(args) {
  const rest = args[0] === "run" ? args.slice(1) : args;
  if (rest[0] === "test") return [namesNoTestFile(rest.slice(1)) ? "run" : null];
  return [BUILD_SCRIPTS.has(rest[0]) && !rest.includes("--release") ? "build" : "both"];
}

/**
 * The steps `argv` runs in, each `{ need, argv }`: `need` is the "build" or the "run" stage, "both" (also for whatever
 * this doesn't know), "target" (only its own target folder, for cargo clean) or null (no turn at all).
 * MARSHELL_CARGO_ALONE=1 takes both stages, for a second run with nothing beside it.
 */
export function stepsOf(argv, env = process.env) {
  const [program, ...args] = argv;
  const name = programName(program, true);
  const needs = name === "cargo" ? cargoNeeds(args) : name === "pnpm" ? pnpmNeeds(args) : ["both"];
  if (env.MARSHELL_CARGO_ALONE === "1" && needs[0] !== null && needs[0] !== "target") return [{ need: "both", argv }];
  if (needs.length === 1) return [{ need: needs[0], argv }];
  const [own, rest] = split(args);
  const build = [program, ...own, "--no-run", ...(args.length > own.length ? ["--", ...rest] : [])];
  return [{ need: "build", argv: build }, { need: "run", argv }];
}

/** `file` with its links resolved, as far as it exists, so two names of one folder read the same. */
function canonical(file) {
  try {
    return fs.realpathSync.native(file);
  } catch {
    const parent = path.dirname(file);
    return parent === file ? file : path.join(canonical(parent), path.basename(file));
  }
}

/** The nearest folder from `start` up whose Cargo.toml holds a workspace, else the nearest with one, else `start`. */
function workspaceRoot(start) {
  let nearest = null;
  for (let dir = start; ; dir = path.dirname(dir)) {
    try {
      if (/^\s*\[workspace[\].]/m.test(fs.readFileSync(path.join(dir, "Cargo.toml"), "utf8"))) return dir;
      nearest ??= dir;
    } catch {
      // no Cargo.toml here
    }
    if (path.dirname(dir) === dir) return nearest ?? start;
  }
}

/**
 * The cargo target folder a command uses, null for a pnpm test, which uses none. A target-dir set in a cargo config
 * file isn't read: this repo sets none.
 */
export function targetFolder(argv, cwd = process.cwd(), env = process.env) {
  const [own] = split(argv.slice(1));
  if (programName(argv[0], true) === "pnpm" && pnpmNeeds(own)[0] === "run") return null;
  const flag = (name) => {
    const i = own.findIndex((a) => a === name || a.startsWith(`${name}=`));
    return i < 0 ? undefined : own[i] === name ? own[i + 1] : own[i].slice(name.length + 1);
  };
  const named = flag("--target-dir") || env.CARGO_TARGET_DIR || env.CARGO_BUILD_TARGET_DIR;
  if (named) return canonical(path.resolve(cwd, named));
  const manifest = flag("--manifest-path");
  return path.join(canonical(workspaceRoot(manifest ? path.dirname(path.resolve(cwd, manifest)) : cwd)), "target");
}

const run = (file, args) =>
  new Promise((resolve, reject) => {
    // Why a timeout: a reading that hangs counts as no headroom, so it can't hold the line.
    execFile(file, args, { windowsHide: true, timeout: 5000 }, (e, stdout) => (e ? reject(e) : resolve(stdout)));
  });

/** The free commit in KB. Never os.freemem(), which reports RAM: commit is what runs out here. */
async function freeCommit() {
  if (process.platform === "linux") return /^MemAvailable:\s+(\d+) kB$/m.exec(fs.readFileSync("/proc/meminfo", "utf8"))[1];
  if (process.platform !== "win32") throw new Error("no reading on this platform");
  const powershell = path.join(process.env.SystemRoot || "C:\\Windows", "System32", "WindowsPowerShell", "v1.0", "powershell.exe");
  return await run(powershell, ["-NoProfile", "-NonInteractive", "-Command", "(Get-CimInstance Win32_OperatingSystem).FreeVirtualMemory"]);
}

/** The CPU's busy share between two os.cpus() readings, in percent. */
function busy(before, after) {
  const sum = (cpus, of) => cpus.reduce((total, { times }) => total + of(times), 0);
  const all = (t) => t.user + t.nice + t.sys + t.idle + t.irq;
  const idle = sum(after, (t) => t.idle) - sum(before, (t) => t.idle);
  return 100 * (1 - idle / (sum(after, all) - sum(before, all)));
}

/** `{ freeGb, cpu }` now, which takes about six seconds; null when it can't be read. */
export async function headroom() {
  try {
    let kb, cpu;
    // The tests' stand-in, only with a lock folder of their own: a script that prints "<KB> <CPU %>".
    if (process.env.MARSHELL_CARGO_LOCK_DIR && process.env.MARSHELL_CARGO_HEADROOM) {
      [kb, cpu] = (await run(process.execPath, [process.env.MARSHELL_CARGO_HEADROOM])).trim().split(" ");
    } else {
      const before = os.cpus();
      await new Promise((r) => setTimeout(r, 5000));
      cpu = busy(before, os.cpus());
      kb = await freeCommit();
    }
    const reading = { freeGb: Number.parseFloat(kb) / 1024 ** 2, cpu: Number.parseFloat(cpu) };
    return Number.isFinite(reading.freeGb) && Number.isFinite(reading.cpu) ? reading : null;
  } catch {
    return null;
  }
}

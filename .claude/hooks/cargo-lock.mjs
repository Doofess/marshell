// The machine-wide cargo lock (#259): `node .claude/hooks/cargo-lock.mjs cargo <args>` waits for a free slot, runs the
// command, and frees the slot when it ends. guard-shell.mjs (S10) refuses cargo run any other way, for every agent CLI
// that loads the project hooks. Plain Node, no dependencies, and no Claude Code variables: Copilot CLI runs it too.
import { spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

// Why one slot at -j 4: rustc ran out of memory above -j 4, and a shared target folder breaks tests because they compile in another worktree's manifest path.
export const SLOTS = 1;
export const JOBS = "4";

const POLL_MS = 250;
// A slot file that can't be read yet is being written; past this age its writer died between creating and writing it.
const UNREADABLE_GRACE_MS = 5000;

/** The lock's folder: MARSHELL_CARGO_LOCK_DIR (tests), else one per user on this machine. */
function lockDir() {
  if (process.env.MARSHELL_CARGO_LOCK_DIR) return process.env.MARSHELL_CARGO_LOCK_DIR;
  const base = process.env.LOCALAPPDATA || path.join(os.homedir(), ".cache");
  return path.join(base, "marshell-cargo-lock");
}

const slotPath = (dir, i) => path.join(dir, `slot-${i}.lock`);

function alive(pid) {
  if (!Number.isInteger(pid) || pid <= 0) return false;
  try {
    process.kill(pid, 0);
    return true;
  } catch (e) {
    return e.code === "EPERM";
  }
}

function readText(file) {
  try {
    return fs.readFileSync(file, "utf8");
  } catch {
    return null;
  }
}

/** The holder of a slot as `{ text, holder, stale }`, or null when the slot is free. */
function inspect(file) {
  const text = readText(file);
  if (text === null) return null;
  let holder = null;
  try {
    holder = JSON.parse(text);
  } catch {
    // being written, or left half written
  }
  if (!holder || typeof holder !== "object") {
    let age = 0;
    try {
      age = Date.now() - fs.statSync(file).mtimeMs;
    } catch {
      return null;
    }
    return { text, holder: null, stale: age > UNREADABLE_GRACE_MS };
  }
  // The slot is held while the wrapper that claimed it runs: on Windows the command dies with it (libuv's job object).
  return { text, holder, stale: !alive(holder.pid) };
}

/** Frees a slot whose holder is gone, under a short-lived breaker file so two waiters never free a live claim. */
function breakStale(file, staleText) {
  const breaker = `${file}.break`;
  let fd;
  try {
    fd = fs.openSync(breaker, "wx");
  } catch (e) {
    if (e.code !== "EEXIST") throw e;
    // A breaker that died mid-break leaves its file behind; a break takes milliseconds.
    try {
      if (Date.now() - fs.statSync(breaker).mtimeMs > 10000) fs.rmSync(breaker, { force: true });
    } catch {
      // gone already
    }
    return;
  }
  try {
    if (readText(file) === staleText) fs.rmSync(file, { force: true });
  } finally {
    fs.closeSync(fd);
    fs.rmSync(breaker, { force: true });
  }
}

/** Claims a free slot, freeing stale ones on the way. Returns its path, or `{ busy }` with the holders seen. */
function tryClaim(dir, record) {
  const busy = [];
  for (let i = 0; i < SLOTS; i++) {
    const file = slotPath(dir, i);
    try {
      const fd = fs.openSync(file, "wx");
      try {
        fs.writeSync(fd, JSON.stringify(record));
      } finally {
        fs.closeSync(fd);
      }
      return { file };
    } catch (e) {
      if (e.code !== "EEXIST") throw e;
    }
    const seen = inspect(file);
    if (seen?.stale) {
      breakStale(file, seen.text);
      i--; // try the same slot again
      continue;
    }
    if (seen) busy.push(seen.holder);
  }
  return { busy };
}

function describeHolder(holder) {
  if (!holder) return "another command";
  const since = holder.started ? ` since ${new Date(holder.started).toLocaleTimeString()}` : "";
  return `PID ${holder.pid}${since}`;
}

async function main(argv) {
  if (argv.length === 0) {
    process.stderr.write("usage: node .claude/hooks/cargo-lock.mjs cargo <args>\n");
    return 2;
  }
  const dir = lockDir();
  fs.mkdirSync(dir, { recursive: true });
  const record = { pid: process.pid, started: Date.now(), cwd: process.cwd(), command: argv.join(" ") };

  let claim = tryClaim(dir, record);
  if (!claim.file) {
    process.stderr.write(
      `Waiting for the cargo lock, held by ${claim.busy.map(describeHolder).join(", ")}: one cargo command runs at a time on this PC.\n`,
    );
    while (!claim.file) {
      await new Promise((r) => setTimeout(r, POLL_MS));
      claim = tryClaim(dir, { ...record, started: Date.now() });
    }
    process.stderr.write("Got the cargo lock.\n");
  }
  const file = claim.file;
  const ours = () => {
    try {
      return JSON.parse(readText(file) ?? "null")?.pid === process.pid;
    } catch {
      return false;
    }
  };
  const release = () => {
    if (ours()) fs.rmSync(file, { force: true });
  };
  process.on("exit", release);

  const env = { ...process.env };
  if (!env.CARGO_BUILD_JOBS) env.CARGO_BUILD_JOBS = JOBS;
  const child = spawn(argv[0], argv.slice(1), { stdio: "inherit", env, windowsHide: true });
  for (const signal of ["SIGINT", "SIGTERM", "SIGHUP", "SIGBREAK"]) {
    try {
      process.on(signal, () => {
        child.kill();
        release();
        process.exit(130);
      });
    } catch {
      // a signal this platform doesn't have
    }
  }
  return await new Promise((resolve) => {
    child.on("error", (e) => {
      process.stderr.write(`cargo-lock: could not start ${argv[0]}: ${e.message}\n`);
      resolve(127);
    });
    child.on("close", (code) => resolve(code ?? 1));
  });
}

process.exitCode = await main(process.argv.slice(2));

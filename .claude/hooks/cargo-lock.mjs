// The machine-wide cargo lock (#259): `node .claude/hooks/cargo-lock.mjs cargo <args>` waits for a free slot, runs the
// command, and frees the slot when it ends. route-cargo.mjs puts it in front of every cargo command (but cargo fmt),
// every pnpm script that builds Rust and a pnpm test that names no test file, for every agent CLI that loads the project hooks. Plain Node, no dependencies, and
// no Claude Code variables: Copilot CLI runs it too.
import { spawn } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";

// Why one slot at -j 4: rustc ran out of memory above -j 4, and a shared target folder breaks tests because they compile in another worktree's manifest path.
export const SLOTS = 1;
export const JOBS = "4";

const POLL_MS = 250;
const WIN = process.platform === "win32";

/** The lock's folder, for the records and (off Windows) the sockets: MARSHELL_CARGO_LOCK_DIR (tests), else per user. */
function lockDir() {
  if (process.env.MARSHELL_CARGO_LOCK_DIR) return process.env.MARSHELL_CARGO_LOCK_DIR;
  const base = process.env.LOCALAPPDATA || path.join(os.homedir(), ".cache");
  return path.join(base, "marshell-cargo-lock");
}

// A slot is held by listening on a named pipe (Windows) or a unix socket, which the OS frees the moment its holder dies,
// so neither a killed wrapper nor a reused PID can keep it. The wrapper holds it until its command ends. Known limits:
// a killed wrapper's command can run on after the slot is freed: on Linux and macOS always, and on Windows when the
// target is a .cmd (pnpm), whose grandchild (pnpm's node, and the cargo it starts) leaves the wrapper's job object.
function slotAddress(dir, i) {
  if (!WIN) return path.join(dir, `slot-${i}.sock`);
  // A lock folder of its own (the tests) gets pipes of its own; the real lock's pipes are one set per machine.
  const own = process.env.MARSHELL_CARGO_LOCK_DIR
    ? `-${crypto.createHash("sha256").update(path.resolve(dir).toLowerCase()).digest("hex").slice(0, 16)}`
    : "";
  return `\\\\.\\pipe\\marshell-cargo-slot${own}-${i}`;
}

// What a waiter shows: the holder's PID, command and start. Only the message reads it; it never decides who holds.
const recordPath = (dir, i) => path.join(dir, `slot-${i}.lock`);

/** Listens on `address`: the server when the slot was free, null when someone holds it. */
function listen(address) {
  return new Promise((resolve, reject) => {
    const server = net.createServer((socket) => socket.destroy());
    server.once("error", (e) => (e.code === "EADDRINUSE" ? resolve(null) : reject(e)));
    server.listen(address, () => {
      server.unref();
      resolve(server);
    });
  });
}

/** Whether something listens on a unix socket file; a file nobody listens on is left by a holder that died. */
function listening(address) {
  return new Promise((resolve) => {
    const socket = net.connect(address);
    socket.once("connect", () => {
      socket.destroy();
      resolve(true);
    });
    socket.once("error", (e) => resolve(e.code !== "ECONNREFUSED" && e.code !== "ENOENT"));
  });
}

/** Removes a dead holder's socket file, under a short-lived breaker file so two waiters never remove a live one. */
async function breakStale(address) {
  const breaker = `${address}.break`;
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
    if (!(await listening(address))) fs.rmSync(address, { force: true });
  } finally {
    fs.closeSync(fd);
    fs.rmSync(breaker, { force: true });
  }
}

function readRecord(dir, i) {
  try {
    return JSON.parse(fs.readFileSync(recordPath(dir, i), "utf8"));
  } catch {
    return null;
  }
}

/** Claims a free slot. Returns `{ server, slot }`, or `{ busy }` with the records of the holders seen. */
async function tryClaim(dir, record) {
  const busy = [];
  for (let i = 0; i < SLOTS; i++) {
    const address = slotAddress(dir, i);
    let server = await listen(address);
    if (!server && !WIN && !(await listening(address))) {
      await breakStale(address);
      server = await listen(address);
    }
    if (server) {
      try {
        fs.writeFileSync(recordPath(dir, i), JSON.stringify(record));
      } catch {
        // the record is only for the waiting message
      }
      return { server, slot: i };
    }
    busy.push(readRecord(dir, i));
  }
  return { busy };
}

function describeHolder(holder) {
  if (!holder?.pid) return "another command";
  const since = holder.started ? ` since ${new Date(holder.started).toLocaleTimeString()}` : "";
  const what = holder.command ? ` (${holder.command})` : "";
  return `PID ${holder.pid}${what}${since}`;
}

const CMD_META = /([()\][%!^"`<>&|;, *?])/g;

/**
 * One argument for a .cmd or .bat run through cmd.exe: quoted for the program's own parser, then cmd's metacharacters
 * escaped with ^ twice, because cmd parses the line once for `/c` and again when the script expands %* (pnpm.cmd does).
 */
function cmdArg(arg) {
  const quoted = `"${String(arg).replace(/(\\*)"/g, '$1$1\\"').replace(/(\\*)$/, "$1$1")}"`;
  return quoted.replace(CMD_META, "^$1").replace(CMD_META, "^$1");
}

/**
 * What to spawn for `program args`. Node can't start a .cmd or .bat itself (pnpm is pnpm.cmd on Windows), so one found
 * on PATH by its bare name, or named outright, runs through cmd.exe with each argument escaped.
 */
function commandLine(program, args, env) {
  if (!WIN) return [program, args, {}];
  let found = program;
  if (!/[\\/]/.test(program) && !path.extname(program)) {
    const pathKey = Object.keys(env).find((k) => k.toLowerCase() === "path");
    const dirs = (pathKey ? env[pathKey] : "").split(";").filter(Boolean);
    const exts = (env.PATHEXT || ".COM;.EXE;.BAT;.CMD").split(";").filter(Boolean);
    search: for (const dir of dirs) {
      for (const ext of exts) {
        const candidate = path.join(dir, program + ext);
        try {
          if (fs.statSync(candidate).isFile()) {
            found = candidate;
            break search;
          }
        } catch {
          // not here
        }
      }
    }
  }
  if (!/\.(cmd|bat)$/i.test(found)) return [program, args, {}];
  const line = [found.replace(CMD_META, "^$1"), ...args.map(cmdArg)].join(" ");
  return [env.ComSpec || "cmd.exe", ["/d", "/s", "/c", `"${line}"`], { windowsVerbatimArguments: true }];
}

async function main(argv) {
  if (argv.length === 0) {
    process.stderr.write("usage: node .claude/hooks/cargo-lock.mjs cargo <args>\n");
    return 2;
  }
  const dir = lockDir();
  fs.mkdirSync(dir, { recursive: true });
  const record = () => ({ pid: process.pid, started: Date.now(), cwd: process.cwd(), command: argv.join(" ") });

  let claim = await tryClaim(dir, record());
  if (!claim.server) {
    process.stderr.write(
      `Waiting for the cargo lock, held by ${claim.busy.map(describeHolder).join(", ")}: one command under the lock runs at a time on this PC.\n`,
    );
    while (!claim.server) {
      await new Promise((r) => setTimeout(r, POLL_MS));
      claim = await tryClaim(dir, record());
    }
    process.stderr.write("Got the cargo lock.\n");
  }
  const { server, slot } = claim;
  const release = () => {
    server.close();
    if (readRecord(dir, slot)?.pid === process.pid) fs.rmSync(recordPath(dir, slot), { force: true });
  };
  process.on("exit", release);

  const env = { ...process.env };
  if (!env.CARGO_BUILD_JOBS) env.CARGO_BUILD_JOBS = JOBS;
  const [program, args, extra] = commandLine(argv[0], argv.slice(1), env);
  const child = spawn(program, args, { stdio: "inherit", env, windowsHide: true, ...extra });
  for (const signal of ["SIGINT", "SIGTERM", "SIGHUP", "SIGBREAK"]) {
    try {
      process.on(signal, () => {
        child.kill();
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

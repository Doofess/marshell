// The machine-wide cargo lock (#259, #591): `node .claude/hooks/cargo-lock.mjs cargo <args>` waits for its turn, runs the
// command, and gives its turn up when it ends. route-cargo.mjs puts it in front of every cargo command (but cargo fmt),
// every pnpm script that builds Rust and a pnpm test that names no test file, for every harness that loads the project
// hooks. Plain Node, no dependencies, and no Claude Code variables: Copilot CLI runs it too.
//
// Turns go by arrival. There are two stages, a build and a run, with at most one job in each (cargo-stages.mjs says which
// a command takes); a cargo test builds in the one, then runs in the other. A job starts beside a busy other stage only
// while the overlap is on and the PC has the headroom. Everything that decides is a claim the OS holds and drops when
// its process dies, and one listing shows them all:
//   0            the build stage: the one slot older copies of this script know
//   0-new        beside 0, a copy that knows the stages; 0 without it is an old copy, which may be doing anything
//   run          the run stage
//   target-<h>   a cargo target folder in use
//   line-<arrival>-<pid>-<need>   a waiter's place; between a cargo test's two steps, `-<h>` after it is the target
//                folder it still holds
import { spawn } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { MAX_CPU, NEED_FREE_GB, headroom, stepsOf, targetFolder } from "./cargo-stages.mjs";

// Why one job in each stage, at -j 4: rustc ran out of memory above -j 4, two full suites time each other out, and a shared target folder breaks tests because they compile in another worktree's manifest path.
export const JOBS = "4";
// Why a file, off when it is missing: every copy reads it before each start, so deleting it brings back one job at a time at once if overlapped runs fail and pass alone.
export const OVERLAP_FILE = "overlap-on";

const POLL_MS = 250;
const WIN = process.platform === "win32";

/** The lock's folder, for the records and (off Windows) the sockets: STACKADE_CARGO_LOCK_DIR (tests), else per user. */
function lockDir() {
  if (process.env.STACKADE_CARGO_LOCK_DIR) return process.env.STACKADE_CARGO_LOCK_DIR;
  const base = process.env.LOCALAPPDATA || path.join(os.homedir(), ".cache");
  // Why the app's old name, here and in PIPE: older worktrees take the lock by it, and under another name both would build
  // at once and run the PC out of memory.
  return path.join(base, "marshell-cargo-lock");
}

const DIR = lockDir();
const sha16 = (text) => crypto.createHash("sha256").update(text).digest("hex").slice(0, 16);

// A claim is held by listening on a named pipe (Windows) or a unix socket, which the OS frees the moment its holder dies,
// so neither a killed wrapper nor a reused PID can keep it. The wrapper holds it until its command ends. Known limits:
// a killed wrapper's command can run on after the claim is freed: on Linux and macOS always, and on Windows when the
// target is a .cmd (pnpm), whose grandchild (pnpm's node, and the cargo it starts) leaves the wrapper's job object.
// A lock folder of its own (the tests) gets pipes of its own; the real lock's pipes are one set per machine.
const PIPE = `marshell-cargo-slot${process.env.STACKADE_CARGO_LOCK_DIR ? `-${sha16(path.resolve(DIR).toLowerCase())}` : ""}-`;
const address = (name) => (WIN ? `\\\\.\\pipe\\${PIPE}${name}` : path.join(DIR, `slot-${name}.sock`));
// Why anchored: the real lock's pipes have no hash, so its prefix also matches the tests' pipes, which are not its own.
const CLAIM = /^(?:0|0-new|run|target-[0-9a-f]{16}|line-\d{15}-\d+-(?:build|run|both)(?:-[0-9a-f]{16})?)$/;

// What a waiter shows: the holder's PID, command and start. Only the messages read it; it never decides who holds.
const recordPath = (name) => path.join(DIR, `slot-${name}.lock`);

/** Listens on `address`: the server when the claim was free, null when someone holds it. */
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

function readRecord(name) {
  try {
    return JSON.parse(fs.readFileSync(recordPath(name), "utf8"));
  } catch {
    return null;
  }
}

const COMMAND = process.argv.slice(2).join(" ");
const held = new Map(); // each claim this process holds, by name, with its server

/** Takes every claim in `names` it doesn't hold yet, or none of them. Returns the ones it took, null when one is held. */
async function claim(names) {
  const taken = [];
  for (const name of names) {
    if (held.has(name)) continue;
    let server = await listen(address(name));
    if (!server && !WIN && !(await listening(address(name)))) {
      await breakStale(address(name));
      server = await listen(address(name));
    }
    if (!server) {
      release(taken);
      return null;
    }
    held.set(name, server);
    taken.push(name);
    if (name.startsWith("line-")) continue;
    try {
      fs.writeFileSync(recordPath(name), JSON.stringify({ pid: process.pid, started: Date.now(), cwd: process.cwd(), command: COMMAND }));
    } catch {
      // the record is only for the messages
    }
  }
  return taken;
}

/** Drops the claims in `names`, the last first: 0-new must go before 0, or a new holder of 0 would look like an old copy. */
function release(names) {
  for (const name of [...names].reverse()) {
    const server = held.get(name);
    if (!server) continue;
    held.delete(name);
    try {
      if (!name.startsWith("line-") && readRecord(name)?.pid === process.pid) fs.rmSync(recordPath(name), { force: true });
    } catch {
      // a record that can't be deleted must not keep the claim: it is only for the messages
    }
    server.close();
  }
}

/** The names of every claim held now by another process; null when they can't be listed. */
async function othersClaims() {
  try {
    if (WIN) {
      return new Set(
        fs
          .readdirSync("\\\\.\\pipe\\")
          .filter((pipe) => pipe.startsWith(PIPE))
          .map((pipe) => pipe.slice(PIPE.length))
          .filter((name) => CLAIM.test(name) && !held.has(name)),
      );
    }
    const names = new Set();
    for (const file of fs.readdirSync(DIR)) {
      const name = /^slot-(.+)\.sock$/.exec(file)?.[1];
      if (!name || !CLAIM.test(name) || held.has(name)) continue;
      if (await listening(address(name))) names.add(name);
      // A dead waiter's file. Why only an old one: a socket's file is there a moment before it listens.
      else if (name.startsWith("line-") && Date.now() - fs.statSync(address(name)).mtimeMs > 10000) fs.rmSync(address(name), { force: true });
    }
    return names;
  } catch {
    return null;
  }
}

/** The places in line among `claims`, the oldest first. */
function inLine(claims) {
  return [...claims]
    .map((name) => /^line-(\d+)-(\d+)-([a-z]+)(?:-(\w+))?$/.exec(name))
    .filter(Boolean)
    .map(([, arrival, pid, need, holds]) => ({ arrival: Number(arrival), pid: Number(pid), need, holds: holds && `target-${holds}` }))
    .sort((a, b) => a.arrival - b.arrival || a.pid - b.pid);
}

function describeHolder(holder) {
  if (!holder?.pid) return "another command";
  const since = holder.started ? ` since ${new Date(holder.started).toLocaleTimeString()}` : "";
  const what = holder.command ? ` (${holder.command})` : "";
  return `PID ${holder.pid}${what}${since}`;
}

/** Who holds the claims in `names`, each holder once. */
const holders = (names) => [...new Set(names.map((name) => describeHolder(readRecord(name))))].join(", ");

const STAGES = { build: ["0", "0-new"], run: ["run"], both: ["0", "0-new", "run"] };

/**
 * What the waiter `me` (`{ need, arrival, target }`) does now: `{ start: [claims] }`, `{ measure: true }` when only the
 * headroom is missing, `{ after: arrival }` to move behind that place, or `{ wait: why }`. `measured` says a reading just now had room for a second job.
 */
function decide(me, claims, measured) {
  // Why a listing that fails means both stages: the claims themselves still keep two jobs apart, and only those are left.
  if (!claims) return { start: [...me.target, ...STAGES.both] };
  const line = inLine(claims);
  // Why it moves back: a cargo test that built is waiting to run from the folder `me` needs, so it goes first. An older
  // place can still turn up after it started (a clock set back, a waiter slow to take its place), and then each would
  // wait for the other for ever.
  const holder = line.find((w) => me.target.includes(w.holds));
  if (holder && holder.arrival >= me.arrival) return { after: holder.arrival };
  const overlap = fs.existsSync(path.join(DIR, OVERLAP_FILE));
  // Why every job holds both stages with the overlap off, a suite too: an old copy sees only 0, and would start beside it.
  const need = overlap ? me.need : "both";
  const old = claims.has("0") && !claims.has("0-new");
  const busy = { build: claims.has("0"), run: claims.has("run") || old };
  const running = ["0", "run"].filter((name) => claims.has(name));
  if (need === "both" ? busy.build || busy.run : busy[need]) {
    const rule = overlap ? "one build and one test run at a time on this PC, and a live check alone" : "one command under the lock runs at a time on this PC";
    return { wait: `held by ${holders(running)}: ${rule}.` };
  }
  if (me.target.some((name) => claims.has(name))) return { wait: `held by ${holders(me.target)}, which uses the same target folder.` };
  // Why a waiter for both stages stops everyone behind it: a live check would never find both free otherwise.
  const ahead = line.filter((w) => w.arrival < me.arrival || (w.arrival === me.arrival && w.pid < process.pid));
  if (ahead.some((w) => need === "both" || w.need === "both" || w.need === need)) {
    return { wait: `${running.length ? `held by ${holders(running)}, ` : ""}behind older commands in line.` };
  }
  // Why only the oldest starts when nothing runs: it needs no reading, and a second one beside it does.
  if (!running.length) return ahead.length ? { wait: "behind older commands in line." } : { start: [...me.target, ...STAGES[need]] };
  return need === "both" || measured ? { start: [...me.target, ...STAGES[need]], beside: true } : { measure: true, running };
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const said = new Set();
/** Prints why it waits, once for each reason. */
function say(why, key = why) {
  if (!said.has(key)) process.stderr.write(`Waiting for the cargo lock, ${why}\n`);
  said.add(key);
}

/** Waits until `target` is idle and takes it: cargo clean compiles nothing, so it needs no stage and no place in line. */
async function takeTarget(target) {
  for (;;) {
    const claims = await othersClaims();
    // Why an old copy counts as in every target folder: it claims none, so it may be building in this one.
    const old = claims?.has("0") && !claims.has("0-new");
    if (!old && (await claim(target))) return;
    say(`held by ${holders(old ? ["0"] : target)}, which may be using this target folder.`);
    await sleep(POLL_MS);
  }
}

/** Takes `me`'s place in line, waits for its turn, takes its claims and leaves the line. */
async function takeTurn(me) {
  const holds = me.target.filter((name) => held.has(name)).map((name) => name.replace("target", ""));
  const placeAt = (arrival) => `line-${String(arrival).padStart(15, "0")}-${process.pid}-${me.need}${holds.join("")}`;
  let place = placeAt(me.arrival);
  await claim([place]);
  // Why only now: a cargo test's place is back in line before its build stage is free, so nothing later gets in between,
  // and it waits for the run stage without holding the build stage, so the two can't deadlock.
  release(STAGES.build);
  for (let measured = false; ; ) {
    const next = decide(me, await othersClaims(), measured);
    measured = false;
    if (next.after) {
      me.arrival = next.after + 1;
      const back = placeAt(me.arrival);
      await claim([back]);
      release([place]);
      place = back;
      continue;
    }
    const taken = next.start && (await claim(next.start));
    if (taken) {
      // Why look again: one listing isn't a single moment, and an old copy never looks, so the other stage may have
      // just started too; a job that didn't measure then steps back.
      const now = await othersClaims();
      if (next.beside || !now || !(now.has("run") || now.has("0"))) break;
      release(taken);
    } else if (next.wait) say(next.wait);
    else if (next.measure) {
      const room = await headroom();
      measured = room !== null && room.freeGb >= NEED_FREE_GB && room.cpu < MAX_CPU;
      if (measured) continue;
      const have = room ? `it has ${room.freeGb.toFixed(1)} GB and ${Math.round(room.cpu)}% now` : "they can't be read, so one job runs at a time";
      const who = holders(next.running);
      say(`held by ${who}: a second job beside it needs ${NEED_FREE_GB} GB of commit free and the CPU under ${MAX_CPU}%, and ${have}.`, `${who} ${room !== null}`);
    }
    await sleep(POLL_MS);
  }
  release([place]);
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

/** Adds the job in the other stage, if one runs there now, to `beside`. */
async function noteOthers(beside) {
  const claims = await othersClaims();
  for (const name of ["0", "run"]) {
    if (!claims?.has(name)) continue;
    const holder = readRecord(name);
    beside.set(holder?.pid, describeHolder(holder));
  }
}

let child = null; // the command running now, for the signals

/** Runs `argv` and resolves with its exit code. */
function run(argv) {
  const env = { ...process.env };
  if (!env.CARGO_BUILD_JOBS) env.CARGO_BUILD_JOBS = JOBS;
  const [program, args, extra] = commandLine(argv[0], argv.slice(1), env);
  child = spawn(program, args, { stdio: "inherit", env, windowsHide: true, ...extra });
  return new Promise((resolve) => {
    child.on("error", (e) => {
      process.stderr.write(`cargo-lock: could not start ${argv[0]}: ${e.message}\n`);
      resolve(127);
    });
    child.on("close", (code) => resolve(code ?? 1));
  });
}

async function main(argv) {
  if (argv.length === 0) {
    process.stderr.write("usage: node .claude/hooks/cargo-lock.mjs cargo <args>\n");
    return 2;
  }
  fs.mkdirSync(DIR, { recursive: true });
  process.on("exit", () => release([...held.keys()]));
  for (const signal of ["SIGINT", "SIGTERM", "SIGHUP", "SIGBREAK"]) {
    try {
      process.on(signal, () => {
        child?.kill();
        process.exit(130);
      });
    } catch {
      // a signal this platform doesn't have
    }
  }

  const steps = stepsOf(argv);
  const folder = targetFolder(argv);
  const target = folder ? [`target-${sha16(WIN ? folder.toLowerCase() : folder)}`] : [];
  // Why one past the newest: a clock set back would put a new arrival ahead of waiters already in line.
  const newest = inLine((await othersClaims()) ?? []).at(-1);
  const me = { need: null, arrival: Math.max(Date.now(), (newest?.arrival ?? 0) + 1), target };
  const beside = new Map(); // each job seen running in the other stage, by PID
  let code = 0;
  for (const { need, argv: command } of steps) {
    if (need === "target") await takeTarget(target);
    // With the overlap off its build took both stages, and it keeps them for its tests.
    else if (need && !held.has("run")) {
      me.need = need;
      await takeTurn(me);
    }
    if (said.size) process.stderr.write("Got the cargo lock.\n");
    said.clear();
    const watched = need === "build" || need === "run";
    if (watched) await noteOthers(beside);
    const watch = watched && setInterval(() => noteOthers(beside), POLL_MS).unref();
    code = await run(command);
    clearInterval(watch);
    if (steps.length === 1) break;
    if (code !== 0 && need === "build") process.stderr.write(`cargo-lock: the build failed (exit ${code}), so no test ran.\n`);
    if (code !== 0) break;
    if (need === "build") process.stderr.write("cargo-lock: built, waiting to run the tests.\n");
  }
  if (beside.size) {
    process.stderr.write(`Ran beside ${[...beside.values()].join(", ")}. Before acting on a failure, run it once more alone, with STACKADE_CARGO_ALONE=1.\n`);
  }
  return code;
}

process.exitCode = await main(process.argv.slice(2));

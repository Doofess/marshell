// Tests for the machine-wide cargo lock (#259). Each case runs cargo-lock.mjs as a child process around a stand-in for
// cargo (a node script that logs when it starts and ends), with a lock folder of its own, so no real build runs and the
// real lock is never touched.
import { test, describe, after, afterEach } from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const LOCK = path.join(HERE, "cargo-lock.mjs");

const created = [];
function tmp(prefix) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
  created.push(dir);
  return dir;
}
after(() => {
  for (const dir of created) fs.rmSync(dir, { recursive: true, force: true });
});

// The stand-in for cargo: logs `start <name> <time> <pid> <CARGO_BUILD_JOBS>`, waits `ms`, logs `end <name> <time>` and
// exits with `code`.
const STAND_IN = `
import fs from "node:fs";
const [log, name, ms, code] = process.argv.slice(2);
fs.appendFileSync(log, \`start \${name} \${Date.now()} \${process.pid} \${process.env.CARGO_BUILD_JOBS ?? "-"}\\n\`);
setTimeout(() => {
  fs.appendFileSync(log, \`end \${name} \${Date.now()}\\n\`);
  process.exit(Number(code ?? 0));
}, Number(ms));
`;

/** A fresh lock folder and log, with the stand-in written beside them. */
function setup() {
  const dir = tmp("cargo-lock-");
  const standIn = path.join(dir, "stand-in.mjs");
  fs.writeFileSync(standIn, STAND_IN);
  return { lockDir: path.join(dir, "lock"), log: path.join(dir, "log.txt"), standIn };
}

/** The log's lines as `{ kind, name, at, pid, jobs }`. */
function lines(log) {
  if (!fs.existsSync(log)) return [];
  return fs
    .readFileSync(log, "utf8")
    .split("\n")
    .filter(Boolean)
    .map((l) => {
      const [kind, name, at, pid, jobs] = l.split(" ");
      return { kind, name, at: Number(at), pid: Number(pid), jobs };
    });
}
const line = (log, kind, name) => lines(log).find((l) => l.kind === kind && l.name === name);

/** process.env without any of Claude Code's variables, as Copilot CLI or a plain terminal would run it. */
function plainEnv(extra = {}) {
  const env = {};
  for (const [k, v] of Object.entries(process.env)) if (!/^CLAUDE/i.test(k)) env[k] = v;
  return { ...env, ...extra };
}

// Every wrapper a test starts, so one that hangs is killed (by its PID) and the run ends with a failure, not a hang.
const started = [];
after(() => {
  for (const child of started) if (child.exitCode === null && child.signalCode === null) child.kill("SIGKILL");
});

/** Starts the lock around `program args`; resolves with its exit code and stderr when it closes. */
function wrap(s, program, args, { env = {}, cwd } = {}) {
  const child = spawn(process.execPath, [LOCK, program, ...args], {
    env: plainEnv({ MARSHELL_CARGO_LOCK_DIR: s.lockDir, ...env }),
    windowsHide: true,
    cwd,
  });
  started.push(child);
  let stderr = "";
  child.stderr.on("data", (d) => (stderr += d));
  child.stdout.resume();
  const done = new Promise((resolve) => child.on("close", (status) => resolve({ status, stderr })));
  return { child, done };
}

/** Starts the stand-in through the lock; resolves with its exit code and stderr when it closes. */
function locked(s, name, ms, { code = 0, env = {} } = {}) {
  const child = spawn(process.execPath, [LOCK, process.execPath, s.standIn, s.log, name, String(ms), String(code)], {
    env: plainEnv({ MARSHELL_CARGO_LOCK_DIR: s.lockDir, ...env }),
    windowsHide: true,
  });
  started.push(child);
  let stderr = "";
  child.stderr.on("data", (d) => (stderr += d));
  child.stdout.resume();
  const done = new Promise((resolve) => child.on("close", (status) => resolve({ status, stderr })));
  return { child, done };
}

async function until(check, what, ms = 20000) {
  const end = Date.now() + ms;
  while (Date.now() < end) {
    const v = check();
    if (v) return v;
    await new Promise((r) => setTimeout(r, 50));
  }
  throw new Error(`timed out waiting for ${what}`);
}

const alive = (pid) => {
  try {
    process.kill(pid, 0);
    return true;
  } catch (e) {
    return e.code === "EPERM";
  }
};

// A test that would wait forever on a lock fails at this limit instead.
const LIMIT = { timeout: 30000 };
const WINDOWS = { ...LIMIT, skip: process.platform !== "win32" && "Windows only" };

describe("cargo lock (#259)", () => {
  test("a second command waits until the first ends, then runs, and says it is waiting for the cargo lock", LIMIT, async () => {
    const s = setup();
    const a = locked(s, "A", 1500);
    await until(() => line(s.log, "start", "A"), "A to start");
    const b = locked(s, "B", 0);
    const [ra, rb] = await Promise.all([a.done, b.done]);
    assert.equal(ra.status, 0, ra.stderr);
    assert.equal(rb.status, 0, rb.stderr);
    assert.doesNotMatch(ra.stderr, /waiting for the cargo lock/i);
    assert.match(rb.stderr, /waiting for the cargo lock/i);
    assert.ok(line(s.log, "start", "B").at >= line(s.log, "end", "A").at, "B started before A ended");
  });

  test("a lock left by a killed process is released rather than blocking forever", LIMIT, async () => {
    const s = setup();
    const a = locked(s, "A", 60000);
    const started = await until(() => line(s.log, "start", "A"), "A to start");
    // Kill the wrapper outright, so it can't free its slot, and the command it started, by the PIDs this test started.
    a.child.kill("SIGKILL");
    try {
      process.kill(started.pid);
    } catch {
      // gone with its wrapper (Windows kills a node child's children with it)
    }
    await until(() => !alive(a.child.pid) && !alive(started.pid), "A to die");
    assert.equal(line(s.log, "end", "A"), undefined, "A ended on its own");
    const rb = await locked(s, "B", 0).done;
    assert.equal(rb.status, 0, rb.stderr);
    assert.ok(line(s.log, "start", "B"), "B never ran");
    assert.doesNotMatch(rb.stderr, /waiting for the cargo lock/i, "B waited on a dead holder");
  });

  test("a record naming a live PID that holds nothing (a reused PID, or the waiter's own) blocks nobody", LIMIT, async () => {
    const s = setup();
    // The record a killed wrapper leaves, its PID since reused by a long-lived process: this test's own.
    fs.mkdirSync(s.lockDir, { recursive: true });
    const record = JSON.stringify({ pid: process.pid, started: Date.now() - 60000, command: "cargo build" });
    for (let i = 0; i < 4; i++) fs.writeFileSync(path.join(s.lockDir, `slot-${i}.lock`), record);
    const rb = await locked(s, "B", 0).done;
    assert.equal(rb.status, 0, rb.stderr);
    assert.ok(line(s.log, "start", "B"), "B never ran");
  });

  test("a .cmd target gets its arguments intact, and nothing in them runs", WINDOWS, async () => {
    const s = setup();
    const dir = path.dirname(s.log);
    const bin = path.join(dir, "a bin");
    fs.mkdirSync(bin);
    const out = path.join(dir, "argv.json");
    fs.writeFileSync(path.join(dir, "argv.mjs"), `import fs from "node:fs";\nfs.writeFileSync(process.argv[2], JSON.stringify(process.argv.slice(3)));\n`);
    // A %* shim, as pnpm.cmd is: cmd parses the arguments a second time when it expands %*.
    fs.writeFileSync(path.join(bin, "argv-marshell-test.cmd"), `@"${process.execPath}" "${path.join(dir, "argv.mjs")}" %*\r\n`);
    const args = [out, 'a"&b|c<d>"', '{"build":{"x":"<y>"}}', 'x"&echo INJECTED>marker.txt&rem "'];
    const r = await wrap(s, path.join(bin, "argv-marshell-test.cmd"), args, { cwd: dir }).done;
    assert.equal(r.status, 0, r.stderr);
    assert.deepEqual(JSON.parse(fs.readFileSync(out, "utf8")), args.slice(1));
    assert.equal(fs.existsSync(path.join(dir, "marker.txt")), false, "an argument ran as a command");
    assert.equal(fs.existsSync(path.join(bin, "marker.txt")), false, "an argument ran as a command");
  });

  test("a .cmd program found on PATH by its bare name runs, as pnpm does on Windows", WINDOWS, async () => {
    const s = setup();
    const bin = path.join(path.dirname(s.log), "bin");
    fs.mkdirSync(bin);
    fs.writeFileSync(path.join(bin, "standin-marshell-test.cmd"), `@"${process.execPath}" "${s.standIn}" %*\r\n`);
    const pathKey = Object.keys(process.env).find((k) => k.toLowerCase() === "path") ?? "PATH";
    const child = spawn(process.execPath, [LOCK, "standin-marshell-test", s.log, "A b", "0", "5"], {
      env: plainEnv({ MARSHELL_CARGO_LOCK_DIR: s.lockDir, [pathKey]: `${bin};${process.env[pathKey]}` }),
      windowsHide: true,
    });
    let stderr = "";
    child.stderr.on("data", (d) => (stderr += d));
    const status = await new Promise((resolve) => child.on("close", resolve));
    assert.equal(status, 5, stderr);
    assert.ok(line(s.log, "start", "A"), "the .cmd never ran, or split its argument");
  });

  test("the command's exit code comes back, and it runs at -j 4 without any Claude Code variable", LIMIT, async () => {
    const s = setup();
    const r = await locked(s, "A", 0, { code: 3, env: { CARGO_BUILD_JOBS: "" } }).done;
    assert.equal(r.status, 3, r.stderr);
    assert.equal(line(s.log, "start", "A").jobs, "4");
  });
});

// ---- the line, the two stages and the headroom (#591) ------------------------------------------------------------

// The stand-in for cargo and pnpm, started by its full path (`<temp>/bin/cargo.cmd`), so the real one never runs. It logs
// `start <name>:<build|run> <time> <pid> -`, waits until the file end-<name> exists (15 s at most, so a killed wrapper's
// grandchild ends by itself), logs the end and exits with $CODE_BUILD or $CODE_RUN.
const TOOL = `
import fs from "node:fs";
import path from "node:path";
const [tool, ...args] = process.argv.slice(2);
const dir = process.env.STAND_DIR;
const phase = tool === "pnpm" || (args[0] === "test" && !args.includes("--no-run")) ? "run" : "build";
const name = process.env.STAND_NAME + ":" + phase;
const log = path.join(dir, "log.txt");
fs.appendFileSync(log, \`start \${name} \${Date.now()} \${process.pid} -\\n\`);
const limit = Date.now() + 15000;
while (Date.now() < limit && !["end-" + process.env.STAND_NAME, "end-" + name.replace(":", "-")].some((f) => fs.existsSync(path.join(dir, f)))) await new Promise((r) => setTimeout(r, 20));
fs.appendFileSync(log, \`end \${name} \${Date.now()}\\n\`);
process.exit(Number(process.env[phase === "run" ? "CODE_RUN" : "CODE_BUILD"] ?? 0));
`;
// The stand-in for the headroom reading: logs a call and does what headroom.txt says ("<KB of free commit> <CPU %>").
const HEADROOM = `
import fs from "node:fs";
import path from "node:path";
const dir = process.env.STAND_DIR;
fs.appendFileSync(path.join(dir, "measured.txt"), process.env.STAND_NAME + "\\n");
const say = fs.readFileSync(path.join(dir, "headroom.txt"), "utf8");
if (say === "fail") process.exit(1);
if (say === "hang") setTimeout(() => {}, 12000);
else console.log(say);
`;
const GB = 1024 * 1024;
const ROOMY = `${9 * GB} 20`;

// Why after each test, not at the end: a test that failed half way leaves a claim this process holds and waiters for it,
// and the file would never end (2026-12-25, a mutation run hung on it).
const queues = [];
afterEach(async () => {
  for (const s of queues.splice(0)) {
    for (const server of s.servers) server.close();
    for (const { child, done } of s.jobs) {
      if (child.exitCode === null && child.signalCode === null) child.kill("SIGKILL");
      for (const n of s.names) s.end(n); // a killed wrapper's stand-in ends by its file
      await done;
    }
  }
});

/** A lock folder with the stand-ins beside it; `overlap` turns the overlap on, and `headroom` is what the reading says. */
function queue({ overlap = false, headroom = ROOMY } = {}) {
  const s = setup();
  s.dir = path.dirname(s.log);
  s.servers = [];
  s.jobs = [];
  s.names = new Set();
  queues.push(s);
  const bin = path.join(s.dir, "bin");
  fs.mkdirSync(bin);
  fs.mkdirSync(s.lockDir);
  fs.writeFileSync(path.join(s.dir, "tool.mjs"), TOOL);
  fs.writeFileSync(path.join(s.dir, "headroom.mjs"), HEADROOM);
  for (const tool of ["cargo", "pnpm"]) {
    if (process.platform === "win32") fs.writeFileSync(path.join(bin, `${tool}.cmd`), `@"${process.execPath}" "${path.join(s.dir, "tool.mjs")}" ${tool} %*\r\n`);
    else fs.writeFileSync(path.join(bin, tool), `#!/bin/sh\nexec "${process.execPath}" "${path.join(s.dir, "tool.mjs")}" ${tool} "$@"\n`, { mode: 0o755 });
  }
  s.overlap = (on) => (on ? fs.writeFileSync(path.join(s.lockDir, "overlap-on"), "") : fs.rmSync(path.join(s.lockDir, "overlap-on"), { force: true }));
  s.headroom = (say) => fs.writeFileSync(path.join(s.dir, "headroom.txt"), say);
  s.measured = () => (fs.existsSync(path.join(s.dir, "measured.txt")) ? fs.readFileSync(path.join(s.dir, "measured.txt"), "utf8").split("\n").filter(Boolean) : []);
  s.overlap(overlap);
  s.headroom(headroom);
  /** Runs `command` ("cargo clippy") as `name` through the lock, in a checkout of its own unless `cwd` names one. */
  s.run = (name, command, { env = {}, cwd } = {}) => {
    const [tool, ...args] = command.split(" ");
    const folder = path.join(s.dir, cwd ?? `checkout-${name}`);
    fs.mkdirSync(folder, { recursive: true });
    fs.writeFileSync(path.join(folder, "Cargo.toml"), "[workspace]\n");
    const program = path.join(bin, process.platform === "win32" ? `${tool}.cmd` : tool);
    const job = wrap(s, program, args, {
      cwd: folder,
      env: { STAND_DIR: s.dir, STAND_NAME: name, MARSHELL_CARGO_HEADROOM: path.join(s.dir, "headroom.mjs"), MARSHELL_CARGO_ALONE: "", ...env },
    });
    s.jobs.push(job);
    s.names.add(name);
    job.stderr = "";
    job.child.stderr.on("data", (d) => (job.stderr += d));
    job.waiting = () => until(() => /waiting for the cargo lock/i.test(job.stderr), `${name} to wait`);
    return job;
  };
  s.started = (what) => until(() => line(s.log, "start", what), `${what} to start`);
  s.isRunning = (what) => Boolean(line(s.log, "start", what)) && !line(s.log, "end", what);
  s.end = (name) => fs.writeFileSync(path.join(s.dir, `end-${name}`), "");
  s.order = () => lines(s.log).filter((l) => l.kind === "start").map((l) => l.name);
  return s;
}

/** Holds the claim `name` of the test's own lock: the server, or null when it is held. */
const listenAs = (s, name) =>
  new Promise((resolve) => {
    const hash = crypto.createHash("sha256").update(path.resolve(s.lockDir).toLowerCase()).digest("hex").slice(0, 16);
    const server = net.createServer((socket) => socket.destroy());
    server.once("error", () => resolve(null));
    server.listen(process.platform === "win32" ? `\\\\.\\pipe\\marshell-cargo-slot-${hash}-${name}` : path.join(s.lockDir, `slot-${name}.sock`), () => {
      s.servers.push(server);
      resolve(server);
    });
  });
/** Holds slot-0 alone, as a copy of the script from before #591 does while its command runs. */
const holdAsOldCopy = (s) => listenAs(s, "0");
const settle = (ms = 900) => new Promise((r) => setTimeout(r, ms)); // over three polls

const QUEUE = { timeout: 60000 };

describe("the line: first come, first served (#591)", () => {
  test("waiters start in the order they came, and one killed in line never holds the rest", QUEUE, async () => {
    const s = queue();
    const a = s.run("A", "cargo clippy");
    await s.started("A:build");
    const jobs = {};
    for (const name of ["B", "C", "D", "E", "F", "G"]) {
      jobs[name] = s.run(name, "cargo clippy");
      s.end(name);
      await jobs[name].waiting();
    }
    jobs.C.child.kill("SIGKILL");
    await jobs.C.done;
    s.end("A");
    delete jobs.C;
    for (const job of [a, ...Object.values(jobs)]) assert.equal((await job.done).status, 0, job.stderr);
    assert.deepEqual(s.order(), ["A", "B", "D", "E", "F", "G"].map((n) => `${n}:build`));
  });

  test("waiters that arrive together all run, one at a time", QUEUE, async () => {
    const s = queue();
    const names = ["A", "B", "C", "D", "E"];
    const jobs = names.map((name) => {
      s.end(name);
      return s.run(name, "cargo clippy");
    });
    for (const job of jobs) assert.equal((await job.done).status, 0, job.stderr);
    const log = lines(s.log);
    assert.equal(log.length, 10);
    for (let i = 0; i < 10; i += 2) assert.deepEqual([log[i].kind, log[i + 1].kind, log[i].name], ["start", "end", log[i + 1].name]);
  });
});

describe("two stages, at most one job in each (#591)", () => {
  test("a build and a suite run side by side, a second build waits, and each says last what it ran beside", QUEUE, async () => {
    const s = queue({ overlap: true });
    const a = s.run("A", "cargo clippy");
    await s.started("A:build");
    const b = s.run("B", "cargo check");
    await b.waiting();
    const c = s.run("C", "pnpm test", { env: { CODE_RUN: "1" } });
    await s.started("C:run"); // past B, which needs the build stage
    await settle(1500);
    assert.ok(s.isRunning("A:build") && !line(s.log, "start", "B:build"));
    s.end("C");
    s.end("A");
    s.end("B");
    const [ra, rb, rc] = await Promise.all([a.done, b.done, c.done]);
    assert.deepEqual([ra.status, rb.status, rc.status], [0, 0, 1]);
    assert.match(ra.stderr.trim().split("\n").pop(), /^Ran beside PID \d+ \(.*pnpm\S* test\).*MARSHELL_CARGO_ALONE=1/);
    assert.match(rc.stderr.trim().split("\n").pop(), /^Ran beside PID \d+ \(.*cargo\S* clippy\)/);
  });

  test("a live check waits for both stages, nobody passes it in line, and nothing starts beside it", QUEUE, async () => {
    const s = queue({ overlap: true });
    s.run("A", "cargo clippy");
    await s.started("A:build");
    const live = s.run("L", "pnpm tauri dev");
    await live.waiting();
    const suite = s.run("S", "pnpm test");
    await suite.waiting();
    await settle();
    assert.deepEqual(s.order(), ["A:build"]); // the run stage is free, and S still waits behind L
    s.end("A");
    await s.started("L:run");
    const build = s.run("B", "cargo clippy");
    await build.waiting();
    await until(() => /held by PID \d+ \(.*pnpm\S* tauri dev\)/.test(build.stderr) && /tauri dev/.test(suite.stderr), "the live check's name");
    await settle();
    assert.deepEqual(s.order(), ["A:build", "L:run"]);
    for (const n of ["L", "S", "B"]) s.end(n);
    await Promise.all([live.done, suite.done, build.done]);
  });

  test("a cargo test builds, then runs, and keeps its place between the two ahead of a later live check", QUEUE, async () => {
    const s = queue({ overlap: true });
    const suite = s.run("S", "pnpm test");
    await s.started("S:run");
    const t = s.run("T", "cargo test -p x");
    await s.started("T:build");
    const live = s.run("L", "pnpm tauri dev");
    await live.waiting();
    s.end("T-build");
    await until(() => /built, waiting to run the tests/i.test(t.stderr), "the line between the steps");
    await settle();
    assert.ok(!line(s.log, "start", "T:run"));
    s.end("S");
    await s.started("T:run");
    await settle();
    assert.ok(!line(s.log, "start", "L:run"));
    s.end("T");
    s.end("L");
    for (const job of [suite, t, live]) assert.equal((await job.done).status, 0, job.stderr);
    assert.deepEqual(s.order(), ["S:run", "T:build", "T:run", "L:run"]);
  });

  test("a build that fails stops there and says it was the build", QUEUE, async () => {
    const s = queue();
    s.end("T");
    const r = await s.run("T", "cargo test", { env: { CODE_BUILD: "101" } }).done;
    assert.equal(r.status, 101);
    assert.deepEqual(s.order(), ["T:build"]);
    assert.match(r.stderr, /the build failed.*no test ran/i);
  });

  test("two commands never share a target folder: a build waits for the tests that run from it, and so does a clean", QUEUE, async () => {
    const s = queue({ overlap: true });
    s.end("T-build");
    const t = s.run("T", "cargo test", { cwd: "shared" });
    await s.started("T:run");
    const clean = s.run("C", "cargo clean", { cwd: "shared" });
    await clean.waiting();
    s.end("X");
    assert.equal((await s.run("X", "cargo clean").done).status, 0); // another folder's clean needs no turn
    const build = s.run("B", "cargo clippy", { cwd: "shared" });
    await build.waiting();
    await settle();
    assert.deepEqual(s.order(), ["T:build", "T:run", "X:build"]);
    for (const n of ["T", "C", "B"]) s.end(n);
    for (const job of [t, clean, build]) assert.equal((await job.done).status, 0, job.stderr);
  });

  for (const command of ["cargo clippy", "pnpm tauri dev"]) {
    test(`a cargo test between its steps and an older waiter for its target folder (${command}) don't wait for each other`, QUEUE, async () => {
      // An older place can turn up after a job started: a clock set back, or a waiter slow to take its place. A place an
      // hour ahead gives T such an arrival.
      const s = queue({ overlap: true });
      const ahead = await listenAs(s, `line-${String(Date.now() + 3600000).padStart(15, "0")}-1-both`);
      const t = s.run("T", "cargo test", { cwd: "shared" });
      await t.waiting();
      ahead.close();
      await s.started("T:build");
      const w = s.run("W", command, { cwd: "shared" });
      await w.waiting();
      for (const n of ["T", "W"]) s.end(n);
      await until(() => t.child.exitCode !== null && w.child.exitCode !== null, "both to end", 10000);
      assert.deepEqual(s.order().slice(0, 2), ["T:build", "T:run"]);
      assert.equal(s.order().length, 3);
    });
  }

  test("MARSHELL_CARGO_ALONE=1 runs with nothing beside it", QUEUE, async () => {
    const s = queue({ overlap: true });
    const t = s.run("T", "cargo test", { env: { MARSHELL_CARGO_ALONE: "1" } });
    await s.started("T:run");
    const b = s.run("B", "cargo clippy");
    await b.waiting();
    await settle();
    assert.deepEqual(s.order(), ["T:run"]);
    s.end("T");
    s.end("B");
    assert.doesNotMatch((await t.done).stderr, /ran beside/i);
    await b.done;
  });
});

describe("the overlap follows the headroom, and one file turns it on (#591)", () => {
  test("without the file one job runs at a time, whatever the headroom, and nobody measures", QUEUE, async () => {
    const s = queue();
    s.run("A", "cargo clippy");
    await s.started("A:build");
    const c = s.run("C", "pnpm test");
    await c.waiting();
    await settle();
    assert.deepEqual(s.order(), ["A:build"]);
    assert.deepEqual(s.measured(), []);
    // Read before each start, so C, already in line, starts by it once A ends, and D joins C.
    s.overlap(true);
    s.end("A");
    await s.started("C:run");
    const d = s.run("D", "cargo clippy");
    await s.started("D:build");
    assert.ok(s.isRunning("C:run"));
    // Deleted, it lets nothing new in beside a running job.
    s.overlap(false);
    s.end("D");
    await d.done;
    const e = s.run("E", "cargo clippy");
    await e.waiting();
    await settle();
    assert.ok(!line(s.log, "start", "E:build"));
    s.end("C");
    s.end("E");
    await Promise.all([c.done, e.done]);
  });

  test("a second job starts only from 8.6 GB of free commit with the CPU under 60%, and only the first waiter measures", QUEUE, async () => {
    const s = queue({ overlap: true, headroom: `${Math.round(8.5 * GB)} 20` });
    s.run("A", "cargo clippy");
    await s.started("A:build");
    assert.deepEqual(s.measured(), [], "the first job measured");
    const c = s.run("C", "pnpm test");
    await until(() => s.measured().length >= 2, "two readings");
    const d = s.run("D", "pnpm test");
    await d.waiting();
    s.headroom(`${9 * GB} 60`);
    const seen = s.measured().length;
    await until(() => s.measured().length >= seen + 2, "two more readings");
    assert.deepEqual(s.order(), ["A:build"]);
    assert.match(c.stderr, /8\.6 GB/);
    assert.deepEqual([...new Set(s.measured())], ["C"]);
    s.headroom(`${Math.ceil(8.6 * GB)} 59`);
    await s.started("C:run");
    assert.ok(s.isRunning("A:build"));
    for (const n of ["A", "C", "D"]) s.end(n);
    await Promise.all([c.done, d.done]);
  });

  test("when nothing runs, only the oldest in line starts, so two never start side by side unmeasured", QUEUE, async () => {
    const s = queue({ overlap: true });
    const oldest = await listenAs(s, `line-${String(Date.now()).padStart(15, "0")}-1-build`);
    const c = s.run("C", "pnpm test");
    await c.waiting();
    await settle();
    assert.deepEqual([s.order(), s.measured()], [[], []]);
    oldest.close();
    await s.started("C:run");
    s.end("C");
    await c.done;
  });

  for (const [what, say] of [["fails", "fail"], ["prints no number", "n/a"], ["times out", "hang"]]) {
    test(`a reading that ${what} means one job at a time`, QUEUE, async () => {
      const s = queue({ overlap: true, headroom: say });
      const a = s.run("A", "cargo clippy");
      await s.started("A:build");
      const c = s.run("C", "pnpm test");
      await until(() => /can't be read/.test(c.stderr), "the reading to fail");
      await settle();
      assert.deepEqual(s.order(), ["A:build"]);
      s.end("A");
      s.end("C");
      await a.done;
      assert.equal((await c.done).status, 0, c.stderr);
      assert.ok(line(s.log, "start", "C:run").at >= line(s.log, "end", "A:build").at);
    });
  }
});

describe("beside an old copy of the script, which knows only slot-0 (#591)", () => {
  test("an old copy that holds the slot counts as both stages, and as every target folder", QUEUE, async () => {
    const s = queue({ overlap: true });
    const old = await holdAsOldCopy(s);
    const jobs = [s.run("A", "cargo clippy"), s.run("B", "pnpm test"), s.run("C", "cargo clean")];
    for (const job of jobs) await job.waiting();
    await settle();
    assert.deepEqual(s.order(), []);
    old.close();
    for (const n of ["A", "B", "C"]) s.end(n);
    for (const job of jobs) assert.equal((await job.done).status, 0, job.stderr);
  });

  test("every build holds the old slot, and with the overlap off so does a suite", QUEUE, async () => {
    for (const [overlap, command, phase] of [[true, "cargo clippy", "build"], [false, "cargo clippy", "build"], [false, "pnpm test", "run"]]) {
      const s = queue({ overlap });
      const job = s.run("A", command);
      await s.started(`A:${phase}`);
      assert.equal(await holdAsOldCopy(s), null, `an old copy could start beside ${command}`);
      s.end("A");
      await job.done;
    }
  });

  test("with the overlap off, a cargo test keeps the old slot from its build to its last test", QUEUE, async () => {
    const s = queue();
    s.end("T-build");
    const t = s.run("T", "cargo test");
    let taken = null;
    while (!line(s.log, "start", "T:run")) {
      if (line(s.log, "start", "T:build")) taken ??= await holdAsOldCopy(s);
      await new Promise((r) => setTimeout(r, 5));
    }
    assert.equal(taken, null, "an old copy got in between the steps");
    s.end("T");
    await t.done;
  });
});

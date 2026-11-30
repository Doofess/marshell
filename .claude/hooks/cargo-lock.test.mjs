// Tests for the machine-wide cargo lock (#259). Each case runs cargo-lock.mjs as a child process around a stand-in for
// cargo (a node script that logs when it starts and ends), with a lock folder of its own, so no real build runs and the
// real lock is never touched.
import { test, describe, after } from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import fs from "node:fs";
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

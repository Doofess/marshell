// Runs one part of marshell-core's tests, for ci.yml's core-tests job (#590).
// Usage: node scripts/release/core-tests.mjs <part>. `unit` is the crate's unit tests and doc tests; 1, 2 and 3 are
// shares of the test files in crates/core/tests. The shares follow from that folder, so a new file falls into one by
// itself, and .claude/hooks/setup-contract.test.mjs fails when a file is in no part ci.yml runs, or in two.
import { spawnSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = fileURLToPath(new URL("../..", import.meta.url));
const TESTS = join(ROOT, "crates", "core", "tests");
const SHARES = 3;

// Seconds the slow files took on GitHub (run 51769522547, 2026-12-25; tasks, history_api and attachments from run
// 51775967306, where they were far off). They only balance the shares: a file that isn't listed counts as OTHER, which
// is a small file's run and its share of the build.
const SECONDS = {
  outside: 125,
  launched_harness: 114,
  github_api: 110,
  shell_integration: 87,
  tasks: 63,
  agents_api: 45,
  history_api: 35,
  command_prompt: 29,
  hook: 26,
  changes_api: 25,
  doctor_api: 22,
  server: 21,
  typing: 19,
  tab_harness: 18,
  fill: 17,
  attachments: 16,
  elevated_api: 16,
  permissions: 16,
  ssh: 16,
};
const OTHER = 8;
const seconds = (name) => SECONDS[name] ?? OTHER;

/** The core's test files by name, as cargo finds them: each .rs file, and each folder with a main.rs. */
function testFiles() {
  return readdirSync(TESTS)
    .filter((name) => name.endsWith(".rs") || existsSync(join(TESTS, name, "main.rs")))
    .map((name) => name.replace(/\.rs$/, ""));
}

/** The files in SHARES lists: slowest first, each to the share with the least to do so far. */
function shares() {
  const all = Array.from({ length: SHARES }, () => ({ total: 0, names: [] }));
  for (const name of testFiles().sort((a, b) => seconds(b) - seconds(a) || (a < b ? -1 : 1))) {
    const least = all.reduce((best, share) => (share.total < best.total ? share : best));
    least.total += seconds(name);
    least.names.push(name);
  }
  return all.map((share) => share.names);
}

/** The cargo commands of one part, as argument lists. */
export function cargoArgs(part) {
  // Without --no-fail-fast, a failed test keeps every binary after its own from running, and their failures stay hidden.
  const core = ["test", "-p", "marshell-core", "--no-fail-fast"];
  if (part === "unit") return [[...core, "--lib", "--bins"], [...core, "--doc"]];
  const names = shares()[Number(part) - 1];
  if (!names?.length) throw new Error(`core-tests.mjs has no part "${part}": use unit or 1 to ${SHARES}.`);
  return [[...core, ...names.flatMap((name) => ["--test", name])]];
}

/** Runs every command, also after one failed, and returns the first failure's exit code, or 0. */
export function runAll(commands, run) {
  // A command ended by a signal has no exit code: that is a failure too.
  const codes = commands.map((args) => run(args) ?? 1);
  return codes.find((code) => code !== 0) ?? 0;
}

function main() {
  // Why: elsewhere this would run cargo past the machine-wide cargo lock (AGENTS.md, Commands).
  if (!process.env.GITHUB_ACTIONS) throw new Error("core-tests.mjs is CI's. Here, run cargo test -p marshell-core -j 4.");
  const commands = cargoArgs(process.argv[2]);
  // The fetched ConPTY, where marshell-app's build script puts it in a build of the whole workspace: cargo has
  // target/debug on a test's PATH, so without it these tests would quietly use the ConPTY built into Windows.
  const debug = join(ROOT, "target", "debug");
  mkdirSync(debug, { recursive: true });
  for (const file of ["conpty.dll", "OpenConsole.exe"]) {
    copyFileSync(join(ROOT, "src-tauri", "resources", "conpty", "x64", file), join(debug, file));
  }
  process.exitCode = runAll(commands, (args) => {
    console.log(`cargo ${args.join(" ")}`);
    const run = spawnSync("cargo", args, { cwd: ROOT, stdio: "inherit" });
    if (run.error) throw run.error;
    return run.status;
  });
}

if (process.argv[1] === fileURLToPath(import.meta.url)) main();

// Tests for route-cargo.mjs (#259): the PreToolUse hook that reroutes cargo, and the pnpm scripts that build Rust,
// through the machine-wide cargo lock. Each case runs the hook as a child process with a JSON stdin; nothing is built.
import { test, describe } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(HERE, "..", "..");
// What the hook puts in front of a command it reroutes: the lock's absolute path, forward slashes, single quotes.
const L = `node '${path.join(HERE, "cargo-lock.mjs").replace(/\\/g, "/")}' `;
const MONITOR =
  `Monitor commands can't be rerouted, so run cargo there through the machine-wide cargo lock, which keeps parallel builds from running rustc out of memory: ${L}cargo <args>, or ${L}pnpm <script>.`;

function plainEnv() {
  const env = {};
  for (const [k, v] of Object.entries(process.env)) if (!/^CLAUDE/i.test(k)) env[k] = v;
  return env;
}

function hook(input, { env = process.env } = {}) {
  const r = spawnSync(process.execPath, [path.join(HERE, "route-cargo.mjs")], {
    input: typeof input === "string" ? input : JSON.stringify(input),
    encoding: "utf8",
    env,
    timeout: 30000,
  });
  assert.equal(r.status, 0, r.stderr);
  return r.stdout;
}

/** The hook's answer for `command` run by `tool`, with the other fields a Bash call carries. */
function route(command, tool = "Bash", opts = {}) {
  const toolInput = { command, description: "a check", timeout: 600000, run_in_background: false };
  return { toolInput, out: hook({ tool_name: tool, tool_input: toolInput, cwd: ROOT }, opts) };
}

/**
 * Asserts the hook rewrites only the command, to `expected`, keeping the rest of the input. It allows the call only
 * when every segment is a routed call (`allow`); otherwise it gives no decision, so the normal permission flow applies.
 */
function rewritten(command, expected, tool = "Bash", opts, allow = true) {
  const { toolInput, out } = route(command, tool, opts);
  assert.notEqual(out, "", `no rewrite for: ${command}`);
  assert.deepEqual(JSON.parse(out), {
    hookSpecificOutput: {
      hookEventName: "PreToolUse",
      ...(allow ? { permissionDecision: "allow" } : {}),
      updatedInput: { ...toolInput, command: expected },
    },
  });
}
/** A rewrite of a command with segments that aren't routed calls: no decision of its own. */
const routedOnly = (command, expected, tool = "Bash", opts) => rewritten(command, expected, tool, opts, false);

const untouched = (command, tool = "Bash") => assert.equal(route(command, tool).out, "", `rewrote: ${command}`);

describe("route-cargo: rewrites cargo to run through the lock (#259)", () => {
  test("a plain cargo command keeps every other field of the input", () =>
    rewritten("cargo test -p marshell-core -j 4", `${L}cargo test -p marshell-core -j 4`));

  // Every segment a routed call: allowed.
  const bash = [
    ["CARGO_BUILD_JOBS=4 cargo clippy --workspace -- -D warnings", `CARGO_BUILD_JOBS=4 ${L}cargo clippy --workspace -- -D warnings`],
    ["cargo build && cargo test", `${L}cargo build && ${L}cargo test`],
    ["~/.cargo/bin/cargo.exe test", `${L}~/.cargo/bin/cargo.exe test`],
  ];
  for (const [from, to] of bash) test(`Bash: ${from}`, () => rewritten(from, to));
  // Another command beside it: rewritten, with no decision, so another hook's ask or deny and the settings still apply.
  const mixed = [
    ["cd crates/core && cargo test 2>&1 | tail -5", `cd crates/core && ${L}cargo test 2>&1 | tail -5`],
    ['echo "start" ; cargo check', `echo "start" ; ${L}cargo check`],
    ["cargo fmt --all && cargo test", `cargo fmt --all && ${L}cargo test`],
    ["cargo test && git push --force origin main", `${L}cargo test && git push --force origin main`],
  ];
  for (const [from, to] of mixed) test(`Bash, no decision: ${from}`, () => routedOnly(from, to));

  test("PowerShell: & cargo build", () => rewritten("& cargo build", `& ${L}cargo build`, "PowerShell"));
  test("PowerShell: cargo test, then a script block", () =>
    routedOnly(
      "cargo test --workspace -j 4; if ($?) { echo ok }",
      `${L}cargo test --workspace -j 4; if ($?) { echo ok }`,
      "PowerShell",
    ));
  test("PowerShell, no decision: cargo test; Remove-Item -Recurse x", () =>
    routedOnly("cargo test; Remove-Item -Recurse x", `${L}cargo test; Remove-Item -Recurse x`, "PowerShell"));

  test('PowerShell: a backslash before " is no escape, so the string ends there', () =>
    routedOnly(
      'Set-Location "C:\\dev\\Airport\\"; cargo test',
      `Set-Location "C:\\dev\\Airport\\"; ${L}cargo test`,
      "PowerShell",
    ));

  // A quoted path to cargo, with a space or braces in it.
  test('PowerShell: & "C:\\Users\\Home Office\\.cargo\\bin\\cargo.exe" build', () =>
    rewritten(
      '& "C:\\Users\\Home Office\\.cargo\\bin\\cargo.exe" build',
      `& ${L}"C:\\Users\\Home Office\\.cargo\\bin\\cargo.exe" build`,
      "PowerShell",
    ));
  test('Bash: "/c/Users/Home Office/.cargo/bin/cargo.exe" test', () =>
    rewritten('"/c/Users/Home Office/.cargo/bin/cargo.exe" test', `${L}"/c/Users/Home Office/.cargo/bin/cargo.exe" test`));
  test('Bash: "${HOME}/.cargo/bin/cargo" test', () =>
    rewritten('"${HOME}/.cargo/bin/cargo" test', `${L}"\${HOME}/.cargo/bin/cargo" test`));

  // PowerShell script blocks with no space after the brace.
  const blocks = [
    ["try {cargo build} catch {}", `try {${L}cargo build} catch {}`],
    ["& {cargo build}", `& {${L}cargo build}`],
  ];
  for (const [from, to] of blocks) test(`PowerShell: ${from}`, () => rewritten(from, to, "PowerShell"));
  // `$?` and `1..2` are commands of their own, so these get no decision.
  const mixedBlocks = [
    ["if ($?) {cargo test}", `if ($?) {${L}cargo test}`],
    ["1..2 | % {cargo test}", `1..2 | % {${L}cargo test}`],
  ];
  for (const [from, to] of mixedBlocks) test(`PowerShell, no decision: ${from}`, () => routedOnly(from, to, "PowerShell"));

  // A command after an assignment (PowerShell) or a prefix command (Bash).
  test("PowerShell: $out = cargo test -p marshell-core 2>&1", () =>
    rewritten("$out = cargo test -p marshell-core 2>&1", `$out = ${L}cargo test -p marshell-core 2>&1`, "PowerShell"));
  test("PowerShell: $null = cargo build", () => rewritten("$null = cargo build", `$null = ${L}cargo build`, "PowerShell"));
  test("Bash: timeout 600 cargo test", () => rewritten("timeout 600 cargo test", `timeout 600 ${L}cargo test`));
  test("Bash: env -u X cargo test", () => rewritten("env -u X cargo test", `env -u X ${L}cargo test`));

  test("without any Claude Code variable (Copilot CLI)", () =>
    rewritten("cargo test", `${L}cargo test`, "Bash", { env: plainEnv() }));
});

describe("route-cargo: pnpm scripts that build Rust go through the lock", () => {
  const forms = ["pnpm tauri dev", "pnpm tauri build --no-bundle", "pnpm build:hook", "pnpm run build:hook:release"];
  for (const c of forms) test(c, () => rewritten(c, `${L}${c}`));

  test("every package.json script that runs cargo", () => {
    const scripts = JSON.parse(fs.readFileSync(path.join(ROOT, "package.json"), "utf8")).scripts;
    const rust = Object.keys(scripts).filter((name) => /(^|[\s;&|])cargo\s+(?!fmt\b)/.test(scripts[name]));
    assert.ok(rust.length > 0, "no script runs cargo: the check reads nothing");
    for (const name of rust) rewritten(`pnpm ${name}`, `${L}pnpm ${name}`);
  });

  for (const c of ["pnpm test", "pnpm build", "pnpm tauri --version", "pnpm check:generated", "pnpm install"]) {
    test(`untouched: ${c}`, () => untouched(c));
  }
});

describe("route-cargo: what it leaves alone", () => {
  const alone = [
    // cargo fmt compiles nothing, and the lock exists for memory.
    "cargo fmt --all",
    "cargo fmt --all --check",
    "cargo +nightly fmt -- --check",
    `${L}cargo test -j 4`,
    "grep -n cargo Cargo.toml",
    'git commit -m "run cargo test"',
    'echo "cargo build"',
    "cat > notes.txt <<'EOF'\ncargo test\nEOF",
  ];
  for (const c of alone) test(c, () => untouched(c));
  // The apostrophe would open a quote if the here-string weren't read as one, and the cargo line would then be code.
  test("PowerShell: a here-string", () => untouched("$x = @'\nit's done\ncargo test\n'@", "PowerShell"));
  test("a commit message in a heredoc inside \"$(...)\", with an odd number of quotes", () =>
    untouched(`git commit -m "$(cat <<'EOF'\nfix(x): a thing.\n\nHe said "hi\ncargo test passes\nEOF\n)"`));
  test("a PR body in a heredoc inside \"$(...)\", with a table row that starts with cargo", () =>
    untouched(`gh pr create --title "t" --body "$(cat <<'EOF'\nA 5" screen.\n\n| cargo test -j 4 | passes |\nEOF\n)"`));
  test("a commit with a heredoc message, then a build after it, rewrites only the build", () =>
    routedOnly(
      `git commit -m "$(cat <<'EOF'\nHe said "hi\ncargo test passes\nEOF\n)" && cargo build`,
      `git commit -m "$(cat <<'EOF'\nHe said "hi\ncargo test passes\nEOF\n)" && ${L}cargo build`,
    ));
  test("another tool", () => assert.equal(hook({ tool_name: "Edit", tool_input: { file_path: "cargo" } }), ""));
  for (const [what, stdin] of [["empty stdin", ""], ["non-JSON", "nope"], ["no tool_input", '{"tool_name":"Bash"}']]) {
    test(`fails open on ${what}`, () => assert.equal(hook(stdin), ""));
  }
});

describe("route-cargo fails open: it routes, it doesn't guard", () => {
  test("run from a folder without shell-words.mjs, it gives no decision and says why on stderr", () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "route-cargo-alone-"));
    try {
      fs.copyFileSync(path.join(HERE, "route-cargo.mjs"), path.join(dir, "route-cargo.mjs"));
      const r = spawnSync(process.execPath, [path.join(dir, "route-cargo.mjs")], {
        input: JSON.stringify({ tool_name: "Bash", tool_input: { command: "cargo test" }, cwd: ROOT }),
        encoding: "utf8",
        timeout: 30000,
      });
      assert.equal(r.status, 0, r.stderr);
      assert.equal(r.stdout, "");
      assert.match(r.stderr, /route-cargo/);
      assert.equal(r.stderr.trim().split("\n").length, 1, r.stderr);
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe("route-cargo: a lock path with a ' in it is quoted for each shell", () => {
  test("Bash escapes it as '\\'' and PowerShell doubles it", () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "route-cargo-it's-"));
    try {
      for (const f of ["route-cargo.mjs", "shell-words.mjs", "cargo-lock.mjs"]) fs.copyFileSync(path.join(HERE, f), path.join(dir, f));
      const lock = path.join(dir, "cargo-lock.mjs").replace(/\\/g, "/");
      const run = (tool) => {
        const r = spawnSync(process.execPath, [path.join(dir, "route-cargo.mjs")], {
          input: JSON.stringify({ tool_name: tool, tool_input: { command: "cargo test" }, cwd: ROOT }),
          encoding: "utf8",
          timeout: 30000,
        });
        assert.equal(r.status, 0, r.stderr);
        return JSON.parse(r.stdout).hookSpecificOutput;
      };
      const bash = run("Bash");
      assert.equal(bash.permissionDecision, "allow");
      assert.equal(bash.updatedInput.command, `node '${lock.replace(/'/g, "'\\''")}' cargo test`);
      const ps = run("PowerShell");
      assert.equal(ps.permissionDecision, "allow");
      assert.equal(ps.updatedInput.command, `node '${lock.replace(/'/g, "''")}' cargo test`);
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe("route-cargo: no allow for a cargo call that runs or writes something more (PR #264 review)", () => {
  // Still routed through the lock, but the normal permission flow decides: routing never approves what runs with cargo.
  const bash = [
    ['cargo test "$(rm -rf target2)"', `${L}cargo test "$(rm -rf target2)"`],
    ["cargo test `rm -rf target2`", `${L}cargo test \`rm -rf target2\``],
    ['cargo test "`rm -rf target2`"', `${L}cargo test "\`rm -rf target2\`"`],
    ["cargo test > ~/.bashrc", `${L}cargo test > ~/.bashrc`],
    ["cargo test >>log.txt", `${L}cargo test >>log.txt`],
    ["cargo test 2>err.txt", `${L}cargo test 2>err.txt`],
    ["cargo test < input.txt", `${L}cargo test < input.txt`],
    ['env -S "rm -rf x" cargo test', `env -S "rm -rf x" ${L}cargo test`],
    ['env --split-string="rm -rf x" cargo test', `env --split-string="rm -rf x" ${L}cargo test`],
  ];
  for (const [from, to] of bash) test(`Bash: ${from}`, () => routedOnly(from, to));
  // The redirect operator outside quotes counts, whatever its target looks like.
  for (const target of ['>"$HOME/.bashrc"', '2>"err.txt"', ">'out.txt'"]) {
    test(`Bash: cargo test ${target}`, () => routedOnly(`cargo test ${target}`, `${L}cargo test ${target}`));
  }
  test('PowerShell: cargo test *>"log.txt"', () => routedOnly('cargo test *>"log.txt"', `${L}cargo test *>"log.txt"`, "PowerShell"));
  const powershell = [
    ['cargo test "$(Remove-Item -Recurse x)"', `${L}cargo test "$(Remove-Item -Recurse x)"`],
    ["cargo build > out.txt", `${L}cargo build > out.txt`],
  ];
  for (const [from, to] of powershell) test(`PowerShell: ${from}`, () => routedOnly(from, to, "PowerShell"));
  // Text in single quotes runs nothing, and joining stderr to stdout writes no file.
  const allowed = [
    ["cargo test -p marshell-core", `${L}cargo test -p marshell-core`],
    ["cargo test '$(not run)'", `${L}cargo test '$(not run)'`],
    ["cargo test 2>&1", `${L}cargo test 2>&1`],
    ["env -u X cargo test", `env -u X ${L}cargo test`],
  ];
  for (const [from, to] of allowed) test(`Bash, allowed: ${from}`, () => rewritten(from, to));
  test("PowerShell, allowed: a braced variable", () =>
    rewritten("cargo test --target-dir ${env:TEMP}/t", `${L}cargo test --target-dir \${env:TEMP}/t`, "PowerShell"));
});

describe("route-cargo: Monitor is refused with the wrapper hint", () => {
  const refused = (command) =>
    assert.deepEqual(JSON.parse(route(command, "Monitor").out), {
      hookSpecificOutput: { hookEventName: "PreToolUse", permissionDecision: "deny", permissionDecisionReason: MONITOR },
    });
  test("a cargo build it watches", () => refused("cargo build 2>&1 | grep -m1 error"));
  test("a pnpm script that builds Rust", () => refused("pnpm tauri build --no-bundle"));
  test("cargo fmt is left alone", () => untouched("cargo fmt --all --check", "Monitor"));
  test("a build already through the lock is left alone", () => untouched(`${L}cargo build 2>&1 | grep -m1 error`, "Monitor"));
});

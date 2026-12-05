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
 * Asserts the hook rewrites only the command, to `expected`, keeping the rest of the input, and gives no permission
 * decision: the normal permission flow decides every call (the owner's decision, review round 2).
 */
function rewritten(command, expected, tool = "Bash", opts) {
  const { toolInput, out } = route(command, tool, opts);
  assert.notEqual(out, "", `no rewrite for: ${command}`);
  assert.deepEqual(JSON.parse(out), {
    hookSpecificOutput: { hookEventName: "PreToolUse", updatedInput: { ...toolInput, command: expected } },
  });
}

const untouched = (command, tool = "Bash") => assert.equal(route(command, tool).out, "", `rewrote: ${command}`);

describe("route-cargo: rewrites cargo to run through the lock (#259)", () => {
  test("a plain cargo command keeps every other field of the input", () =>
    rewritten("cargo test -p marshell-core -j 4", `${L}cargo test -p marshell-core -j 4`));

  const bash = [
    ["CARGO_BUILD_JOBS=4 cargo clippy --workspace -- -D warnings", `CARGO_BUILD_JOBS=4 ${L}cargo clippy --workspace -- -D warnings`],
    ["cargo build && cargo test", `${L}cargo build && ${L}cargo test`],
    ["~/.cargo/bin/cargo.exe test", `${L}~/.cargo/bin/cargo.exe test`],
    ["cd crates/core && cargo test 2>&1 | tail -5", `cd crates/core && ${L}cargo test 2>&1 | tail -5`],
    ['echo "start" ; cargo check', `echo "start" ; ${L}cargo check`],
    ["cargo fmt --all && cargo test", `cargo fmt --all && ${L}cargo test`],
    ["cargo test && git push --force origin main", `${L}cargo test && git push --force origin main`],
  ];
  for (const [from, to] of bash) test(`Bash: ${from}`, () => rewritten(from, to));

  test("PowerShell: & cargo build", () => rewritten("& cargo build", `& ${L}cargo build`, "PowerShell"));
  test("PowerShell: cargo test, then a script block", () =>
    rewritten(
      "cargo test --workspace -j 4; if ($?) { echo ok }",
      `${L}cargo test --workspace -j 4; if ($?) { echo ok }`,
      "PowerShell",
    ));
  test("PowerShell: cargo test; Remove-Item -Recurse x", () =>
    rewritten("cargo test; Remove-Item -Recurse x", `${L}cargo test; Remove-Item -Recurse x`, "PowerShell"));

  test('PowerShell: a backslash before " is no escape, so the string ends there', () =>
    rewritten(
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
    ["if ($?) {cargo test}", `if ($?) {${L}cargo test}`],
    ["1..2 | % {cargo test}", `1..2 | % {${L}cargo test}`],
    ["1..2 | %{cargo test}", `1..2 | %{${L}cargo test}`],
  ];
  for (const [from, to] of blocks) test(`PowerShell: ${from}`, () => rewritten(from, to, "PowerShell"));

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
  const forms = [
    "pnpm tauri dev",
    "pnpm tauri build --no-bundle",
    "pnpm build:hook",
    "pnpm run build:hook:release",
    "pnpm build:installer",
  ];
  for (const c of forms) test(c, () => rewritten(c, `${L}${c}`));

  // Why it reads tauri and other scripts too (#305): `build:installer` runs `tauri build`, which builds Rust with no
  // cargo in its own text, and slipped past a check that looked for cargo alone. A call to another script is any word
  // after `pnpm` or `npm` up to the next ;, & or |: an option or its value (`-s`, `--filter x`, `run`) names no script,
  // so it needs no list of their options, and an odd match only turns the check red.
  function rustScripts(scripts) {
    const direct = /(^|[\s;&|])(?:cargo\s+(?!fmt\b)|tauri\s(?:[^;&|]*\s)?(?:dev|build)(?=$|[\s;&|]))/;
    const rust = new Set(Object.keys(scripts).filter((name) => direct.test(scripts[name])));
    for (let grew = true; grew; ) {
      grew = false;
      for (const [name, body] of Object.entries(scripts)) {
        if (rust.has(name)) continue;
        const called = [...body.matchAll(/(?:^|[\s;&|])p?npm\s+([^;&|]*)/g)].flatMap((m) => m[1].split(/\s+/));
        if (called.some((c) => rust.has(c))) {
          rust.add(name);
          grew = true;
        }
      }
    }
    return rust;
  }

  test("a script that calls a Rust script through pnpm's options or npm run builds Rust too", () => {
    const rust = rustScripts({
      rs: "cargo build",
      silent: "pnpm -s rs",
      filtered: "pnpm --filter x rs",
      npm: "npm run rs",
      none: "pnpm -s build",
    });
    assert.deepEqual([...rust].sort(), ["filtered", "npm", "rs", "silent"]);
  });

  test("every package.json script that builds Rust: cargo, a tauri dev or build, or a pnpm script that does", () => {
    const rust = rustScripts(JSON.parse(fs.readFileSync(path.join(ROOT, "package.json"), "utf8")).scripts);
    assert.ok(rust.size > 0, "no script builds Rust: the check reads nothing");
    for (const name of rust) rewritten(`pnpm ${name}`, `${L}pnpm ${name}`);
  });

  for (const c of ["pnpm build", "pnpm tauri --version", "pnpm check:generated", "pnpm install"]) {
    test(`untouched: ${c}`, () => untouched(c));
  }
});

describe("route-cargo: a pnpm test that names no test file goes through the lock (#296)", () => {
  // Why: two full Vitest suites at once starve each other into timeouts; a run that names a test file runs at once.
  // It locks by default: failing toward the lock costs a wait, failing away from it brings the timeouts back.
  const whole = [
    "pnpm test",
    "pnpm test --run",
    "pnpm run test",
    "pnpm test --reporter verbose",
    "pnpm test -t name",
    "pnpm test --project x",
    "pnpm test --pool forks",
    "pnpm test unread",
    "pnpm test --config=vite/x.ts",
    // A word after a flag with no `=` is that flag's value, so a flag that takes none locks with its file (a wait).
    "pnpm test --config vite/x.ts",
    "pnpm test --outputFile reports/out.json",
    "pnpm test -t 'parses foo.ts'",
    "pnpm test --run src/foo.test.ts",
    "pnpm test --run > out.txt",
    "pnpm test -- --run",
    "pnpm test 2>&1 | tail -5",
    "pnpm test > out.txt",
    "pnpm test > src/out.ts",
    "pnpm test --run 2>err.txt",
    "pnpm test >& logs/out.txt",
    "pnpm test &>> logs/out.txt",
    "pnpm test <<< src/in.ts",
    "pnpm test 10> logs/out.txt",
  ];
  for (const c of whole) test(`Bash: ${c}`, () => rewritten(c, `${L}${c}`));
  test("Bash: git status && pnpm test", () => rewritten("git status && pnpm test", `git status && ${L}pnpm test`));
  test("PowerShell: pnpm test *>&1 | Select-Object -Last 5", () =>
    rewritten("pnpm test *>&1 | Select-Object -Last 5", `${L}pnpm test *>&1 | Select-Object -Last 5`, "PowerShell"));

  const named = [
    "pnpm test src/foo.test.ts",
    "pnpm test foo.test.ts",
    "pnpm test foo.test.tsx",
    "pnpm test lib.test.js",
    "pnpm test a.test.mjs",
    "pnpm test a.test.cjs",
    "pnpm test a.test.jsx",
    "pnpm test src/features/sidebar",
    "pnpm test src/a.test.ts src/b.test.ts",
    "pnpm test -- src/foo.test.ts",
    "pnpm test --run -- src/foo.test.ts",
    "pnpm test --reporter verbose src/foo.test.ts",
    "pnpm test --run=true src/foo.test.ts",
    "pnpm test > out.txt src/foo.test.ts",
    "pnpm run test src/foo.test.ts",
    "pnpm test:claude",
    "pnpm exec test",
    `${L}pnpm test`,
  ];
  for (const c of named) test(`untouched: ${c}`, () => untouched(c));
  test("PowerShell: pnpm test src\\foo.test.ts", () => untouched("pnpm test src\\foo.test.ts", "PowerShell"));

  test("a cargo run and a full pnpm test take the same lock, so they wait on each other", () =>
    rewritten("cargo test -p marshell-core -j 4 && pnpm test", `${L}cargo test -p marshell-core -j 4 && ${L}pnpm test`));

  // A full suite gets its own reason in Monitor; a command that also builds Rust keeps cargo's.
  const MONITOR_TEST = `Monitor commands can't be rerouted, so run a full pnpm test there through the machine-wide cargo lock, which keeps two full Vitest suites from timing each other out: ${L}pnpm test <args>.`;
  const monitor = (command, reason) =>
    assert.deepEqual(JSON.parse(route(command, "Monitor").out), {
      hookSpecificOutput: { hookEventName: "PreToolUse", permissionDecision: "deny", permissionDecisionReason: reason },
    });
  test("Monitor refuses a full pnpm test with its own reason and the wrapper hint", () => monitor("pnpm test", MONITOR_TEST));
  test("Monitor refuses a full pnpm test beside a cargo build with cargo's reason", () =>
    monitor("pnpm test && cargo build", MONITOR));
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
    rewritten(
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
      assert.equal(bash.updatedInput.command, `node '${lock.replace(/'/g, "'\\''")}' cargo test`);
      const ps = run("PowerShell");
      assert.equal(ps.updatedInput.command, `node '${lock.replace(/'/g, "''")}' cargo test`);
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe("route-cargo never approves: every routed command gets no permission decision (the owner's decision)", () => {
  // Routing only rewrites; the normal permission flow (another hook's ask or deny, the settings' rules) decides the call.
  const commands = [
    ["Bash", "cargo test -p marshell-core"],
    ["Bash", "cargo publish"],
    ["Bash", "cargo build && cargo test"],
    ["Bash", 'cargo test "$(rm -rf target2)"'],
    ["Bash", "cargo test > ~/.bashrc"],
    ["Bash", 'env -S "rm -rf x" cargo test'],
    ["Bash", "pnpm tauri build --no-bundle"],
    ["PowerShell", "cargo test -p marshell-core"],
    ["PowerShell", "& {cargo build}"],
    ["PowerShell", "cargo test --target-dir ${env:TEMP}/t"],
  ];
  for (const [tool, command] of commands) {
    test(`${tool}: ${command}`, () => {
      const out = JSON.parse(route(command, tool).out).hookSpecificOutput;
      assert.ok(out.updatedInput.command.includes(L), out.updatedInput.command);
      assert.equal("permissionDecision" in out, false, JSON.stringify(out));
    });
  }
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

describe("route-cargo: a tauri dev in Monitor is refused with the live-check script as the hint (#270)", () => {
  // Why: the bare wrapper would start the dev app against the real homes, which guard-shell's S6 refuses; the
  // live-check script takes the lock and sets every scratch home, so it is the safe next try.
  const LIVE =
    "The dev app runs only in a live check, through the live-check script, which takes the machine-wide cargo lock and sets every home to a scratch folder: from the checkout's root, pwsh -NoProfile -File .claude/skills/marshell-live-check/live-check.ps1 start -Scratch <new folder>, as the marshell-live-check skill says.";
  const refused = (command) =>
    assert.deepEqual(JSON.parse(route(command, "Monitor").out), {
      hookSpecificOutput: { hookEventName: "PreToolUse", permissionDecision: "deny", permissionDecisionReason: LIVE },
    });
  test("pnpm tauri dev, with a hint that names a script that exists", () => {
    refused("pnpm tauri dev");
    assert.ok(fs.existsSync(path.join(ROOT, ".claude", "skills", "marshell-live-check", "live-check.ps1")));
  });
  test("pnpm run tauri dev, with its output piped", () => refused("pnpm run tauri dev 2>&1 | grep -m1 error"));
  test("cargo tauri dev", () => refused("cargo tauri dev"));
  test("a tauri dev beside another build", () => refused("cargo build && pnpm tauri dev"));
  // One reading of a tauri dev, shared with guard-shell's S6 (shell-words.mjs): flags between tauri and dev skipped.
  test("cargo tauri --verbose dev, as S6 reads it", () => refused("cargo tauri --verbose dev"));
  test("cargo tree -i tauri -e dev gets the wrapper hint: tauri there is a package name", () =>
    assert.deepEqual(JSON.parse(route("cargo tree -i tauri -e dev", "Monitor").out), {
      hookSpecificOutput: { hookEventName: "PreToolUse", permissionDecision: "deny", permissionDecisionReason: MONITOR },
    }));
  test("Bash and PowerShell still only rewrite a tauri dev", () => {
    for (const tool of ["Bash", "PowerShell"]) {
      const out = JSON.parse(route("pnpm tauri dev", tool).out).hookSpecificOutput;
      assert.equal("permissionDecision" in out, false, JSON.stringify(out));
      assert.ok(out.updatedInput.command.endsWith("pnpm tauri dev"), out.updatedInput.command);
    }
  });
});

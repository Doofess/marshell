// Tests for what cargo-lock.mjs reads from a command (#591): its steps, by the ticket's table, and its target folder.
import { test, describe, after } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { stepsOf, targetFolder } from "./cargo-stages.mjs";

const needs = (command, env = {}) => stepsOf(command.split(" "), env).map((s) => s.need);

describe("the stage each command takes (#591)", () => {
  const TABLE = [
    [["build"], [
      "cargo clippy --workspace --all-targets -- -D warnings",
      "cargo check",
      "cargo build -p marshell-app -j 4",
      "cargo +nightly b",
      "cargo test --workspace --no-run",
      "C:/x/cargo.exe --color never clippy",
      "pnpm build:hook",
      "pnpm run build:hook",
    ]],
    [["build", "run"], [
      "cargo test --workspace -j 4",
      "cargo t -p marshell-core -p marshell-host some_filter",
      "cargo test -p marshell-core -- --nocapture",
    ]],
    [["run"], ["pnpm test", "pnpm.cmd test --reporter dot", "pnpm run test"]],
    [["both"], [
      "pnpm tauri dev",
      "pnpm tauri build",
      "cargo run -p marshell-cli",
      "cargo bench",
      "cargo build --release",
      "cargo clippy -r",
      "cargo test --profile release",
      "cargo test --doc",
      "cargo test -p marshell-core -- --ignored",
      "cargo test -- --nocapture --include-ignored",
      "cargo nextest run",
      "cargo --version",
      "pnpm build:hook:release",
      "pnpm build:installer",
      "pnpm build:hook --release",
      "pnpm check:generated",
      "node some-script.mjs",
    ]],
    [["target"], ["cargo clean", "cargo clean --profile dev --manifest-path C:/x/Cargo.toml"]],
    [[null], ["cargo fmt --all", "pnpm test src/lib/keymap.test.ts"]],
  ];
  for (const [want, commands] of TABLE) {
    for (const command of commands) test(`${want}: ${command}`, () => assert.deepEqual(needs(command), want));
  }

  test("a cargo test builds with the same arguments and --no-run, put before --", () => {
    assert.deepEqual(stepsOf(["cargo", "test", "-p", "a", "b", "--", "--nocapture"], {}).map((s) => s.argv), [
      ["cargo", "test", "-p", "a", "b", "--no-run", "--", "--nocapture"],
      ["cargo", "test", "-p", "a", "b", "--", "--nocapture"],
    ]);
  });

  test("MARSHELL_CARGO_ALONE=1 takes both stages in one step; what needs no turn still needs none", () => {
    const env = { MARSHELL_CARGO_ALONE: "1" };
    assert.deepEqual(needs("cargo test", env), ["both"]);
    assert.deepEqual(needs("cargo clippy", env), ["both"]);
    assert.deepEqual(needs("pnpm test", env), ["both"]);
    assert.deepEqual(needs("cargo clean", env), ["target"]);
    assert.deepEqual(needs("cargo fmt", env), [null]);
  });
});

describe("the target folder a command uses (#591)", () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "cargo-stages-"));
  after(() => fs.rmSync(dir, { recursive: true, force: true }));
  // A worktree nested in the main checkout, as Claude Code's are.
  const inner = path.join(dir, ".claude", "worktrees", "w");
  const crate = path.join(inner, "crates", "core");
  fs.mkdirSync(crate, { recursive: true });
  for (const root of [dir, inner]) fs.writeFileSync(path.join(root, "Cargo.toml"), '[workspace]\nmembers = ["crates/*"]\n');
  fs.writeFileSync(path.join(crate, "Cargo.toml"), '[package]\nname = "core"\n');
  const of = (command, cwd, env = {}, ...more) => targetFolder([...command.split(" "), ...more], cwd, env);

  test("the nearest workspace above the current folder, or above --manifest-path", () => {
    const own = of("cargo test", inner);
    assert.equal(of("cargo test", crate), own);
    assert.equal(of("pnpm build:hook", inner), own);
    assert.equal(of("cargo clean --manifest-path", dir, {}, path.join(inner, "Cargo.toml")), own);
    assert.equal(of("cargo clean", dir, {}, `--manifest-path=${path.join(crate, "Cargo.toml")}`), own);
    assert.notEqual(of("cargo test", dir), own);
  });

  test("--target-dir and CARGO_TARGET_DIR name it outright, and a value after -- names nothing", () => {
    const own = of("cargo test", inner);
    assert.equal(of("cargo build --target-dir", dir, {}, path.join(inner, "target")), own);
    assert.equal(of("cargo build", dir, { CARGO_TARGET_DIR: path.join(inner, "target") }), own);
    assert.equal(of("cargo test -- --target-dir x", inner), own);
  });

  test("a link to the checkout is the same folder", () => {
    // Why: C:\dev\marshell is a link to C:\dev\Airport.
    const link = path.join(dir, "link");
    fs.symlinkSync(inner, link, "junction");
    assert.equal(of("cargo test", link), of("cargo test", inner));
  });

  test("a full pnpm test uses no target folder", () => assert.equal(of("pnpm test", inner), null));
});

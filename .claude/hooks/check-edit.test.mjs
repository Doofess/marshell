// Tests for the after-edit Rust format check (check-edit.mjs). Each case runs the hook as a child process with the
// PostToolUse JSON on stdin, as Claude Code runs it after an agent's Edit or Write.
import { test, describe, after } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const HOOK = path.join(HERE, "check-edit.mjs");

const created = [];
after(() => {
  for (const dir of created) fs.rmSync(dir, { recursive: true, force: true });
});

/** A scratch checkout: a `.git` folder, the repo's edition and width settings, and the given files. */
function checkout(files) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "check-edit-"));
  created.push(root);
  fs.mkdirSync(path.join(root, ".git"));
  fs.writeFileSync(path.join(root, "Cargo.toml"), '[workspace.package]\nedition = "2024"\n');
  fs.writeFileSync(path.join(root, "rustfmt.toml"), "max_width = 120\n");
  for (const [name, text] of Object.entries(files)) {
    fs.mkdirSync(path.dirname(path.join(root, name)), { recursive: true });
    fs.writeFileSync(path.join(root, name), text);
  }
  return root;
}

function run(stdin, env = process.env) {
  const r = spawnSync(process.execPath, [HOOK], { input: stdin, encoding: "utf8", env, timeout: 60000 });
  return { status: r.status, stdout: r.stdout ?? "", stderr: r.stderr ?? "" };
}

function edited(file, { tool = "Edit", cwd } = {}) {
  return run(JSON.stringify({ tool_name: tool, tool_input: { file_path: file }, cwd: cwd ?? path.dirname(file) }));
}

const UNFORMATTED = "fn main(){let x=1;}\n";
const FORMATTED = "fn main() {\n    let x = 1;\n}\n";
// 108 characters: rustfmt's default width (100) breaks it, the repo's 120 keeps it.
const WIDE =
  "fn main() {\n    let total = alpha_value + beta_value + gamma_value + delta_value + epsilon_value + zeta_value + eta_val;\n}\n";

describe("check-edit: rustfmt advice after an edit", () => {
  test("a Rust file rustfmt would change gets advice naming the file and cargo fmt, on exit 2", () => {
    const root = checkout({ "src/lib.rs": UNFORMATTED });
    const r = edited(path.join(root, "src", "lib.rs"));
    assert.equal(r.status, 2, r.stderr);
    assert.match(r.stderr, /lib\.rs/);
    assert.match(r.stderr, /cargo fmt --all/);
    assert.match(r.stderr, /the edit stands/i);
    assert.match(r.stderr, /\+fn main\(\) \{/); // the diff itself, so the agent sees what changes
  });

  test("a Write is checked the same way", () => {
    const root = checkout({ "a.rs": UNFORMATTED });
    assert.equal(edited(path.join(root, "a.rs"), { tool: "Write" }).status, 2);
  });

  test("a formatted Rust file passes silently", () => {
    const root = checkout({ "a.rs": FORMATTED });
    const r = edited(path.join(root, "a.rs"));
    assert.deepEqual([r.status, r.stderr, r.stdout], [0, "", ""]);
  });

  test("the checkout's rustfmt.toml is honoured", () => {
    const root = checkout({ "a.rs": WIDE });
    assert.equal(edited(path.join(root, "a.rs")).status, 0);
  });

  test("a relative path resolves against the input's cwd", () => {
    const root = checkout({ "a.rs": UNFORMATTED });
    assert.equal(edited("a.rs", { cwd: root }).status, 2);
  });

  test("only Rust files are checked", () => {
    const root = checkout({ "a.ts": UNFORMATTED, "a.md": UNFORMATTED });
    for (const name of ["a.ts", "a.md"]) assert.deepEqual(edited(path.join(root, name)).status, 0, name);
  });

  test("it never refuses: unreadable input, a missing file or no rustfmt all pass silently", () => {
    const root = checkout({ "a.rs": UNFORMATTED });
    for (const stdin of ["", "not json", "[]", JSON.stringify({ tool_name: "Edit", tool_input: {} })]) {
      const r = run(stdin);
      assert.deepEqual([r.status, r.stderr, r.stdout], [0, "", ""], stdin);
    }
    assert.equal(edited(path.join(root, "gone.rs")).status, 0);
    const env = {};
    for (const [k, v] of Object.entries(process.env)) if (k.toLowerCase() !== "path") env[k] = v;
    env.PATH = root; // no rustfmt here
    const r = run(JSON.stringify({ tool_name: "Edit", tool_input: { file_path: path.join(root, "a.rs") } }), env);
    assert.deepEqual([r.status, r.stderr], [0, ""]);
  });
});

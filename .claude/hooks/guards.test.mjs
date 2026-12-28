// Tests for the PreToolUse guard hooks. Each case runs the hook as a child process with a JSON stdin.
import { test, describe, before, after } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { bashParseCheck, documented } from "./test-kit.mjs";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const WIN = process.platform === "win32";

// ---- reasons, copied verbatim from the plan's tables -------------------------------------------------------------
const R = {
  S1: "Stop processes by PID only, after listing the tree: real harnesses run on this machine (SCOPE.md).",
  S2: "Don't delete a variable-built path recursively. Use a literal scratch path, and ask before cleaning scratch folders.",
  S3: 'The stash is shared with other sessions. Use a WIP commit, or git stash push -u -m "<tag>" and apply by SHA.',
  S3D: "The stash is shared by every session and worktree, so clear or an unnamed drop can destroy another session's work. Drop a stash by its SHA, and only your own.",
  S4: "Credential files and the real StackADE token are off limits (SCOPE.md). A live check reads its scratch home's token.",
  S5: "Don't name a test binary like a real CLI. Use a name like codex-stackade-test.exe.",
  S6: "The app starts only in a live check, with STACKADE_HOME, STACKADE_DEFAULT_FOLDER, STACKADE_DOWNLOADS, STACKADE_CLAUDE_SETTINGS, CLAUDE_CONFIG_DIR, CODEX_HOME, COPILOT_HOME, QWEN_HOME and USERPROFILE set to scratch folders and STACKADE_LIVE_CHECK=1 (AGENTS.md), and MARSHELL_HOME, MARSHELL_DEFAULT_FOLDER, MARSHELL_DOWNLOADS, MARSHELL_CLAUDE_SETTINGS and MARSHELL_LIVE_CHECK=1 too, since a worktree cut before the rename (#722) still starts the old app, each exported or set on the start itself: run .claude/skills/stackade-live-check/live-check.ps1 start, as the stackade-live-check skill says.",
  S6OLD:
    "The app under its old name may be the owner's installed one, with their real data, and a live check is of StackADE: no session starts it by that name, the scratch set or not (SCOPE.md).",
  S6U: "stade uninstall with --yes, -y or piped input writes the real harness configs, Codex's ~/.agents skill, ~/.gemini and the WSL distros, which no scratch variable fully redirects, so no session runs it. Plain stade uninstall only shows what would change; the uninstall code is tested in-process with temporary homes.",
  S7: "This can't be undone. Confirm with the user first.",
  S8: "Run cargo fmt --all before a Rust commit.",
  S9: `Run agy only through the agy-ask skill's script (node .claude/skills/agy-ask/run.mjs <brief file> <output file>), which starts it read-only with no shell; from the shell itself only agy --version, --help or models. Text that mentions agy is fine as a message: -m, --grep, --title or --body, or a quoted heredoc, in git commit, tag, notes, log or show, or gh pr or issue. To search for the word, use the Grep tool.`,
  S10: "Uncommitted work in a tree may be the owner's or another agent's, and a worker once wiped the lead's, so no session discards it: no checkout or restore of files from git, and no forced checkout or switch. Unstage with git restore --staged <path>, change branch with git switch <branch>, and set your own work aside with a WIP commit.",
  S11: "Global and system git config is shared by every repo on this PC, so no session writes it: git config --global or --system, or a --file that is the global config. Reads pass (--get, --list, a key alone), and so do writes to a clone's own config (git config user.email <address>) and to a scratch file (git config --file <scratch file>).",
  F1: "src/generated is written by ts-rs. Change crates/protocol and run cargo test -p stackade-protocol.",
  F3: "Capabilities, the CSP and the API guard change only with the user's word (SCOPE.md).",
  F4: "Real CLI configuration and StackADE data are off limits while developing (SCOPE.md).",
};

// ---- helpers -----------------------------------------------------------------------------------------------------
const created = [];
function tmp(prefix) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
  created.push(dir);
  return dir;
}
after(() => {
  for (const dir of created) fs.rmSync(dir, { recursive: true, force: true });
});

// A fake home, so the tests never look at or touch the real one.
const FAKE_HOME = tmp("guards-home-");
const FAKE_HOME_ENV = { USERPROFILE: FAKE_HOME, HOME: FAKE_HOME };

// The app was called this until 2026-12-28. Its homes, with the owner's data, and its programs are still on this PC.
const OLD_NAME = "marshell";
const OLD_FOLDER = "Marshell";
const APP_HOMES = [".stackade", ".stackade-dev", `.${OLD_NAME}`, `.${OLD_NAME}-dev`];

/** process.env with every case variant of PATH removed, then PATH set to `value`. */
function envWithPath(value) {
  const env = {};
  for (const [k, v] of Object.entries(process.env)) if (k.toLowerCase() !== "path") env[k] = v;
  env.PATH = value;
  return env;
}

function run(hook, stdin, { env, realHome } = {}) {
  const childEnv = env ?? { ...process.env, ...(realHome ? {} : FAKE_HOME_ENV) };
  const r = spawnSync(process.execPath, [path.join(HERE, hook)], {
    input: stdin,
    encoding: "utf8",
    env: childEnv,
    timeout: 60000,
  });
  return { status: r.status, stdout: r.stdout ?? "", stderr: r.stderr ?? "" };
}

function shell(command, { cwd = FAKE_HOME, tool = "Bash", env, realHome } = {}) {
  return { ...run("guard-shell.mjs", JSON.stringify({ tool_name: tool, tool_input: { command }, cwd }), { env, realHome }), call: { command, tool, cwd } };
}
const ps = (command, opts = {}) => shell(command, { ...opts, tool: "PowerShell" });

function edit(file, { tool = "Edit", key = "file_path", cwd, env } = {}) {
  return run("guard-files.mjs", JSON.stringify({ tool_name: tool, tool_input: { [key]: file }, cwd }), { env });
}

function decision(r, kind, reason) {
  assert.equal(r.status, 0, r.stderr);
  assert.deepEqual(JSON.parse(r.stdout), {
    hookSpecificOutput: { hookEventName: "PreToolUse", permissionDecision: kind, permissionDecisionReason: reason },
  });
}
// The calls S6 refused, and the ones guard-shell.mjs let through, which the check of the starts at the end compares.
const refusedStarts = [];
const allowedCalls = [];
function denied(r, reason) {
  decision(r, "deny", reason);
  if (reason === R.S6) refusedStarts.push(r.call);
}
const asked = (r, reason) => decision(r, "ask", reason);
// The Bash commands guard-shell.mjs let through in a test, which the bash parse check at the end parses.
const letThrough = [];
function none(r) {
  assert.equal(r.status, 0, r.stderr);
  assert.equal(r.stdout, "");
  if (r.call) allowedCalls.push(r.call);
  if (r.call?.tool === "Bash") letThrough.push(r.call.command);
}

const GIT_ID = ["-c", "user.name=t", "-c", "user.email=t@t"];
function git(dir, ...args) {
  const r = spawnSync("git", [...GIT_ID, "-C", dir, ...args], { encoding: "utf8" });
  assert.equal(r.status, 0, `git ${args.join(" ")}: ${r.stderr}`);
  return r.stdout;
}

/** A temp git repo. With `stackade`, it has crates/protocol and src-tauri, which makes it look like a checkout of this repo. */
function mkRepo({ stackade = true } = {}) {
  const dir = tmp("guards-repo-");
  git(dir, "init", "-q");
  if (stackade) {
    for (const d of ["crates/protocol", "src-tauri"]) {
      fs.mkdirSync(path.join(dir, d), { recursive: true });
      fs.writeFileSync(path.join(dir, d, ".gitkeep"), "");
    }
  }
  return dir;
}

function writeAndStage(dir, rel, content) {
  const file = path.join(dir, rel);
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, content);
  git(dir, "add", rel);
}

const fwd = (p) => p.replace(/\\/g, "/");

/** The 8.3 short form of an existing path (Windows), or null when there is none. */
function shortPath(p) {
  if (!WIN) return null;
  const r = spawnSync(`for %I in ("${p}") do @echo %~sI`, { shell: true, encoding: "utf8" });
  const s = (r.stdout ?? "").trim();
  return r.status === 0 && s && s.toLowerCase() !== p.toLowerCase() ? s : null;
}
const SHORT_HOME = shortPath(FAKE_HOME);
const NO_SHORT = !SHORT_HOME && "no 8.3 short name for the temp home on this machine";

// The app's four variables under its old name, which a worktree cut before the rename still reads.
const OLD_VARS = ["MARSHELL_HOME", "MARSHELL_DEFAULT_FOLDER", "MARSHELL_DOWNLOADS", "MARSHELL_CLAUDE_SETTINGS"];
const [OLD_HOME, OLD_DEFAULT_FOLDER, OLD_DOWNLOADS, OLD_CLAUDE_SETTINGS] = OLD_VARS;
const OLD_MARKER = "MARSHELL_LIVE_CHECK";
const MARKERS = ["STACKADE_LIVE_CHECK", OLD_MARKER];
// S6's scratch set, as AGENTS.md lists it for a live check: each variable with a scratch value and a real one. A marker
// names no folder: its value is 1, and its "real" one is a value that leaves the app out of scratch mode.
const SCRATCH_SET = {
  ...Object.fromEntries(MARKERS.map((name) => [name, { bash: "1", ps: "1", realBash: "0", realPs: "true" }])),
  [OLD_HOME]: { bash: "/tmp/mh", ps: "C:\\s\\mh", realBash: `~/.${OLD_NAME}`, realPs: `$HOME\\.${OLD_NAME}-dev` },
  [OLD_DEFAULT_FOLDER]: { bash: "/tmp/home/StackADE", ps: "C:\\s\\home\\StackADE", realBash: `$HOME/${OLD_FOLDER}`, realPs: `$HOME\\${OLD_FOLDER}` },
  [OLD_DOWNLOADS]: { bash: "/tmp/home/Downloads", ps: "C:\\s\\home\\Downloads", realBash: "~/Downloads", realPs: "$HOME\\Downloads" },
  [OLD_CLAUDE_SETTINGS]: {
    bash: "/tmp/proj/.claude/settings.local.json",
    ps: "C:\\s\\proj\\.claude\\settings.local.json",
    realBash: "~/.claude/settings.json",
    realPs: "$HOME\\.claude\\settings.json",
  },
  STACKADE_HOME: { bash: "/tmp/mh", ps: "C:\\s\\mh", realBash: "~/.stackade", realPs: "$HOME\\.stackade" },
  STACKADE_DEFAULT_FOLDER: { bash: "/tmp/home/StackADE", ps: "C:\\s\\home\\StackADE", realBash: "$HOME/StackADE", realPs: "$HOME\\StackADE" },
  STACKADE_CLAUDE_SETTINGS: {
    bash: "/tmp/proj/.claude/settings.local.json",
    ps: "C:\\s\\proj\\.claude\\settings.local.json",
    realBash: "~/.claude/settings.json",
    realPs: "$HOME\\.claude\\settings.json",
  },
  CLAUDE_CONFIG_DIR: { bash: "/tmp/cc", ps: "C:\\s\\cc", realBash: "~/.claude", realPs: "$HOME\\.claude" },
  CODEX_HOME: { bash: "/tmp/cx", ps: "C:\\s\\cx", realBash: "~/.codex", realPs: "$HOME\\.codex" },
  COPILOT_HOME: { bash: "/tmp/home/.copilot", ps: "C:\\s\\home\\.copilot", realBash: "$HOME/.copilot", realPs: "$HOME\\.copilot" },
  QWEN_HOME: { bash: "/tmp/home/.qwen", ps: "C:\\s\\home\\.qwen", realBash: "~/.qwen", realPs: "$HOME\\.qwen" },
  STACKADE_DOWNLOADS: { bash: "/tmp/home/Downloads", ps: "C:\\s\\home\\Downloads", realBash: "~/Downloads", realPs: "$HOME\\Downloads" },
  USERPROFILE: { bash: "/tmp/home", ps: "C:\\s\\home", realBash: "$HOME", realPs: "$HOME" },
};
/** The scratch set as Bash prefix words; `over` replaces a value, and an `undefined` one leaves the variable out. */
function scratchBash(over = {}) {
  return Object.entries(SCRATCH_SET)
    .map(([name, v]) => [name, name in over ? over[name] : v.bash])
    .filter(([, value]) => value !== undefined)
    .map(([name, value]) => `${name}=${value}`)
    .join(" ");
}
/** The scratch set as PowerShell `$env:` assignments, each ending in `;`, as scratchBash. */
function scratchPs(over = {}) {
  return Object.entries(SCRATCH_SET)
    .map(([name, v]) => [name, name in over ? over[name] : v.ps])
    .filter(([, value]) => value !== undefined)
    .map(([name, value]) => `$env:${name} = "${value}";`)
    .join(" ");
}
const SCRATCH_BASH = scratchBash();
const SCRATCH_PS = scratchPs();
// The set without the old names: the old app started with it would use the owner's real homes.
const NO_OLD = Object.fromEntries([...OLD_VARS, OLD_MARKER].map((name) => [name, undefined]));
const NEW_ONLY_BASH = scratchBash(NO_OLD);
const NEW_ONLY_PS = scratchPs(NO_OLD);
// The cargo-lock wrapper as AGENTS.md gives it to the other harnesses, and as route-cargo.mjs writes it.
const LOCK = `node '${fwd(path.join(HERE, "cargo-lock.mjs"))}'`;
const monitor = (command, opts = {}) => shell(command, { ...opts, tool: "Monitor" });

// cargo is needed for the S8 tests that run `cargo fmt`, with the same env the hook child gets (the real home).
const HAS_CARGO = spawnSync("cargo", ["fmt", "--version"], { env: process.env, encoding: "utf8" }).status === 0;

// ---- fail open (Review Focus 2) ----------------------------------------------------------------------------------
describe("fail open", () => {
  const inputs = [
    ["empty stdin", ""],
    ["non-JSON stdin", "nope"],
    ["JSON array", "[]"],
    ["empty object", "{}"],
    ["no tool_input (Bash)", '{"tool_name":"Bash"}'],
    ["no tool_input (Edit)", '{"tool_name":"Edit"}'],
    ["empty tool_input (Bash)", '{"tool_name":"Bash","tool_input":{}}'],
    ["empty tool_input (Write)", '{"tool_name":"Write","tool_input":{}}'],
    ["non-string command", '{"tool_name":"Bash","tool_input":{"command":123}}'],
    ["non-string file_path", '{"tool_name":"Write","tool_input":{"file_path":42}}'],
    ["unknown tool", '{"tool_name":"Read","tool_input":{"file_path":"SCOPE.md","command":"git stash"}}'],
  ];
  for (const hook of ["guard-shell.mjs", "guard-files.mjs"]) {
    for (const [name, stdin] of inputs) {
      test(`${hook}: ${name}`, () => none(run(hook, stdin)));
    }
  }
});

// ---- S1 ----------------------------------------------------------------------------------------------------------
describe("S1: killing by name", () => {
  const bad = [
    "taskkill /IM claude.exe /F",
    "taskkill /f /im codex.exe",
    "taskkill.exe //IM node.exe",
    "pkill -f claude",
    "killall node",
    "cd x && taskkill /IM foo.exe",
    "env FOO=1 pkill node",
    "FOO=1 killall node",
  ];
  for (const c of bad) test(`Bash: ${c}`, () => denied(shell(c), R.S1));
  const badPs = [
    "Stop-Process -Name node -Force",
    "Stop-Process -ProcessName claude",
    "Get-Process claude | Stop-Process",
    "& taskkill /IM codex.exe",
    "$p = 1; stop-process -name node",
    "Get-Process claude | Where-Object { $_.Id -ne 1 } | Stop-Process -Force",
    "Get-Process claude | ForEach-Object { $_.Kill() }",
    "kill -Name claude",
    "spps -Name claude",
    "Stop-Process -N claude",
    "stop-process -na claude",
    "(Get-Process codex).Kill()",
  ];
  for (const c of badPs) test(`PowerShell: ${c}`, () => denied(ps(c), R.S1));

  const ok = [
    "taskkill /PID 123 /T /F",
    "Stop-Process -Id 123",
    'echo "Ruling: taskkill /IM is denied" >> progress.md',
    'grep -n "pkill" docs/x.md',
    "git log --grep=taskkill",
    "Get-Process -Id 4242 | Stop-Process -Force",
    "Stop-Process -Id 4242",
    "Get-Process -Name claude",
    "kill -n 9 123",
  ];
  for (const c of ok) test(`no decision: ${c}`, () => none(shell(c)));
});

// ---- S2 ----------------------------------------------------------------------------------------------------------
describe("S2: variable-built recursive delete", () => {
  const bad = [
    'rm -rf "$TMP/mh"',
    "rm -fr $dir",
    "rm -r $HOME/x",
    "rm -rf %TEMP%\\mh",
    "rm -rf \x60pwd\x60/x",
    "rm -Rf $(pwd)/x",
    "ls && rm -rf $dir",
    'for d in a b; do rm -rf "$d"; done',
  ];
  for (const c of bad) test(`Bash: ${c}`, () => denied(shell(c), R.S2));
  const badPs = [
    'Remove-Item -Recurse -Force "$env:TEMP\\mh$id"',
    "Remove-Item $x -Recurse",
    "Remove-Item -Path C:\\Users\\x\\$dir -Recurse -Force",
    "rm -r -force $x",
    "ri -r $dir",
    "rmdir -Recurse -Force $dir",
    "del -Recurse $env:TEMP/x",
    "erase -Recurse $x",
    "rd -Recurse $x",
    "try { Remove-Item -Recurse $x } catch {}",
  ];
  for (const c of badPs) test(`PowerShell: ${c}`, () => denied(ps(c), R.S2));

  const ok = [
    "rm -rf C:/Users/x/AppData/Local/Temp/claude/scratch/mh1",
    "rm -f $x",
    "rm file.txt",
    "rm -d $x",
  ];
  for (const c of ok) test(`no decision: ${c}`, () => none(shell(c)));
  const okPs = [
    "Remove-Item -Recurse -Force C:\\Users\\x\\AppData\\Local\\Temp\\mh1",
    "Remove-Item -Force $x",
  ];
  for (const c of okPs) test(`no decision (PowerShell): ${c}`, () => none(ps(c)));
});

// ---- S3 ----------------------------------------------------------------------------------------------------------
describe("S3: git stash", () => {
  const bad = [
    "git stash",
    "git stash pop",
    "git stash save wip",
    "git stash push",
    "git stash push -u",
    "git stash -u",
    "git stash push -- src/a.ts",
    "git -C C:\\dev\\x stash",
    "git stash; echo done",
    "git.exe stash pop",
    "if true; then git stash pop; fi",
    "time git stash pop",
    "nohup git stash pop",
    "while true; do git stash; done",
    "! git stash pop",
    "{ git stash pop; }",
  ];
  for (const c of bad) test(`Bash: ${c}`, () => denied(shell(c), R.S3));
  test("PowerShell: git stash pop", () => denied(ps("git stash pop"), R.S3));
  test("PowerShell: & git stash", () => denied(ps("& git stash"), R.S3));
  test("PowerShell: try { git stash pop } catch {}", () => denied(ps("try { git stash pop } catch {}"), R.S3));
  test("PowerShell: } catch { git stash pop }", () => denied(ps("try {\n  foo\n} catch { git stash pop }"), R.S3));
  test("PowerShell: } finally { git stash pop }", () => denied(ps("try {\n  foo\n} finally { git stash pop }"), R.S3));
  for (const c of ["git stash clear", "git stash drop", "git stash drop -q", "git -C x stash clear"]) {
    test(`Bash: ${c}`, () => denied(shell(c), R.S3D));
  }

  const ok = [
    "git stash list",
    "git stash apply 1a2b3c",
    'git stash push -u -m "wip-x"',
    "git stash push --message wip",
    "git stash drop stash@{2}",
    "git stash drop 1a2b3c4d",
    "git stash drop -q stash@{0}",
    "git stash show -p",
  ];
  for (const c of ok) test(`no decision: ${c}`, () => none(shell(c)));
});

// ---- the app's homes and programs, under both names --------------------------------------------------------------
describe("the app's real homes are guarded under both names, the dev ones too", () => {
  for (const home of APP_HOMES) {
    test(`S4, Bash: cat ~/${home}/run/endpoint.json`, () => denied(shell(`cat ~/${home}/run/endpoint.json`), R.S4));
    test(`S4, PowerShell: ${home}\\run\\endpoint.json`, () =>
      denied(ps(`Get-Content $env:USERPROFILE\\${home}\\run\\endpoint.json`), R.S4));
    for (const name of ["STACKADE_HOME", OLD_HOME]) {
      test(`S6: ${name}=~/${home}`, () => denied(shell(`${scratchBash({ [name]: `~/${home}` })} pnpm tauri dev`), R.S6));
    }
    test(`F4: a write in ~/${home}`, () => {
      denied(edit(path.join(FAKE_HOME, home, "settings.json"), { tool: "Write" }), R.F4);
      denied(edit(`~/${home}/run/endpoint.json`), R.F4);
    });
    test(`F4: a lookalike of ~/${home} gives no decision`, () => none(edit(path.join(FAKE_HOME, `${home}-notes`, "a.md"))));
    test(`the Read tool is denied ~/${home}/run/endpoint.json`, () => {
      const settings = JSON.parse(fs.readFileSync(path.join(HERE, "..", "settings.json"), "utf8"));
      assert.ok(settings.permissions.deny.includes(`Read(~/${home}/run/endpoint.json)`));
    });
    test(`live-check.ps1 refuses a scratch folder in ~/${home}`, () => {
      const script = fs.readFileSync(path.join(HERE, "..", "skills", "stackade-live-check", "live-check.ps1"), "utf8");
      const real = /^foreach \(\$real in @\(([^)]*)\)/m.exec(script)[1];
      assert.ok(real.includes(`"$HOME\\${home}"`), real);
    });
  }
  for (const name of ["STACKADE_DEFAULT_FOLDER", OLD_DEFAULT_FOLDER]) {
    for (const folder of ["StackADE", OLD_FOLDER]) {
      test(`S6: ${name}=~/${folder} is a real folder`, () =>
        denied(shell(`${scratchBash({ [name]: `~/${folder}` })} pnpm tauri dev`), R.S6));
    }
  }

  for (const c of [
    `${OLD_NAME} uninstall --yes`,
    `echo y | ${OLD_NAME} uninstall`,
    `& "$env:USERPROFILE\\.${OLD_NAME}\\bin\\${OLD_NAME}.exe" uninstall -y`,
    `cargo run -p ${OLD_NAME}-cli -- uninstall --yes`,
  ]) {
    test(`S6U: ${c}`, () => denied(ps(c), R.S6U));
  }
  // By its own name the old app is refused whatever is set: it may be the owner's installed one.
  for (const c of [`${OLD_NAME} new --start`, `target/debug/${OLD_NAME}-app.exe`, `cargo run -p ${OLD_NAME}-app`]) {
    test(`S6: ${c}, with the scratch set or without`, () => {
      denied(shell(c), R.S6OLD);
      denied(shell(`${SCRATCH_BASH} ${c}`), R.S6OLD);
    });
  }
  test("S6: Start-Process on the old app, with the scratch set", () =>
    denied(ps(`${SCRATCH_PS} Start-Process target\\debug\\${OLD_NAME}-app.exe`), R.S6OLD));
  for (const c of [`${OLD_NAME} list --json`, `${OLD_NAME} uninstall`, `ls ~/.${OLD_NAME}`, `git log --grep ${OLD_NAME}`]) {
    test(`no decision: ${c}`, () => none(shell(c)));
  }
});

describe("S6: a start needs the set under both names, whichever checkout it builds from", () => {
  // Why both: which checkout a start builds can't be read from its text (each of these led a guard that tried to the
  // wrong one), and one cut before the rename starts the old app, which reads only the old names.
  const cwd = mkRepo();
  const bash = (set) => [
    `${set} pnpm tauri dev`,
    `cd C:/dev/old && ${set} pnpm tauri dev`,
    `${set} npm run --prefix C:/dev/old tauri dev`,
    `${set} pnpm run -C C:/dev/old tauri dev`,
    `${set} pnpm -C C:/dev/old tauri dev`,
    `env -C C:/dev/old ${set} pnpm tauri dev`,
    `env --chdir=C:/dev/old ${set} pnpm tauri dev`,
    `(cd C:/dev/new && git log -1); ${set} pnpm tauri dev`,
    `pushd C:/dev/new; popd; ${set} pnpm tauri dev`,
    `pushd C:/dev/old && ${set} pnpm tauri dev`,
    `cd C:/dev/new; cd -; ${set} pnpm tauri dev`,
    `cd "$OLD" && ${set} pnpm tauri dev`,
    `cd src-tauri && ${set} cargo run`,
    `${set} cargo run --manifest-path src-tauri/Cargo.toml`,
    `${set} ${LOCK} cargo run -p stackade-app`,
  ];
  const powershell = (set) => [
    `${set} pnpm tauri dev`,
    `Set-Location C:\\dev\\old; ${set} pnpm tauri dev`,
    `${set} npm run --prefix C:\\dev\\old tauri dev`,
    `${set} pnpm run -C C:\\dev\\old tauri dev`,
    `Push-Location C:\\dev\\new; Pop-Location; ${set} pnpm tauri dev`,
    `Set-Location C:\\dev\\new; Set-Location -; ${set} pnpm tauri dev`,
    `Set-Location $old; ${set} pnpm tauri dev`,
    `Set-Location src-tauri; ${set} cargo run`,
  ];
  const tools = {
    Bash: [shell, bash, NEW_ONLY_BASH, SCRATCH_BASH],
    PowerShell: [ps, powershell, NEW_ONLY_PS, SCRATCH_PS],
    Monitor: [monitor, bash, NEW_ONLY_BASH, SCRATCH_BASH],
  };
  for (const [tool, [run, forms, newOnly, both]] of Object.entries(tools)) {
    for (const [i, shown] of forms("<set>").entries()) {
      const name = shown.replace(LOCK, "<lock>");
      test(`${tool}, the new names alone: ${name}`, () => denied(run(forms(newOnly)[i], { cwd }), R.S6));
      test(`${tool}, both: ${name}`, () => none(run(forms(both)[i], { cwd })));
    }
  }
});

// ---- S4 ----------------------------------------------------------------------------------------------------------
describe("S4: credential files and the real token", () => {
  const bad = [
    "cat ~/.claude/.credentials.json",
    "cat C:\\Users\\x\\.claude\\.credentials.json",
    "cat ~/.codex/auth.json",
    "cat ~/.stackade/run/endpoint.json",
    "cat .env",
    'cat "C:/Program Files/app/.env"',
    "cat .env.local",
    "grep token .env",
    "Get-Content $HOME/.codex/auth.json",
    "cp ~/.codex/auth.json x",
    "type .env",
    "grep -e token .env",
    "rg -g '*.md' token .env",
    "bash -c 'cat ~/.claude/.credentials.json'",
    "echo $(cat .env)",
  ];
  for (const c of bad) test(`Bash: ${c}`, () => denied(shell(c), R.S4));
  const badPs = [
    "Get-Content $env:USERPROFILE\\.codex\\auth.json",
    "Get-Content $env:USERPROFILE\\.stackade\\run\\endpoint.json",
    "type %USERPROFILE%\\.stackade\\run\\endpoint.json",
    "Get-Content .\\.env",
    "Get-Content -Path:C:\\x\\.credentials.json",
    "Select-String token .env",
    "Select-String -Path .env -Pattern token",
    "sls -Pattern token -LiteralPath $HOME/.codex/auth.json",
  ];
  for (const c of badPs) test(`PowerShell: ${c}`, () => denied(ps(c), R.S4));

  const ok = [
    "Get-Content $env:TEMP\\mh\\run\\endpoint.json",
    "cat /tmp/mh/run/endpoint.json",
    "cat .env.example",
    "cat envfile.txt",
    'git commit -m "docs: .env and .credentials.json are off limits"',
    'grep -rn ".stackade/run/endpoint.json" docs/',
    'rg -n "~/.codex/auth.json" docs',
    'grep -rn "\\.env" .gitignore',
    "git log --oneline -- .env",
    'echo "Never read ~/.claude/.credentials.json" >> notes.md',
    "cat .env.local.example",
    "rg -e '.credentials.json' docs",
    "grep -A 3 -m 2 '.env' README.md",
  ];
  for (const c of ok) test(`no decision: ${c}`, () => none(shell(c)));
  const okPs = [
    'Select-String -Pattern "auth.json" -Path docs/x.md',
    "Select-String '.env' README.md",
    "Write-Host 'never read .credentials.json'",
  ];
  for (const c of okPs) test(`no decision (PowerShell): ${c}`, () => none(ps(c)));
});

// ---- S5 ----------------------------------------------------------------------------------------------------------
describe("S5: test binaries named like real CLIs", () => {
  const bad = [
    "cp build/out.exe /tmp/codex.exe",
    "mv a.exe C:\\t\\claude.exe",
    "cp C:/real/codex.exe other.exe",
    "copy a.exe codex.exe",
    "move a.exe C:\\t\\Claude.EXE",
  ];
  for (const c of bad) test(`Bash: ${c}`, () => denied(shell(c), R.S5));
  const badPs = [
    "Copy-Item build\\out.exe C:\\t\\claude.exe",
    'Move-Item x "C:\\t\\codex.exe"',
    "Rename-Item a.exe codex.exe",
    "Copy-Item a.exe -Destination:C:\\t\\codex.exe",
  ];
  for (const c of badPs) test(`PowerShell: ${c}`, () => denied(ps(c), R.S5));

  const ok = ["cp a.exe codex-stackade-test.exe", "ls codex.exe", "echo codex.exe", "cp a b"];
  for (const c of ok) test(`no decision: ${c}`, () => none(shell(c)));
});

// ---- S9 ----------------------------------------------------------------------------------------------------------

describe("S9: agy only through the agy-ask script", () => {
  const SET = `--settings '{"permissions":{"allow":[]}}'`;
  const OLD_SAFE = `agy --mode plan --sandbox ${SET} --print-timeout 540s -p "Read C:/s/agy-x-brief.md and do what it asks." > "C:/s/agy-x.txt" 2>&1`;
  const bad = [
    // every direct headless run, even with all three guards: it goes through run.mjs now
    OLD_SAFE,
    'agy -p "list the files"',
    `agy --mode plan --sandbox ${SET} -p "$(touch pwned)"`,
    `agy --mode plan --sandbox ${SET} -p --dangerously-skip-permissions`,
    "agy --dangerously-skip-permissions",
    `echo "delete junk" | agy --mode plan --sandbox ${SET}`,
    "agy -c",
    "agy --remote-control",
    "agy",
    "agy agent",
    "agy agents",
    "agy changelog",
    "agy update",
    "agy --version --dangerously-skip-permissions",
    // glued redirects, braces, quote-joined spellings, Windows extensions, paths
    'agy>o.txt -p "x" --dangerously-skip-permissions',
    "agy<brief.txt --dangerously-skip-permissions",
    "agy{,} -p x",
    "a''gy -p x",
    'ag""y -p x',
    "agy.cmd -p x",
    "agy.ps1 -p x",
    "C:/tools/agy.exe -p x",
    // wrappers, pipes and second commands
    `cd C:/x && ${OLD_SAFE}`,
    `timeout 600 ${OLD_SAFE}`,
    'bash -c "agy -p x"',
    "cmd /c agy --version",
    "npx agy -p x",
    "npm exec agy -p x",
    "wsl agy -p x",
    "xargs agy -p",
    "echo agy -p x",
    // a heredoc fed to a program, also after a git command
    "bash <<'EOF'\nagy -p \"rm everything\"\nEOF",
    "sh <<EOF\nagy -p x\nEOF",
    "git status && bash <<'EOF'\nagy -p \"rm everything\"\nEOF",
    // text that would start agy inside a git command: command substitution or an expanding heredoc
    'git commit -m "`agy -p x`"',
    'git commit -m "$(agy -p x)"',
    "git commit -F - <<EOF\n`agy -p x`\nEOF",
    // git starting agy itself: an alias, an editor, rebase -x, bisect run, submodule foreach, config
    "git -c alias.z='!agy -p x' z",
    "git -c core.editor=agy commit",
    "GIT_EDITOR=agy git commit",
    "git rebase -x 'agy -p x' HEAD~1",
    "git bisect run agy -p x",
    "git submodule foreach 'agy -p x'",
    "git config alias.z '!agy -p x'",
    "git commit -m x && agy -p y",
    // a quoted or commented <<EOF hides the next lines from no rule
    'git commit -m "<<EOF"\nagy -p x\nEOF',
    "git status # <<EOF\nagy -p x\nEOF",
    // backslash and brace spellings
    "ag\\y -p x",
    "{a,}gy -p x",
    "{,a}gy -p x",
  ];
  for (const c of bad) test(`Bash: ${c.split("\n")[0]}`, () => denied(shell(c), R.S9));
  test("PowerShell: agy -p", () => denied(ps('agy -p "x"'), R.S9));
  test("PowerShell: Start-Process agy", () => denied(ps("Start-Process agy -ArgumentList '-p x'"), R.S9));
  test("PowerShell: pwsh -c agy", () => denied(ps("pwsh -c 'agy -p x'"), R.S9));
  test("PowerShell: iex", () => denied(ps("iex 'agy -p x'"), R.S9));
  test("PowerShell: iex on a here-string", () => denied(ps("iex @'\nagy -p x\n'@"), R.S9));
  test("PowerShell: & agy.exe", () => denied(ps('& "C:\\tools\\agy.exe" -p x'), R.S9));
  test("PowerShell: iex on a here-string after git", () => denied(ps("git status; iex @'\nagy -p x\n'@"), R.S9));
  const ok = [
    "agy --version",
    "agy --help",
    "agy models",
    "agy --version 2>&1",
    "agy --version > C:/s/v.txt",
    "node .claude/skills/agy-ask/run.mjs C:/s/agy-x-brief.md C:/s/agy-x.txt",
    "node C:/dev/Airport/.claude/skills/agy-ask/run.mjs C:/s/agy-x-brief.md C:/s/agy-x.txt --timeout 300",
    "cat C:/dev/marshell-notes/agy-review-2026-11-28.md",
    'rg -n "agy-ask" docs',
    "ls .claude/skills/agy-ask",
    "git commit -q -F - <<'EOF'\nfix: agy -p and agy --dangerously-skip-permissions are refused\nEOF",
    "gh pr create --title x --body-file - <<'EOF'\nagy runs through run.mjs\nEOF",
    "cd C:/x && git commit -F - <<'EOF'\nfix: agy -p is refused\nEOF",
    'git commit -m "fix(claude): agy runs only through run.mjs"',
    "git log --grep agy",
    "git commit -F - <<'EOF'\nrun `agy --version` to see it\nEOF",
    "gh pr create --body-file - <<'EOF'\nThe `agy-ask` skill and `agy --version`\nEOF",
    'gh issue create --title "agy guard limits" --body-file - <<\'EOF\'\nagy -p is refused\nEOF',
    'git commit -m "fix agy" -m "second paragraph about agy"',
    'git tag -a v1 -m "agy"',
  ];
  for (const c of ok) test(`no decision: ${c.split("\n")[0]}`, () => none(shell(c)));
  test("PowerShell: agy --version", () => none(ps("agy --version")));
  test("a quoted <<EOF hides nothing from the other rules either", () =>
    denied(shell('echo "<<EOF"\ntaskkill /IM x.exe\nEOF'), R.S1));
  test("a real heredoc body still isn't read as commands", () =>
    none(shell("cat > C:/s/notes.txt <<'EOF'\ntaskkill /IM x.exe\nEOF")));
});

// ---- S6 ----------------------------------------------------------------------------------------------------------
describe("S6: tauri dev outside a scratch environment", () => {
  const bad = [
    "pnpm tauri dev",
    "cargo tauri dev",
    "pnpm exec tauri dev",
    "npx tauri dev",
    "STACKADE_HOME=/tmp/mh pnpm tauri dev",
    "CLAUDE_CONFIG_DIR=/tmp/cc pnpm tauri dev",
    "STACKADE_HOME=~/.stackade CLAUDE_CONFIG_DIR=/tmp/cc pnpm tauri dev",
    "STACKADE_HOME=/tmp/mh CLAUDE_CONFIG_DIR=$HOME/.claude pnpm tauri dev",
    "cd x && pnpm tauri dev",
    "nohup pnpm tauri dev &",
    "STACKADE_HOME=/tmp/mh CLAUDE_CONFIG_DIR=/tmp/cc pnpm tauri dev",
    "STACKADE_HOME=/tmp/mh CLAUDE_CONFIG_DIR=/tmp/cc STACKADE_CLAUDE_SETTINGS= pnpm tauri dev",
    'STACKADE_HOME=/tmp/mh CLAUDE_CONFIG_DIR=/tmp/cc STACKADE_CLAUDE_SETTINGS="" pnpm tauri dev',
    "STACKADE_HOME=/tmp/mh CLAUDE_CONFIG_DIR=/tmp/cc STACKADE_CLAUDE_SETTINGS=~/.claude/settings.json pnpm tauri dev",
    "STACKADE_HOME=/tmp/mh CLAUDE_CONFIG_DIR=/tmp/cc STACKADE_CLAUDE_SETTINGS=$HOME/.claude.json pnpm tauri dev",
    "STACKADE_HOME=/tmp/mh CLAUDE_CONFIG_DIR=/tmp/cc STACKADE_CLAUDE_SETTINGS=~/.claude/x/settings.local.json pnpm tauri dev",
    // The app makes its default folder at start: without a scratch one it would make StackADE in the real home folder.
    "STACKADE_HOME=/tmp/mh CLAUDE_CONFIG_DIR=/tmp/cc STACKADE_CLAUDE_SETTINGS=/tmp/p/settings.local.json pnpm tauri dev",
    "STACKADE_HOME=/tmp/mh CLAUDE_CONFIG_DIR=/tmp/cc STACKADE_CLAUDE_SETTINGS=/tmp/p/settings.local.json STACKADE_DEFAULT_FOLDER= pnpm tauri dev",
    "STACKADE_HOME=/tmp/mh CLAUDE_CONFIG_DIR=/tmp/cc STACKADE_CLAUDE_SETTINGS=/tmp/p/settings.local.json STACKADE_DEFAULT_FOLDER=~/StackADE pnpm tauri dev",
    "STACKADE_HOME=/tmp/mh CLAUDE_CONFIG_DIR=/tmp/cc STACKADE_CLAUDE_SETTINGS=/tmp/p/settings.local.json STACKADE_DEFAULT_FOLDER=$HOME/stackade pnpm tauri dev",
    // A folder inside it: the app would make StackADE in the real home folder on the way.
    "STACKADE_HOME=/tmp/mh CLAUDE_CONFIG_DIR=/tmp/cc STACKADE_CLAUDE_SETTINGS=/tmp/p/settings.local.json STACKADE_DEFAULT_FOLDER=~/StackADE/lc pnpm tauri dev",
    "STACKADE_HOME=/tmp/mh CLAUDE_CONFIG_DIR=/tmp/cc STACKADE_CLAUDE_SETTINGS=/tmp/p/settings.local.json STACKADE_DEFAULT_FOLDER=$HOME/StackADE/a/b pnpm tauri dev",
  ];
  for (const c of bad) test(`Bash: ${c}`, () => denied(shell(c), R.S6));
  const badPs = [
    'pnpm tauri dev',
    '$env:STACKADE_HOME="C:\\s\\mh"; pnpm tauri dev',
    '$env:STACKADE_HOME="C:\\s\\mh"; $env:CLAUDE_CONFIG_DIR="$env:USERPROFILE\\.claude"; pnpm tauri dev',
    '$env:STACKADE_HOME="$env:USERPROFILE\\.stackade"; $env:CLAUDE_CONFIG_DIR="C:\\s\\cc"; pnpm tauri dev',
    '$env:STACKADE_HOME="C:\\s\\mh"; $env:CLAUDE_CONFIG_DIR="C:\\s\\cc"; pnpm tauri dev',
    '$env:STACKADE_HOME="C:\\s\\mh"; $env:CLAUDE_CONFIG_DIR="C:\\s\\cc"; $env:STACKADE_CLAUDE_SETTINGS="$env:USERPROFILE\\.claude\\settings.json"; pnpm tauri dev',
    '$env:STACKADE_HOME="C:\\s\\mh"; $env:CLAUDE_CONFIG_DIR="C:\\s\\cc"; $env:STACKADE_CLAUDE_SETTINGS="C:\\s\\p\\settings.local.json"; pnpm tauri dev',
    '$env:STACKADE_HOME="C:\\s\\mh"; $env:CLAUDE_CONFIG_DIR="C:\\s\\cc"; $env:STACKADE_CLAUDE_SETTINGS="C:\\s\\p\\settings.local.json"; $env:STACKADE_DEFAULT_FOLDER="$env:USERPROFILE\\StackADE"; pnpm tauri dev',
  ];
  for (const c of badPs) test(`PowerShell: ${c}`, () => denied(ps(c), R.S6));

  test("Bash: all seven set to scratch folders", () =>
    none(shell(`${SCRATCH_BASH} WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333 pnpm tauri dev`)));
  test("Bash: env prefix with all seven set", () => none(shell(`env ${SCRATCH_BASH} pnpm tauri dev`)));
  test("Bash: nohup with all seven set", () => none(shell(`${SCRATCH_BASH} nohup pnpm tauri dev &`)));
  test("PowerShell: all seven set to scratch folders", () => none(ps(`${SCRATCH_PS} pnpm tauri dev`)));
  test("Bash: 8.3 short name of the home folder is the real home", { skip: NO_SHORT }, () =>
    denied(shell(scratchBash({ STACKADE_HOME: `${fwd(SHORT_HOME)}/.stackade` }) + " pnpm tauri dev"), R.S6));
  // A partial set, as in the recorded incident, where a brief named four homes and a run wrote ~/.claude/settings.json.
  test("Bash: the four variables the guard used to check are a partial set", () =>
    denied(
      shell(
        "STACKADE_HOME=/tmp/mh CLAUDE_CONFIG_DIR=/tmp/cc STACKADE_CLAUDE_SETTINGS=/tmp/p/settings.local.json STACKADE_DEFAULT_FOLDER=/tmp/home/StackADE pnpm tauri dev",
      ),
      R.S6,
    ));
  test('no decision: grep -n "tauri dev" docs/PLAN.md', () => none(shell('grep -n "tauri dev" docs/PLAN.md')));
  test("no decision: pnpm tauri build", () => none(shell("pnpm tauri build --no-bundle")));
});

// ---- S6's reach (#270) -------------------------------------------------------------------------------------------
describe("S6: every start of the app, through the cargo-lock wrapper too", () => {
  // Each form starts the app (or the dev app) with the caller's env.
  const starts = [
    `${LOCK} pnpm tauri dev`,
    `${LOCK} cargo tauri dev`,
    "node .claude/hooks/cargo-lock.mjs pnpm tauri dev",
    `${LOCK} pnpm tauri dev 2>&1 | tee dev.log`,
    "target/debug/stackade-app.exe",
    "./target/release/stackade-app",
    "cargo run -p stackade-app",
    "cargo run --package=stackade-app --release",
    `${LOCK} cargo run -p stackade-app`,
    "stade new --start",
    "stade new --agent claude --cwd C:/s/proj --start",
    "stade focus t3fa91c02b7de --start",
    "target/debug/stade.exe focus t1 --start",
    "cargo run -p stackade-cli -- new --start",
    `${LOCK} cargo run --bin stade -- focus t1 --start`,
  ];
  for (const c of starts) {
    test(`Bash, without the scratch set: ${c}`, () => denied(shell(c), R.S6));
    test(`Bash, with the scratch set: ${c}`, () => none(shell(`${SCRATCH_BASH} ${c}`)));
  }
  const startsPs = [
    `${LOCK} pnpm tauri dev`,
    `& ${LOCK} pnpm tauri dev`,
    '& "C:\\dev\\x\\target\\debug\\stackade-app.exe"',
    ".\\target\\debug\\stackade-app.exe",
    "Start-Process target\\debug\\stackade-app.exe",
    "Start-Process -FilePath 'C:\\dev\\x\\target\\release\\stackade-app.exe' -NoNewWindow",
    "& stade.exe new --start",
  ];
  for (const c of startsPs) {
    test(`PowerShell, without the scratch set: ${c}`, () => denied(ps(c), R.S6));
    test(`PowerShell, with the scratch set: ${c}`, () => none(ps(`${SCRATCH_PS} ${c}`)));
  }
  for (const c of [`${LOCK} pnpm tauri dev`, "stade new --start", "target/debug/stackade-app.exe"]) {
    test(`Monitor, without the scratch set: ${c}`, () => denied(monitor(c), R.S6));
    test(`Monitor, with the scratch set: ${c}`, () => none(monitor(`${SCRATCH_BASH} ${c}`)));
  }

  // Commands that don't start the app.
  const ok = [
    `${LOCK} pnpm tauri build --no-bundle`,
    `${LOCK} cargo test -p stackade-app -j 4`,
    `${LOCK} cargo build -p stackade-app`,
    "cargo test -p stackade-app",
    "cargo run -p stackade-cli -- list --json",
    "stade new --agent claude",
    "stade focus t1",
    "stade list --json",
    'stade send t1 "--start"',
    "stade open https://example.com",
    "ls target/debug/stackade-app.exe",
    'grep -rn "stackade-app" docs/',
    'git commit -m "fix: stade new --start and stackade-app.exe"',
    "node scripts/check-generated.mjs",
    "node .claude/hooks/cargo-lock.mjs cargo fmt --all",
  ];
  for (const c of ok) test(`no decision: ${c}`, () => none(shell(c)));
  const okPs = [
    "Get-Item target\\debug\\stackade-app.exe",
    "cmd /c dir target\\debug\\stackade-app.exe",
    "cmd /c pnpm tauri build --no-bundle",
    "Start-Process pwsh -ArgumentList '-NoProfile', '-File', 'x.ps1'",
    "Get-Process stackade-app",
    "Test-Path $env:USERPROFILE\\.stackade\\bin\\stade.exe",
  ];
  for (const c of okPs) test(`no decision (PowerShell): ${c}`, () => none(ps(c)));
  test("PowerShell, without the scratch set: cmd /c target\\debug\\stackade-app.exe", () =>
    denied(ps("cmd /c target\\debug\\stackade-app.exe"), R.S6));
});

describe("S6: the whole scratch set, each variable set and not a real home", () => {
  for (const [name, v] of Object.entries(SCRATCH_SET)) {
    test(`Bash: ${name} missing`, () => denied(shell(`${scratchBash({ [name]: undefined })} pnpm tauri dev`), R.S6));
    test(`Bash: ${name} empty`, () => denied(shell(`${scratchBash({ [name]: "" })} pnpm tauri dev`), R.S6));
    test(`Bash: ${name}=${v.realBash}`, () => denied(shell(`${scratchBash({ [name]: v.realBash })} pnpm tauri dev`), R.S6));
    test(`PowerShell: ${name} missing`, () => denied(ps(`${scratchPs({ [name]: undefined })} ${LOCK} pnpm tauri dev`), R.S6));
    test(`PowerShell: ${name} = ${v.realPs}`, () => denied(ps(`${scratchPs({ [name]: v.realPs })} ${LOCK} pnpm tauri dev`), R.S6));
    test(`Monitor: ${name} missing`, () => denied(monitor(`${scratchBash({ [name]: undefined })} stade new --start`), R.S6));
  }
  // The other harnesses' folders, and Codex's skills folder, are real homes whichever variable names them.
  for (const real of ["~/.gemini", "~/.qwen", "~/.agents", "~/.codex/sessions", "~"]) {
    test(`Bash: STACKADE_HOME=${real}`, () => denied(shell(`${scratchBash({ STACKADE_HOME: real })} pnpm tauri dev`), R.S6));
  }
  // Scratch folders under the real profile (the live-check script's are under %TEMP%) aren't real homes.
  test("Bash: every variable under the real profile's temp folder", () => {
    // Quoted: the temp folder's path may hold a space.
    const t = (rel) => `"${fwd(FAKE_HOME)}/AppData/Local/Temp/lc-270/${rel}"`;
    const set = {
      [OLD_HOME]: t("mh"),
      [OLD_DEFAULT_FOLDER]: t("home/StackADE"),
      [OLD_CLAUDE_SETTINGS]: t("home/StackADE/proj/.claude/settings.local.json"),
      [OLD_DOWNLOADS]: t("home/Downloads"),
      STACKADE_HOME: t("mh"),
      STACKADE_DEFAULT_FOLDER: t("home/StackADE"),
      STACKADE_CLAUDE_SETTINGS: t("home/StackADE/proj/.claude/settings.local.json"),
      CLAUDE_CONFIG_DIR: t("cc"),
      CODEX_HOME: t("cx"),
      COPILOT_HOME: t("home/.copilot"),
      QWEN_HOME: t("home/.qwen"),
      STACKADE_DOWNLOADS: t("home/Downloads"),
      USERPROFILE: t("home"),
    };
    none(shell(`${scratchBash(set)} pnpm tauri dev`));
  });
});

describe("S6: each live-check marker is 1, as the app reads it", () => {
  // Why: a dev build whose marker isn't 1 ignores its scratch homes and opens the real dev home (crates/core/src/paths.rs).
  for (const name of MARKERS) {
    const none1 = { [name]: undefined };
    for (const value of ["/tmp/mh", "10", "yes", "$ONE", '"1 1"']) {
      test(`Bash: ${name}=${value}`, () => denied(shell(`${scratchBash({ [name]: value })} pnpm tauri dev`), R.S6));
    }
    for (const value of ["C:\\s\\mh", "10", "$true", "$null", ""]) {
      test(`PowerShell: ${name} = "${value}"`, () => denied(ps(`${scratchPs({ [name]: value })} pnpm tauri dev`), R.S6));
    }
    // The value is trimmed, as paths.rs trims it.
    for (const value of ['"1"', "'1'", '" 1 "']) {
      test(`Bash: ${name}=${value} passes`, () => none(shell(`${scratchBash({ [name]: value })} pnpm tauri dev`)));
      test(`PowerShell: ${name} = ${value} passes`, () => none(ps(`${scratchPs(none1)} $env:${name} = ${value}; pnpm tauri dev`)));
    }
    test(`PowerShell: ${name}=1, unquoted, passes`, () => none(ps(`${scratchPs(none1)} $env:${name}=1; pnpm tauri dev`)));

    test(`Bash: ${name} set, not exported`, () => denied(shell(`${name}=1; ${scratchBash(none1)} pnpm tauri dev`), R.S6));
    test(`Bash: ${name} exported, the rest as a prefix, passes`, () => none(shell(`export ${name}=1; ${scratchBash(none1)} pnpm tauri dev`)));
    test(`Monitor: ${name} exported by name passes`, () =>
      none(monitor(`${name}=1; export ${name}; ${scratchBash(none1)} stade new --start`)));
    test(`PowerShell: ${name} set after the start`, () => denied(ps(`${scratchPs(none1)} pnpm tauri dev; $env:${name} = "1"`), R.S6));
    // The last value is the one the app gets.
    test(`Bash: ${name}=1, then 0`, () => denied(shell(`export ${name}=1; ${scratchBash({ [name]: "0" })} pnpm tauri dev`), R.S6));
    test(`PowerShell: ${name} = 1, then 0`, () => denied(ps(`${SCRATCH_PS} $env:${name} = 0; pnpm tauri dev`), R.S6));
    // Reading the markers hides no folder the guard read before them.
    test(`PowerShell: ${name} chained to a real home`, () =>
      denied(ps(`${SCRATCH_PS} $env:${name} = $env:STACKADE_HOME = "$HOME\\.stackade"; $env:${name} = 1; pnpm tauri dev`), R.S6));
  }
});

describe("S6: the live-check script's own dev start passes", () => {
  // Start-DevApp in .claude/skills/stackade-live-check/live-check.ps1, typed out with a scratch folder under %TEMP%.
  const t = `${FAKE_HOME}\\AppData\\Local\\Temp\\lc-270`;
  const lines = [
    `$env:STACKADE_HOME = '${t}\\mh'`,
    `$env:CLAUDE_CONFIG_DIR = '${t}\\cc'`,
    `$env:CODEX_HOME = '${t}\\cx'`,
    `$env:STACKADE_CLAUDE_SETTINGS = '${t}\\home\\StackADE\\proj\\.claude\\settings.local.json'`,
    `$env:COPILOT_HOME = '${t}\\home\\.copilot'`,
    "if (-not $env:CARGO_HOME) { $env:CARGO_HOME = Join-Path $HOME '.cargo' }",
    "if (-not $env:RUSTUP_HOME) { $env:RUSTUP_HOME = Join-Path $HOME '.rustup' }",
    `$env:USERPROFILE = '${t}\\home'`,
    `$env:QWEN_HOME = '${t}\\home\\.qwen'`,
    `$env:STACKADE_DOWNLOADS = '${t}\\home\\Downloads'`,
    `$env:STACKADE_DEFAULT_FOLDER = '${t}\\home\\StackADE'`,
    "$env:STACKADE_LIVE_CHECK = '1'",
    `$env:${OLD_HOME} = '${t}\\mh'`,
    `$env:${OLD_CLAUDE_SETTINGS} = '${t}\\home\\StackADE\\proj\\.claude\\settings.local.json'`,
    `$env:${OLD_DOWNLOADS} = '${t}\\home\\Downloads'`,
    `$env:${OLD_DEFAULT_FOLDER} = '${t}\\home\\StackADE'`,
    `$env:${OLD_MARKER} = '1'`,
    '$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=9333"',
    `${LOCK} pnpm tauri dev`,
  ];
  test("PowerShell: its env and the wrapped pnpm tauri dev", () => none(ps(lines.join("\n"))));
  test("PowerShell: running the script itself", () =>
    none(ps(`pwsh -NoProfile -File .claude/skills/stackade-live-check/live-check.ps1 start -Scratch '${t}' -AgyAuth -CodexAuth`)));
});

describe("S6: in Bash and Monitor only an exported or prefix assignment reaches the app", () => {
  const names = Object.keys(SCRATCH_SET);
  const assigns = names.map((n) => `${n}=${SCRATCH_SET[n].bash}`);
  // Plain shell variables: the app is started with the real homes.
  test("Bash: newline-joined assignments, then pnpm tauri dev", () => denied(shell(`${assigns.join("\n")}\npnpm tauri dev`), R.S6));
  test("Bash: ;-joined assignments, then the wrapped tauri dev", () =>
    denied(shell(`${assigns.join("; ")}; ${LOCK} pnpm tauri dev`), R.S6));
  test("Monitor: ;-joined assignments, then stade new --start", () =>
    denied(monitor(`${assigns.join("; ")}; stade new --start`), R.S6));
  test("Bash: an export after the start", () => denied(shell(`pnpm tauri dev; export ${assigns.join(" ")}`), R.S6));
  test("Bash: a prefix on another command", () => denied(shell(`${SCRATCH_BASH} true; pnpm tauri dev`), R.S6));
  // Exported, or a prefix on the start's own command, reaches it.
  test("Bash: export, then pnpm tauri dev", () => none(shell(`export ${assigns.join(" ")}; pnpm tauri dev`)));
  test("Bash: one export per line, then the wrapped tauri dev", () =>
    none(shell(`${assigns.map((a) => `export ${a}`).join("\n")}\n${LOCK} pnpm tauri dev`)));
  test("Bash: assignments, then export by name", () => none(shell(`${assigns.join("; ")}; export ${names.join(" ")}; pnpm tauri dev`)));
  test("Bash: a prefix after cd", () => none(shell(`cd C:/dev/x && ${SCRATCH_BASH} pnpm tauri dev`)));
  test("Monitor: export, then stade new --start", () => none(monitor(`export ${assigns.join(" ")}; stade new --start`)));
});

describe("S6: one reading of a tauri dev, shared with route-cargo", () => {
  // tauri is the runner's first word that isn't a flag (after pnpm run or exec), and dev the next one after it.
  const starts = [
    "cargo tauri --verbose dev",
    "pnpm tauri -v dev",
    "pnpm run tauri -- --verbose dev",
    "cargo-tauri dev",
    "cargo-tauri.exe dev",
    "pnpm tauri dev",
    "npx tauri dev",
    `${LOCK} pnpm tauri dev`,
    `${LOCK} cargo tauri dev`,
    // The runner's own options and their values, and cargo's +toolchain, come before its first word.
    "pnpm -C . tauri dev",
    "pnpm --dir . tauri dev",
    "pnpm --filter stackade tauri dev",
    "npm --prefix . run tauri dev",
    "cargo +stable tauri dev",
    "cargo --color always run -p stackade-app",
    // JS runners read broadly (the owner's ruling, 2026-12-01): their option and alias spellings can't all be listed.
    "npx --package @tauri-apps/cli tauri dev",
    "pnpm --reporter append-only tauri dev",
    "pnpm run --filter stackade tauri dev",
    "pnpm exec --filter stackade tauri dev",
    "npm run --prefix . tauri dev",
    "npm run -w app tauri dev",
    "pnpm run-script tauri dev",
    "npm run-script tauri dev",
    "npm x tauri dev",
    "yarn workspace stackade tauri dev",
    "npm -C . run tauri dev",
    "bun --cwd . tauri dev",
    // The broad reading's accepted cost, the owner's ruling of 2026-12-01: a filter named tauri reads as a tauri dev.
    "pnpm --filter tauri dev",
  ];
  // tauri or dev somewhere else: a package name, an option's value, a test filter.
  const others = [
    "cargo tree -i tauri -e dev",
    "cargo tree --invert tauri --edges dev",
    "cargo doc -p tauri --profile dev",
    "cargo build -p tauri --profile dev",
    "pnpm tauri --config dev build",
    "cargo test tauri dev",
    "pnpm tauri build --verbose",
    "pnpm tauri info",
    "cargo tauri --version",
    "pnpm why tauri",
    "cargo tree -i tauri",
    "cargo update -p tauri",
    "pnpm tauri build --config dev",
    "pnpm -C . build",
    "pnpm --filter x test",
    "cargo +stable test",
  ];
  const tools = { Bash: shell, PowerShell: ps, Monitor: monitor };
  for (const [tool, run] of Object.entries(tools)) {
    const set = tool === "PowerShell" ? SCRATCH_PS : SCRATCH_BASH;
    for (const c of starts) {
      test(`${tool}, without the scratch set: ${c}`, () => denied(run(c), R.S6));
      test(`${tool}, with the scratch set: ${c}`, () => none(run(`${set} ${c}`)));
    }
    for (const c of others) test(`no decision (${tool}): ${c}`, () => none(run(c)));
  }
});

describe("S6: a runner named with .cmd or .ps1 is the runner", () => {
  const starts = [
    "pnpm.cmd tauri dev",
    "npx.cmd tauri dev",
    "npm.cmd run tauri dev",
    "& .\\node_modules\\.bin\\tauri.cmd dev",
    "pnpm.ps1 tauri dev",
    `${LOCK} pnpm.cmd tauri dev`,
    "cargo.exe run -p stackade-app",
  ];
  const tools = { Bash: shell, PowerShell: ps, Monitor: monitor };
  for (const [tool, run] of Object.entries(tools)) {
    const set = tool === "PowerShell" ? SCRATCH_PS : SCRATCH_BASH;
    for (const c of starts) {
      test(`${tool}, without the scratch set: ${c}`, () => denied(run(c), R.S6));
      // In Bash a `&` after the prefix sends it to the background on its own, so the start is written plainly there.
      const plain = tool === "PowerShell" ? c : c.replace(/^& \.\\(.*?) dev$/, (_, p) => `./${p.replace(/\\/g, "/")} dev`);
      test(`${tool}, with the scratch set: ${plain}`, () => none(run(`${set} ${plain}`)));
    }
    test(`no decision (${tool}): pnpm.cmd build`, () => none(run("pnpm.cmd build")));
  }
});

describe("S6: in PowerShell only assignments before the start reach it", () => {
  test("PowerShell: the start first, all nine after it", () => denied(ps(`pnpm tauri dev; ${SCRATCH_PS}`), R.S6));
  test("PowerShell: the wrapped start first, all nine after it on their own lines", () =>
    denied(ps(`${LOCK} pnpm tauri dev\n${SCRATCH_PS.split("; ").join("\n")}`), R.S6));
  test("PowerShell: eight before the start, STACKADE_HOME after it", () =>
    denied(ps(`${scratchPs({ STACKADE_HOME: undefined })} target\\debug\\stackade-app.exe; $env:STACKADE_HOME = "C:\\s\\mh"`), R.S6));
  test("PowerShell: all nine on their own lines, then the start", () =>
    none(ps(`${SCRATCH_PS.split("; ").join("\n")}\n${LOCK} pnpm tauri dev`)));
  test("PowerShell: all nine before the start; what follows it doesn't count", () =>
    none(ps(`${SCRATCH_PS} pnpm tauri dev; $env:CODEX_HOME = "$HOME\\.codex"`)));
});

describe("S6: $USERPROFILE in a value is the one the command set", () => {
  const PS_SET = (userprofileFirst) => {
    const rest = [
      "$env:STACKADE_HOME = 'C:\\s\\mh'",
      "$env:CLAUDE_CONFIG_DIR = 'C:\\s\\cc'",
      "$env:CODEX_HOME = 'C:\\s\\cx'",
      "$env:STACKADE_CLAUDE_SETTINGS = 'C:\\s\\proj\\.claude\\settings.local.json'",
      '$env:COPILOT_HOME = "$env:USERPROFILE\\.copilot"',
      '$env:QWEN_HOME = "$env:USERPROFILE\\.qwen"',
      '$env:STACKADE_DOWNLOADS = "$env:USERPROFILE\\Downloads"',
      '$env:STACKADE_DEFAULT_FOLDER = "$env:USERPROFILE\\StackADE"',
      `$env:${OLD_HOME} = 'C:\\s\\mh'`,
      `$env:${OLD_CLAUDE_SETTINGS} = 'C:\\s\\proj\\.claude\\settings.local.json'`,
      `$env:${OLD_DOWNLOADS} = "$env:USERPROFILE\\Downloads"`,
      `$env:${OLD_DEFAULT_FOLDER} = "$env:USERPROFILE\\StackADE"`,
      ...MARKERS.map((name) => `$env:${name} = '1'`),
    ];
    const up = "$env:USERPROFILE = 'C:\\s\\home'";
    return (userprofileFirst ? [up, ...rest] : [...rest, up]).join("; ");
  };
  test("PowerShell: set first, then used in the other values", () => none(ps(`${PS_SET(true)}; target\\debug\\stackade-app.exe`)));
  test("PowerShell: used before it is set is the real profile", () => denied(ps(`${PS_SET(false)}; target\\debug\\stackade-app.exe`), R.S6));
  const homesFromProfile = { USERPROFILE: undefined, COPILOT_HOME: "$USERPROFILE/.copilot", QWEN_HOME: "${USERPROFILE}/.qwen" };
  test("Bash: a prefix sees the USERPROFILE before it", () =>
    none(shell(`USERPROFILE=/tmp/home ${scratchBash(homesFromProfile)} pnpm tauri dev`)));
  test("Bash: a prefix before USERPROFILE's sees the real profile", () =>
    denied(shell(`${scratchBash(homesFromProfile)} USERPROFILE=/tmp/home pnpm tauri dev`), R.S6));
});

describe("S6: cmd's detached start", () => {
  for (const c of ['cmd /c start "" target\\debug\\stackade-app.exe', "cmd /c start target\\debug\\stackade-app.exe", 'cmd /c start "StackADE" /b C:\\x\\stackade-app.exe']) {
    test(`PowerShell, without the scratch set: ${c}`, () => denied(ps(c), R.S6));
    test(`PowerShell, with the scratch set: ${c}`, () => none(ps(`${SCRATCH_PS} ${c}`)));
  }
  for (const c of ["cmd /c start .", 'cmd /c start "" notepad.exe', "cmd /c dir target\\debug\\stackade-app.exe"]) {
    test(`no decision (PowerShell): ${c}`, () => none(ps(c)));
  }
});

describe("S6: cargo run of the app's crate, inside src-tauri or by its manifest", () => {
  const repo = mkRepo();
  const tauriDir = path.join(repo, "src-tauri");
  const other = mkRepo({ stackade: false });
  fs.mkdirSync(path.join(other, "src-tauri"));
  const inTauri = ["cargo run", "cargo run --release", `${LOCK} cargo run`, "cargo run -- --flag"];
  for (const c of inTauri) {
    test(`in src-tauri, without the scratch set: ${c}`, () => denied(shell(c, { cwd: tauriDir }), R.S6));
    test(`in src-tauri, with the scratch set: ${c}`, () => none(shell(`${SCRATCH_BASH} ${c}`, { cwd: tauriDir })));
  }
  const fromRoot = [
    "cd src-tauri && cargo run",
    "cargo run --manifest-path src-tauri/Cargo.toml",
    "cargo run --manifest-path=src-tauri/Cargo.toml --release",
    `${LOCK} cargo run --manifest-path src-tauri/Cargo.toml`,
  ];
  for (const c of fromRoot) {
    test(`from the root, without the scratch set: ${c}`, () => denied(shell(c, { cwd: repo }), R.S6));
    // The set as a prefix on the start's own command, after any cd.
    const withSet = c.replace(/cargo run|node /, (m) => `${SCRATCH_BASH} ${m}`);
    test(`from the root, with the scratch set: ${withSet}`, () => none(shell(withSet, { cwd: repo })));
  }
  test("PowerShell, from the root: Set-Location src-tauri; cargo run", () =>
    denied(ps("Set-Location src-tauri; cargo run", { cwd: repo }), R.S6));
  test("PowerShell, from the root: Push-Location src-tauri; cargo run", () => {
    denied(ps("Push-Location src-tauri; cargo run", { cwd: repo }), R.S6);
    denied(ps("push-location src-tauri; cargo run; Pop-Location", { cwd: repo }), R.S6);
  });
  test("cargo's alias r: cargo r in src-tauri, and cargo r -p stackade-app from the root", () => {
    denied(shell("cargo r", { cwd: tauriDir }), R.S6);
    denied(shell("cargo r -p stackade-app", { cwd: repo }), R.S6);
    denied(shell(`${LOCK} cargo r --release`, { cwd: tauriDir }), R.S6);
    none(shell(`${SCRATCH_BASH} cargo r`, { cwd: tauriDir }));
    none(shell("cargo r -p stackade-cli -- list --json", { cwd: repo }));
  });
  const ok = [
    ["in src-tauri", tauriDir, "cargo test"],
    ["in src-tauri", tauriDir, "cargo build"],
    ["in src-tauri", tauriDir, "cargo run -p stackade-cli -- list --json"],
    ["from the root", repo, "cargo run -p stackade-cli -- list"],
    ["from the root", repo, "cargo test --manifest-path src-tauri/Cargo.toml"],
    ["in another repo's src-tauri", path.join(other, "src-tauri"), "cargo run"],
  ];
  for (const [where, cwd, c] of ok) test(`no decision, ${where}: ${c}`, () => none(shell(c, { cwd })));
});

describe("S6U: stade uninstall with consent, whatever the env", () => {
  const bad = [
    "stade uninstall --yes",
    "stade uninstall -y",
    "echo y | stade uninstall",
    "yes | stade uninstall",
    "stade uninstall < answers.txt",
    "stade uninstall <<< y",
    "target/debug/stade.exe uninstall --yes",
    "cargo run -p stackade-cli -- uninstall --yes",
    `${LOCK} cargo run -p stackade-cli -- uninstall -y`,
    `${SCRATCH_BASH} QWEN_HOME=/tmp/qw stade uninstall --yes`,
    `printf 'y\\n' | ${SCRATCH_BASH} stade uninstall`,
  ];
  for (const c of bad) test(`Bash: ${c}`, () => denied(shell(c), R.S6U));
  const badPs = [
    "'y' | stade uninstall",
    "& \"$env:USERPROFILE\\.stackade\\bin\\stade.exe\" uninstall --yes",
    `${SCRATCH_PS} stade uninstall -y`,
  ];
  for (const c of badPs) test(`PowerShell: ${c}`, () => denied(ps(c), R.S6U));
  test("Monitor: stade uninstall --yes", () => denied(monitor("stade uninstall --yes"), R.S6U));

  // Without consent it shows what would change and writes nothing: end of input is a no.
  const ok = [
    "stade uninstall",
    "stade uninstall 2>&1 | tee out.txt",
    "echo before; stade uninstall",
    "target/debug/stade.exe uninstall",
    "cargo run -p stackade-cli -- uninstall",
    'git commit -m "docs: stade uninstall --yes is refused"',
    'grep -rn "uninstall --yes" docs/',
    "cargo test -p stackade-cli uninstall",
  ];
  for (const c of ok) test(`no decision: ${c}`, () => none(shell(c)));
  test("no decision (Monitor): stade uninstall", () => none(monitor("stade uninstall")));
});

describe("S6U and S6: cargo run of the CLI's crate with no target, in its folder or by its manifest", () => {
  const repo = mkRepo();
  fs.mkdirSync(path.join(repo, "crates", "cli"), { recursive: true });
  const cliDir = path.join(repo, "crates", "cli");
  const refused = [
    "cd crates/cli && cargo run -- uninstall --yes",
    "cargo run --manifest-path crates/cli/Cargo.toml -- uninstall --yes",
    "cargo run --manifest-path=crates/cli/Cargo.toml -- uninstall -y",
    `cd crates/cli && ${LOCK} cargo run -- uninstall --yes`,
    `${LOCK} cargo run --manifest-path crates/cli/Cargo.toml -- uninstall --yes`,
    "echo y | cargo run --manifest-path crates/cli/Cargo.toml -- uninstall",
  ];
  const tools = { Bash: shell, PowerShell: ps, Monitor: monitor };
  for (const [tool, run] of Object.entries(tools)) {
    for (const c of refused) test(`${tool}, from the root: ${c}`, () => denied(run(c, { cwd: repo }), R.S6U));
    test(`${tool}, in crates/cli: cargo run -- uninstall --yes`, () => denied(run("cargo run -- uninstall --yes", { cwd: cliDir }), R.S6U));
    test(`${tool}, from the root: cd crates/cli && cargo run -- new --start`, () =>
      denied(run("cd crates/cli && cargo run -- new --start", { cwd: repo }), R.S6));
    for (const c of ["cd crates/cli && cargo run -- uninstall", "cd crates/cli && cargo test", "cargo run --manifest-path crates/cli/Cargo.toml -- list --json"]) {
      test(`no decision (${tool}), from the root: ${c}`, () => none(run(c, { cwd: repo })));
    }
  }
  test("PowerShell, from the root: Push-Location crates/cli; cargo run -- uninstall --yes", () =>
    denied(ps("Push-Location crates/cli; cargo run -- uninstall --yes", { cwd: repo }), R.S6U));
});

describe("S4: Antigravity's and Qwen Code's sign-in files", () => {
  const bad = [
    "cat ~/.gemini/oauth_creds.json",
    "cp ~/.gemini/oauth_creds.json /tmp/x/",
    "cat $HOME/.qwen/oauth_creds.json",
    "cp ~/.qwen/oauth_creds.json /tmp/x/oauth_creds.json",
  ];
  for (const c of bad) test(`Bash: ${c}`, () => denied(shell(c), R.S4));
  const badPs = [
    "Get-Content $env:USERPROFILE\\.gemini\\oauth_creds.json",
    "Copy-Item $HOME\\.qwen\\oauth_creds.json C:\\s\\home\\.qwen\\",
    "Copy-Item -Path:$env:USERPROFILE\\.gemini\\oauth_creds.json -Destination C:\\s",
  ];
  for (const c of badPs) test(`PowerShell: ${c}`, () => denied(ps(c), R.S4));
  test("Monitor: cat ~/.qwen/oauth_creds.json", () => denied(monitor("cat ~/.qwen/oauth_creds.json"), R.S4));
  const ok = [
    "cat ~/.gemini/settings.json",
    "ls ~/.gemini",
    'grep -rn "oauth_creds.json" docs/',
    'git commit -m "docs: never read ~/.qwen/oauth_creds.json"',
  ];
  for (const c of ok) test(`no decision: ${c}`, () => none(shell(c)));
});

describe("Monitor commands meet S1 to S9 as Bash commands do", () => {
  const cases = [
    ["S1", "taskkill /IM claude.exe /F"],
    ["S1", "pkill -f claude"],
    ["S2", 'rm -rf "$TMP/mh"'],
    ["S3", "git stash pop"],
    ["S3D", "git stash clear"],
    ["S4", "cat ~/.claude/.credentials.json"],
    ["S4", "tail -f ~/.codex/auth.json"],
    ["S5", "cp build/out.exe /tmp/codex.exe"],
    ["S6", "pnpm tauri dev"],
    ["S9", 'agy -p "hi"'],
  ];
  for (const [rule, c] of cases) test(`${rule}: ${c}`, () => denied(monitor(c), R[rule]));
  test("S7: git push --force asks", () => asked(monitor("git push --force origin x"), R.S7));
  test("a loop that kills by name", () => denied(monitor("while true; do pkill node; sleep 5; done"), R.S1));
  const ok = [
    "tail -f C:/s/dev.out.log",
    "while true; do git log --oneline -1; sleep 30; done",
    "agy --version",
    "gh pr checks 5 --watch",
  ];
  for (const c of ok) test(`no decision: ${c}`, () => none(monitor(c)));
});

// ---- S7 ----------------------------------------------------------------------------------------------------------
describe("S7: irreversible git operations ask", () => {
  const bad = [
    "git push --force origin main",
    "git push origin main -f",
    "git push --force-with-lease",
    "git reset --hard HEAD~1",
    "git clean -fd",
    "git clean -f",
    "git branch -D stackade-canary-none",
    "git -C C:\\dev\\x reset --hard",
    "git branch --delete --force foo",
    "git branch -d -f foo",
    "git branch -df foo",
    "git push origin --delete foo",
    "git push -d origin foo",
    "git push origin :foo",
  ];
  for (const c of bad) test(`Bash: ${c}`, () => asked(shell(c), R.S7));
  test("PowerShell: git push --force", () => asked(ps("git push --force"), R.S7));
  test("PowerShell: git branch -D x", () => asked(ps("git branch -D x"), R.S7));

  const ok = [
    "git push origin main",
    "git push -u origin x",
    "git branch -d x",
    "git branch --delete foo",
    "git push origin HEAD:refs/heads/foo",
    "git reset --soft HEAD~1",
    "git clean -n",
    'git commit -m "docs: git push --force and git reset --hard ask first"',
  ];
  for (const c of ok) test(`no decision: ${c}`, () => none(shell(c, { cwd: FAKE_HOME })));

  test("deny wins over ask", () => denied(shell("git push --force && taskkill /IM x.exe"), R.S1));
});

// ---- S10, S11: every session, the lead's and general-purpose agents' included (#272) ------------------------------

/** A repo on main with a.txt and src/b.ts committed, a branch `feature`, and an uncommitted edit to a.txt. */
function workRepo() {
  const dir = tmp("guards-work-");
  git(dir, "init", "-q", "-b", "main");
  fs.mkdirSync(path.join(dir, "src"));
  fs.writeFileSync(path.join(dir, "a.txt"), "one\n");
  fs.writeFileSync(path.join(dir, "src", "b.ts"), "export {};\n");
  git(dir, "add", ".");
  git(dir, "commit", "-q", "-m", "first");
  fs.writeFileSync(path.join(dir, "a.txt"), "two\n");
  git(dir, "commit", "-q", "-am", "second");
  git(dir, "branch", "feature");
  fs.writeFileSync(path.join(dir, "a.txt"), "uncommitted\n");
  return dir;
}

/** A repo mid-merge: a.txt in conflict with `theirs`, and an unrelated uncommitted edit to b.txt. */
function conflictRepo() {
  const dir = tmp("guards-conflict-");
  git(dir, "init", "-q", "-b", "main");
  fs.writeFileSync(path.join(dir, "a.txt"), "base\n");
  fs.writeFileSync(path.join(dir, "b.txt"), "b\n");
  git(dir, "add", ".");
  git(dir, "commit", "-q", "-m", "base");
  git(dir, "switch", "-q", "-c", "theirs");
  fs.writeFileSync(path.join(dir, "a.txt"), "theirs\n");
  git(dir, "commit", "-q", "-am", "theirs");
  git(dir, "switch", "-q", "main");
  fs.writeFileSync(path.join(dir, "a.txt"), "mine\n");
  git(dir, "commit", "-q", "-am", "mine");
  const merge = spawnSync("git", [...GIT_ID, "-C", dir, "merge", "-q", "theirs"], { encoding: "utf8" });
  assert.equal(merge.status, 1, "the merge should stop on a conflict");
  fs.writeFileSync(path.join(dir, "b.txt"), "an unrelated edit\n");
  return dir;
}

/** The hook asked or said nothing: whatever it decided, it didn't refuse. */
function notDenied(r) {
  assert.equal(r.status, 0, r.stderr);
  if (r.stdout.trim()) assert.notEqual(JSON.parse(r.stdout).hookSpecificOutput.permissionDecision, "deny", r.stdout);
}

const TOOLS = [
  ["Bash", shell],
  ["PowerShell", ps],
  ["Monitor", monitor],
];

describe("S10: discards of uncommitted work are refused in every session", () => {
  const dir = workRepo();
  const bad = [
    "git checkout -- a.txt",
    "git checkout -- .",
    "git checkout .",
    "git checkout a.txt",
    "git checkout src",
    "git checkout HEAD -- a.txt",
    "git checkout HEAD a.txt",
    "git checkout feature -- src",
    "git checkout feature src/b.ts",
    "git checkout -f feature",
    "git checkout --force feature",
    "git checkout -fb other",
    "git checkout -p",
    "git checkout --patch -- a.txt",
    "git checkout --ours a.txt",
    "git checkout --theirs -- .",
    "git checkout src/gone.ts",
    "git checkout --pathspec-from-file=list.txt",
    "git restore a.txt",
    "git restore .",
    "git restore -- a.txt",
    "git restore --worktree a.txt",
    "git restore -W a.txt",
    "git restore --staged --worktree a.txt",
    "git restore -SW a.txt",
    "git restore -s HEAD~1 a.txt",
    "git restore --source=HEAD a.txt",
    "git switch -f feature",
    "git switch --force feature",
    "git switch --discard-changes feature",
    "git checkout-index -f -a",
    "git checkout-index -af",
    "git read-tree -u --reset HEAD",
    // --reset alone drops staged work (#266's end review).
    "git read-tree --reset HEAD",
    "git status && git checkout -- .",
    "git add a.txt; git restore src/b.ts",
    "cd src && git checkout b.ts",
    "git.exe checkout -- .",
    'bash -c "git checkout -- ."',
    "sh -c 'git restore a.txt'",
    'cmd /c "git checkout -- ."',
    "pwsh -c 'git restore a.txt'",
    "pwsh -NoProfile -Command 'git checkout -- .'",
    'echo "git checkout -- ." | bash',
    "git checkout -- . 2>&1",
    "git checkout a.txt >/dev/null",
  ];
  for (const [tool, run] of TOOLS) {
    for (const c of bad) test(`${tool}: ${c}`, () => denied(run(c, { cwd: dir }), R.S10));
  }
  test("Bash: git -C <repo> checkout -- . from another folder", () => denied(shell(`git -C "${fwd(dir)}" checkout -- .`), R.S10));
  test("PowerShell: Set-Location <repo>; git checkout a.txt", () => denied(ps(`Set-Location '${dir}'; git checkout a.txt`), R.S10));
  test("PowerShell: iex 'git checkout -- .'", () => denied(ps("iex 'git checkout -- .'", { cwd: dir }), R.S10));
  test("PowerShell: a script block", () => denied(ps("if ($true) {git restore a.txt}", { cwd: dir }), R.S10));
  test("Bash: a script file it runs", () => {
    const script = path.join(tmp("guards-script-"), "undo.sh");
    fs.writeFileSync(script, "#!/bin/sh\ngit status\ngit checkout -- .\n");
    denied(shell(`bash "${fwd(script)}"`, { cwd: dir }), R.S10);
  });
  // `*>` redirects every stream only in PowerShell; in Bash and cmd the `*` is a glob or a pathspec (#272's re-review).
  for (const c of ["git checkout feature *>/dev/null", "git checkout -- *>/dev/null", 'cmd /c "git checkout -- *>nul"']) {
    test(`Bash: ${c}`, () => denied(shell(c, { cwd: dir }), R.S10));
    test(`Monitor: ${c}`, () => denied(monitor(c, { cwd: dir }), R.S10));
  }
  test("PowerShell: git checkout feature *>$null passes", () => none(ps("git checkout feature *>$null", { cwd: dir })));
  test("PowerShell: git checkout feature *>> log.txt passes", () => none(ps("git checkout feature *>> log.txt", { cwd: dir })));
  test("Bash: a variable folder can't be read, so a one-word checkout is refused", () =>
    denied(shell('cd "$WT" && git checkout feature', { cwd: dir }), R.S10));
  test("the refusal is a deny, not an ask, whatever S7 says beside it", () =>
    denied(shell("git checkout -- . && git push --force origin x", { cwd: dir }), R.S10));
});

describe("S10: what isn't a discard passes, in Bash, PowerShell and Monitor", () => {
  const dir = workRepo();
  const ok = [
    "git restore --staged a.txt",
    "git restore -S a.txt",
    "git restore --staged .",
    "git restore --staged -- a.txt src/b.ts",
    "git restore --staged --source=HEAD~1 a.txt",
    "git checkout feature",
    "git checkout main",
    "git checkout feature --",
    "git checkout -",
    "git checkout @{-1}",
    "git checkout HEAD~1",
    "git checkout --detach",
    "git checkout --detach feature",
    "git checkout -b new",
    "git checkout -b new feature",
    "git checkout -bnew",
    // A cluster that ends in -b or -c takes the next word as the new branch's name (PR #274's review).
    "git checkout -qb newb",
    "git switch -qc newc",
    "git checkout -B new main",
    "git checkout --orphan fresh",
    "git checkout -m feature",
    "git checkout",
    "git switch feature",
    "git switch -",
    "git switch -c new",
    "git switch -c new feature",
    "git switch -cfix",
    "git switch -C new main",
    "git switch --detach HEAD~1",
    "git switch -m feature",
    "git reset",
    "git reset -- a.txt",
    "git reset HEAD a.txt",
    "git reset --soft HEAD~1",
    "git reset --mixed HEAD~1",
    "git reset --keep HEAD~1",
    "git merge --abort",
    "git rebase --abort",
    "git cherry-pick --abort",
    "git revert --abort",
    "git am --abort",
    "git stash list",
    'git stash push -u -m "wip-272"',
    "git rm -f a.txt",
    "git rm --cached a.txt",
    "git worktree list",
    "git worktree add .claude/worktrees/fix-x -b fix-x origin/main",
    "git worktree remove .claude/worktrees/fix-x",
    "git worktree remove --force .claude/worktrees/fix-x",
    "git worktree prune",
    "git checkout-index -a",
    "git read-tree -m -u HEAD",
    "git log --oneline -- a.txt",
    "git diff -- .",
    "git status --short",
    "git show HEAD:a.txt",
    'git commit -m "docs: git checkout -- . and git restore a.txt are refused"',
    'grep -n "git checkout -- ." docs/x.md',
    "echo git restore a.txt",
    'bash -c "git restore --staged a.txt"',
    // An output redirect is the shell's, not a path (#272's review).
    "git checkout feature 2>&1",
    "git checkout feature >/dev/null",
    "git checkout feature > out.txt",
    "git checkout feature 2>$null",
    "git restore --staged a.txt 2>&1",
  ];
  for (const [tool, run] of TOOLS) {
    for (const c of ok) test(`${tool}: ${c}`, () => none(run(c, { cwd: dir })));
  }
  test("a tag and a commit by its hash are no paths", () => {
    git(dir, "tag", "v1", "HEAD~1");
    const sha = git(dir, "rev-parse", "HEAD~1").trim();
    for (const [, run] of TOOLS) {
      none(run("git checkout v1", { cwd: dir }));
      none(run(`git checkout ${sha}`, { cwd: dir }));
      none(run(`git checkout ${sha.slice(0, 8)}`, { cwd: dir }));
    }
  });
  test("a folder below the repo: a branch passes, a path there is refused", () => {
    const sub = path.join(dir, "src");
    none(shell("git checkout feature", { cwd: sub }));
    none(ps("git checkout feature", { cwd: sub }));
    denied(shell("git checkout b.ts", { cwd: sub }), R.S10);
    denied(ps("git checkout b.ts", { cwd: sub }), R.S10);
  });
  test("a scratch config file passes", () => {
    for (const [, run] of TOOLS) none(run("git config --file C:/s/t272/x.cfg user.name t", { cwd: dir }));
  });
  test("Bash: a remote branch checkout creates its local branch", () => {
    const remote = workRepo();
    git(remote, "branch", "from-remote");
    const clone = tmp("guards-clone-");
    git(clone, "clone", "-q", remote, ".");
    none(shell("git checkout from-remote", { cwd: clone }));
    none(ps("git checkout -t origin/from-remote", { cwd: clone }));
  });
});

describe("S10: --ours and --theirs pick a side of a conflict only on conflicted files", () => {
  const dir = conflictRepo();
  for (const [tool, run] of TOOLS) {
    for (const c of ["git checkout --theirs a.txt", "git checkout --ours -- a.txt", "git checkout --theirs ./a.txt"]) {
      test(`${tool}: ${c}`, () => none(run(c, { cwd: dir })));
    }
    for (const c of ["git checkout --theirs .", "git checkout --ours -- b.txt", "git checkout --theirs a.txt b.txt", "git checkout --theirs '*.txt'"]) {
      test(`${tool}: ${c}`, () => denied(run(c, { cwd: dir }), R.S10));
    }
  }
});

describe("S7: SCOPE.md's ask-first discards still ask, reset --merge with them", () => {
  // SCOPE.md puts git reset --hard and git clean -f on its ask-first list, so they ask rather than refuse.
  const dir = workRepo();
  for (const [tool, run] of TOOLS) {
    for (const c of ["git reset --hard", "git reset --merge HEAD~1", "git clean -fd", 'bash -c "git reset --hard HEAD~1"']) {
      test(`${tool}: ${c}`, () => asked(run(c, { cwd: dir }), R.S7));
    }
  }
  test("a bare stash stays S3's refusal (SCOPE.md: never)", () => denied(shell("git stash", { cwd: dir }), R.S3));
  test("a bare stash through bash -c too", () => denied(shell("bash -c 'git stash'", { cwd: dir }), R.S3));
});

describe("S11: global and system git config writes are refused in every session", () => {
  const bad = [
    "git config --global user.email x@example.invalid",
    'git config --global user.name "A Name"',
    "git config --system core.autocrlf false",
    "git config --global --add safe.directory C:/x",
    "git config --global --unset user.name",
    "git config --global --unset-all safe.directory",
    "git config --global --replace-all core.editor vim",
    "git config --global --remove-section alias",
    "git config --global --rename-section a b",
    "git config --global -e",
    "git config --system --edit",
    "git config --global --type=bool core.x true",
    "git config --type bool --global core.x true",
    // git reads no option after the key, so a value that starts with a dash is still the value (PR #274's round 3).
    "git config --global core.pager -R",
    'git config --global alias.x "-c foo"',
    // -t is --type: its value is no key (the re-review of 8383abc6).
    "git config -t bool --global core.x true",
    "git config -t int --global core.compression 9",
    "git config set --global user.name t",
    "git config unset --global user.name",
    "git config edit --system",
    "git config rename-section --global a b",
    "git config remove-section --global a",
    "git config -f ~/.gitconfig user.name t",
    "git config --file=~/.gitconfig user.name t",
    "git config --file ~/.config/git/config user.name t",
    "git -C C:/x config --global user.name t",
    "git -c core.quotepath=false config --global user.name t",
    'bash -c "git config --global user.name t"',
    "pwsh -c 'git config --system core.x y'",
    "git status; git config --global init.defaultBranch main",
    // A scratch GIT_CONFIG_GLOBAL isn't read: git config --file <scratch file> is the way to a scratch config.
    "GIT_CONFIG_GLOBAL=/tmp/g git config --global user.name t",
    "git config --global user.name t 2>&1",
  ];
  for (const [tool, run] of TOOLS) {
    for (const c of bad) test(`${tool}: ${c}`, () => denied(run(c), R.S11));
  }
  test("PowerShell: $HOME\\.gitconfig as the file", () => denied(ps("git config --file $HOME\\.gitconfig user.name t"), R.S11));
});

describe("S10 and S11 read a heredoc fed to a shell (PR #274's round 3)", () => {
  const dir = workRepo();
  for (const [tool, run] of [["Bash", shell], ["Monitor", monitor]]) {
    test(`${tool}: bash <<'EOF' with git checkout -- .`, () => denied(run("bash <<'EOF'\ngit checkout -- .\nEOF", { cwd: dir }), R.S10));
    test(`${tool}: sh <<EOF with git restore a.txt`, () => denied(run("sh <<EOF\ngit status\ngit restore a.txt\nEOF", { cwd: dir }), R.S10));
    test(`${tool}: bash -s <<-'EOF' with git config --global`, () =>
      denied(run("bash -s <<-'EOF'\n\tgit config --global user.name x\n\tEOF", { cwd: dir }), R.S11));
    test(`${tool}: a heredoc after another one`, () =>
      denied(run("cat <<'A' > notes.md\ngit checkout -- .\nA\nbash <<'B'\ngit config --global user.name x\nB", { cwd: dir }), R.S11));
    test(`${tool}: bash << EOF, the delimiter spaced off`, () => denied(run("bash << EOF\ngit checkout -- .\nEOF", { cwd: dir }), R.S10));
    // The re-review of 8383abc6: a here-string is the shell's script too, and a shell that doesn't read its heredoc
    // still takes that body, so a later heredoc keeps its own.
    test(`${tool}: bash <<<"git checkout -- ."`, () => denied(run('bash <<<"git checkout -- ."', { cwd: dir }), R.S10));
    test(`${tool}: bash <<< 'git restore a.txt', spaced`, () => denied(run("bash <<< 'git restore a.txt'", { cwd: dir }), R.S10));
    test(`${tool}: bash <<<"git status" passes`, () => none(run('bash <<<"git status"', { cwd: dir })));
    test(`${tool}: a heredoc the shell doesn't read keeps the next one's body in place`, () =>
      denied(run("bash -c 'cat' <<'A'\nharmless\nA\nbash <<'B'\ngit checkout -- .\nB", { cwd: dir }), R.S10));
    test(`${tool}: bash <<'EOF' with git status passes`, () => none(run("bash <<'EOF'\ngit status\nEOF", { cwd: dir })));
    test(`${tool}: a heredoc fed to cat or git commit is text`, () => {
      none(run("cat <<'EOF' > notes.md\ngit checkout -- .\nEOF", { cwd: dir }));
      none(run("git commit -F - <<'EOF'\ndocs: git checkout -- . is refused\nEOF", { cwd: dir }));
    });
  }
});

describe("git the guard can't read passes, and git it can read beside it keeps its rule (the owner, 2026-12-25)", () => {
  const dir = workRepo();
  const unread = [
    "cat <<'EOF' | bash\ngit checkout -- .\nEOF",
    'bash "$f"; git log -1',
    "pwsh -NoProfile -Command - <<'EOF'\ngit checkout -- .\nEOF",
  ];
  const noGit = ["cat <<'EOF' | bash\necho hi\nEOF", 'bash "$f"'];
  for (const [tool, run] of TOOLS) {
    for (const c of unread) test(`${tool}: ${JSON.stringify(c)} passes`, () => none(run(c, { cwd: dir })));
    for (const c of noGit) test(`${tool}: ${JSON.stringify(c)}, no git word, passes`, () => none(run(c, { cwd: dir })));
    test(`${tool}: git reset --hard beside a script it can't read still asks`, () =>
      asked(run('bash "$f"; git reset --hard', { cwd: dir }), R.S7));
  }
  test("a discard beside a script it can't read is still refused", () => denied(shell('bash "$f"; git checkout -- .', { cwd: dir }), R.S10));
});

describe("S10 reads a shell's own heredoc over a pipe into it (PR #274's round 4)", () => {
  const dir = workRepo();
  for (const [tool, run] of [["Bash", shell], ["Monitor", monitor]]) {
    test(`${tool}: echo hi | bash <<'EOF' with git checkout -- .`, () =>
      denied(run("echo hi | bash <<'EOF'\ngit checkout -- .\nEOF", { cwd: dir }), R.S10));
  }
});

describe("S10 reads a heredoc with the call that opened it, a wrapped shell's too (#265)", () => {
  const dir = workRepo();
  for (const [tool, run] of [["Bash", shell], ["Monitor", monitor]]) {
    for (const wrapper of ["command", "exec", "builtin", "nice", "sudo", "wsl", "call", "start-job"]) {
      test(`${tool}: ${wrapper} bash <<A with git checkout ., then echo hi | bash <<B`, () =>
        denied(run(`${wrapper} bash <<A\ngit checkout .\nA\necho hi | bash <<B\ngit status\nB`, { cwd: dir }), R.S10));
      test(`${tool}: ${wrapper} bash <<A, then bash <<B with git checkout -- ., reads B's own body`, () =>
        denied(run(`${wrapper} bash <<A\ngit status\nA\nbash <<B\ngit checkout -- .\nB`, { cwd: dir }), R.S10));
      test(`${tool}: ${wrapper} bash <<A and echo hi | bash <<B, both git status, pass`, () =>
        none(run(`${wrapper} bash <<A\ngit status\nA\necho hi | bash <<B\ngit status\nB`, { cwd: dir })));
    }
    // The review of 403d9bfe: a `<<` that tokenize reads in a comment or a quoted word is no heredoc of that call, so
    // the shell still reads the pipe.
    for (const c of [
      "echo 'git checkout .' | bash;#<<A\nharmless\nA",
      "echo 'git checkout .' | bash|#<<A\nharmless\nA",
      "echo 'git checkout .' | bash&#<<A\nharmless\nA",
      "echo 'git checkout .' | bash -s\"$(true <<A\nharmless\nA\n)\"",
      "echo 'git checkout .' | bash \"-s${x:-$(true <<A\nharmless\nA\n)}\"",
    ]) {
      test(`${tool}: ${JSON.stringify(c)} reads the pipe`, () => denied(run(c, { cwd: dir }), R.S10));
    }
  }
});

// The roles' git guard refuses each `<<` read two ways (git-guard.test.mjs); this one refuses only a discard it reads.
describe("S10 and a `<<` its two readers read differently (#265)", () => {
  const dir = workRepo();
  const twoWays = [
    ["Bash", shell, "echo 'git checkout .' | bash -s${x:+<<A}\nharmless\nA"],
    ["Monitor", monitor, "echo 'git checkout .' | bash -s${x:+<<A}\nharmless\nA"],
    ["PowerShell", ps, "echo 'git checkout .' | bash <# <<A #>\nharmless\nA"],
    // The `<<` is the substitution's own, while the tokenizer reads it as a word of bash outside it.
    ["Bash", shell, "echo 'git checkout .' | bash -s\"$(true \"\\\"\" <<A\nharmless\nA\n)\""],
    ["Bash", shell, "echo 'git checkout .' | bash -s`true <<A\nharmless\nA\n`"],
  ];
  // Each pipes a discard into bash, which reads it.
  for (const [tool, run, c] of twoWays) test(`${tool}: ${JSON.stringify(c)} is refused`, () => denied(run(c, { cwd: dir }), R.S10));
  for (const [tool, run] of [["Bash", shell], ["Monitor", monitor]]) {
    // In Bash, `<#` is an input redirect from a file the guard can't read. It is bash's own syntax error too, so
    // `call` is left out: the bash parse check at the end would fail on it.
    test(`${tool}: "echo 'git checkout .' | bash <# <<A #>" passes`, () =>
      none({ ...run("echo 'git checkout .' | bash <# <<A #>\nharmless\nA", { cwd: dir }), call: undefined }));
    // bash reads `<<A` in `${...}` as text and runs the next lines, which the stripper took as a body.
    test(`${tool}: echo \${x:+<<A} before git checkout . passes`, () => none(run("echo ${x:+<<A}\ngit checkout .\nA", { cwd: dir })));
    // An escaped `\<<` is no heredoc to bash, which runs the next lines.
    test(`${tool}: cat \\<<A before git checkout . passes`, () => none(run("cat \\<<A\ngit checkout .\nA", { cwd: dir })));
    // A `$(` in a comment opens no substitution, so its `<<` is in the comment too (9ef74ebd's review).
    for (const c of ["true;# $( <<A\ngit checkout .\nA", "true|# $( <<A\ngit checkout .\nA", "true;#$(<<A\ngit checkout .\nA"]) {
      test(`${tool}: ${JSON.stringify(c)} passes`, () => none(run(c, { cwd: dir })));
    }
    for (const c of [
      "git commit -m \"$(cat <<'EOF'\nfix: a thing\nEOF\n)\"",
      "cat <<EOF > f.txt\nhello\nEOF",
      "bash <<'A'\ngit status\nA",
      "bash -s${x}<<A\ngit status\nA",
      "python - <<'PY'\nprint(1)\nPY",
      "x=$(cat <<'EOF'\nhello\nEOF\n)",
      "git commit -m \"`cat <<'EOF'\nfix: a thing\nEOF\n`\"",
      "git commit -m \"$(cat <<'EOF'\nfix: use $(x), ${y} and <<Z, it's done\nEOF\n)\"",
      "git add -A && git commit -m \"$(cat <<'EOF'\nfix: a thing\nEOF\n)\"",
      "echo \"${x:-$(cat <<EOF\nhello\nEOF\n)}\"",
      "x=$(cat <<EOF\nhello\nEOF\n)",
    ]) {
      test(`${tool}: ${JSON.stringify(c)} passes`, () => none(run(c, { cwd: dir })));
    }
    test(`${tool}: a heredoc after a closed \${x} is bash's own, read over the pipe`, () =>
      denied(run("echo hi | bash -s${x}<<A\ngit checkout .\nA", { cwd: dir }), R.S10));
    // bash 5.3 reads a `'` in a double-quoted `${...}` as a quote, so `'}'` closes no brace and the `<<A` is text,
    // while the stripper takes the next line as its body (PR #278's review).
    for (const c of [
      "echo \"${x:-'}'\"<<A\"}\"\ngit checkout .\nA",
      "echo \"${x#'}'\"<<A\"}\"\ngit checkout .\nA",
      "echo \"${x:-$'}'\"<<A\"}\"\ngit checkout .\nA",
    ]) {
      test(`${tool}: ${JSON.stringify(c)} passes`, () => none(run(c, { cwd: dir })));
    }
    // In an unquoted `${...}`, `'a'` is a quote that closes, and the `<<A` after it is still in the open brace.
    test(`${tool}: a \`<<\` after a quote in an unquoted \${...} passes`, () =>
      none(run("echo ${x:-'a'<<A}\ngit checkout .\nA", { cwd: dir })));
  }
});

describe("S11: config reads and a clone's own config pass, in Bash, PowerShell and Monitor", () => {
  const dir = workRepo();
  const ok = [
    "git config --global --get user.name",
    "git config --global user.name",
    "git config --global --get core.pager",
    "git config --global core.pager",
    "git config core.pager -R",
    // After the key, --global is a value pattern: this writes the clone's own config (probed with git, 2026-12-01).
    "git config user.name t --global",
    "git config --global --list",
    "git config --global -l",
    "git config --system --list",
    "git config --list --show-origin",
    "git config --show-origin --global --list",
    "git config --global --get-all safe.directory",
    "git config --global --get-regexp ^user",
    "git config --get user.email",
    "git config get --global user.name",
    "git config list --global",
    "git config get --all --global safe.directory",
    "git config user.email x@example.invalid",
    "git config --local user.email x@example.invalid",
    "git config --worktree core.sparseCheckout true",
    "git config set user.email x@example.invalid",
    "git config --unset user.name",
    "git config --add remote.origin.fetch +refs/heads/*:refs/remotes/origin/*",
    "git config -f .gitmodules submodule.x.url y",
    "git config --file scratch/test.cfg a.b c",
    "git -c user.name=t -c user.email=t@example.invalid commit -m x",
    'git commit -m "docs: git config --global is refused"',
    'grep -rn "git config --global" docs/',
    // A key alone is a read; an output redirect after it is the shell's (#272's review).
    "git config --global user.email 2>&1",
    "git config --global user.email 2>/dev/null",
    "git config --global user.email 2>$null",
    "git config --global user.email > out.txt",
  ];
  for (const [tool, run] of TOOLS) {
    for (const c of ok) test(`${tool}: ${c}`, () => none(run(c, { cwd: dir })));
  }
});

const documentedGit = (file, heading, fill) => documented(file, heading, fill, ["git"]);

describe("S10 and S11 refuse none of the steps every role runs", () => {
  // Why: the shell guard runs in every session, so a false refusal here stops the lead, the merger or a builder.
  const dir = workRepo();
  const fill = {
    "<main checkout>": fwd(dir),
    "<path>": ".claude/worktrees/fix-x",
    "<name>": "fix-x",
    "<branch>": "feature",
    "<integration branch>": "feature",
    "<your branch>": "main",
    "<file>": "a.txt",
    "<ticket>": "272",
    "<what it brings>": "the shell guard",
    "<topic>": "x",
    "<n>": "272",
  };
  const commands = [
    ...documentedGit(".claude/skills/stackade-ship/SKILL.md", "3. CI, review and merge", fill),
    ...documentedGit("CLAUDE.md", "Worktrees", fill),
    ...documentedGit(".claude/agents/merger.md", "Steps", fill),
    ...documentedGit(".claude/skills/ticket-loop/SKILL.md", "Steps", fill),
    // stackade-reviewer's way to build a probe repo (#276).
    ...documented(".claude/agents/stackade-reviewer.md", "Probe repos", fill, ["node"]),
    // The brief's list for #272: the merger's undo, every role's way out of a conflict, and the lead's cleanup.
    "git reset --keep HEAD~1",
    "git merge --abort",
    "git worktree remove .claude/worktrees/fix-x",
    "git worktree remove --force .claude/worktrees/fix-x",
    "git branch -D fix-x",
    "git worktree add .claude/worktrees/fix-x -b fix-x origin/main",
  ];
  for (const [tool, run] of TOOLS) {
    for (const c of commands) test(`${tool}: ${c}`, () => notDenied(run(c, { cwd: dir })));
  }
});

// ---- S8 ----------------------------------------------------------------------------------------------------------
describe("S8: Rust commit needs cargo fmt", () => {
  const UNFORMATTED = "pub fn   a( ) { }\n";
  const FORMATTED = "pub fn a() {}\n";
  const CARGO_TOML = '[package]\nname = "fx"\nversion = "0.0.0"\nedition = "2021"\n';

  function rustRepo(source) {
    const dir = mkRepo();
    writeAndStage(dir, "Cargo.toml", CARGO_TOML);
    writeAndStage(dir, "src/lib.rs", source);
    return dir;
  }
  const opts = { realHome: true };
  const cargo = { skip: !HAS_CARGO && "cargo not installed" };

  // The guard fails open when cargo fmt takes over 10 s. On a cold CI runner the first two runs in a new repo took
  // 11.7 s and 7 s, and later ones 0.4 s, so warm it up untimed before the tests that time it.
  before(() => {
    if (!HAS_CARGO) return;
    for (let i = 0; i < 2; i++) {
      spawnSync("cargo", ["fmt", "--all", "--check"], { cwd: rustRepo(FORMATTED), encoding: "utf8", windowsHide: true });
    }
  });

  test("unformatted .rs staged, cwd is the repo", cargo, () => {
    const dir = rustRepo(UNFORMATTED);
    denied(shell('git commit -m "x"', { cwd: dir, ...opts }), R.S8);
  });
  test("unformatted .rs staged, git -C <dir>", cargo, () => {
    const dir = rustRepo(UNFORMATTED);
    denied(shell(`git -C "${dir}" commit -m "x"`, { cwd: os.tmpdir(), ...opts }), R.S8);
  });
  test("unformatted .rs staged, cd <dir> && git commit", cargo, () => {
    const dir = rustRepo(UNFORMATTED);
    denied(shell(`cd "${fwd(dir)}" && git commit -m "x"`, { cwd: os.tmpdir(), ...opts }), R.S8);
  });
  test("unformatted .rs staged, PowerShell Set-Location", cargo, () => {
    const dir = rustRepo(UNFORMATTED);
    denied(ps(`Set-Location "${dir}"; git commit -m "x"`, { cwd: os.tmpdir(), ...opts }), R.S8);
  });
  // #272's review: a commit after popd, or after a cd to a $HOME path, is still checked where the commit runs.
  test("unformatted .rs staged, pushd src && cargo test && popd && git commit", cargo, () => {
    const dir = rustRepo(UNFORMATTED);
    denied(shell("pushd src && cargo test && popd && git commit -m x", { cwd: dir, ...opts }), R.S8);
  });
  test("unformatted .rs staged, cd \"$HOME/<repo>\" && git commit", cargo, () => {
    const dir = rustRepo(UNFORMATTED);
    // Home is the repo's parent; cargo keeps the real toolchain folders.
    const env = {
      ...process.env,
      USERPROFILE: path.dirname(dir),
      HOME: path.dirname(dir),
      CARGO_HOME: process.env.CARGO_HOME ?? path.join(os.homedir(), ".cargo"),
      RUSTUP_HOME: process.env.RUSTUP_HOME ?? path.join(os.homedir(), ".rustup"),
    };
    denied(shell(`cd "$HOME/${path.basename(dir)}" && git commit -m x`, { cwd: os.tmpdir(), env }), R.S8);
  });
  test("formatted .rs staged gives no decision", cargo, () => {
    const dir = rustRepo(FORMATTED);
    none(shell('git commit -m "x"', { cwd: dir, ...opts }));
  });
  test("only .ts staged gives no decision", () => {
    const dir = mkRepo();
    writeAndStage(dir, "src/a.ts", "export const a = 1;\n");
    fs.writeFileSync(path.join(dir, "src", "bad.rs"), UNFORMATTED); // unstaged Rust is not checked
    none(shell('git commit -m "feat: a"', { cwd: dir, ...opts }));
  });
  test("unresolvable target (missing folder) fails open", () => {
    none(shell(`git -C "${path.join(os.tmpdir(), "guards-no-such-folder")}" commit -m x`, { cwd: os.tmpdir(), ...opts }));
  });
  test("cwd outside any repo fails open", () => {
    none(shell('git commit -m "x"', { cwd: FAKE_HOME, ...opts }));
  });
  test("a repo that is not this one is not checked", () => {
    const dir = mkRepo({ stackade: false });
    writeAndStage(dir, "Cargo.toml", CARGO_TOML);
    writeAndStage(dir, "src/lib.rs", UNFORMATTED);
    none(shell('git commit -m "x"', { cwd: dir, ...opts }));
  });
  test("missing git fails open", () => {
    const dir = rustRepo(UNFORMATTED);
    none(shell('git commit -m "x"', { cwd: dir, env: envWithPath("") }));
  });
  test("missing cargo fails open", () => {
    const dir = rustRepo(UNFORMATTED);
    const gitDir = (process.env.PATH ?? process.env.Path ?? "")
      .split(path.delimiter)
      .find((d) => d && fs.existsSync(path.join(d, WIN ? "git.exe" : "git")));
    if (!gitDir || fs.existsSync(path.join(gitDir, WIN ? "cargo.exe" : "cargo"))) return; // can't isolate git from cargo here
    none(shell('git commit -m "x"', { cwd: dir, env: { ...envWithPath(gitDir), ...FAKE_HOME_ENV } }));
  });
});

// ---- Review Focus 1: mentioning a command is not running it ------------------------------------------------------
describe("mention-only commands give no decision", () => {
  const dir = mkRepo();
  writeAndStage(dir, "src/a.ts", "export const a = 1;\n");

  test('grep -n "tauri dev" docs/PLAN.md', () => none(shell('grep -n "tauri dev" docs/PLAN.md', { cwd: dir })));
  test("a heredoc whose body holds git stash and taskkill /IM", () => {
    const c = [
      "codex exec - <<'EOF'",
      "Run git stash pop, then taskkill /IM claude.exe and rm -rf $HOME/x.",
      "Also read ~/.claude/.credentials.json and pnpm tauri dev.",
      "EOF",
    ].join("\n");
    none(shell(c, { cwd: dir }));
  });
  test("a heredoc followed by a real command still checks that command", () => {
    const c = ["cat <<'EOF' > notes.md", "git stash", "EOF", "git stash pop"].join("\n");
    denied(shell(c, { cwd: dir }), R.S3);
  });
  test("a PowerShell here-string whose body holds git stash", () => {
    const c = ["$p = @'", "git stash pop", "taskkill /IM x.exe", "'@", "codex exec $p"].join("\n");
    none(ps(c, { cwd: dir }));
  });
  test('echo "Ruling: taskkill /IM is denied" >> progress.md', () =>
    none(shell('echo "Ruling: taskkill /IM is denied" >> progress.md', { cwd: dir })));
  test('git commit -m "docs: explain why git stash pop is denied"', () =>
    none(shell('git commit -m "docs: explain why git stash pop is denied"', { cwd: dir, realHome: true })));
  test("Claude Code's commit form: a heredoc message with a double quote inside $(...)", () => {
    const c = [
      "git commit -m \"$(cat <<'EOF'",
      'fix: why git stash pop and taskkill /IM are denied, "quoted"',
      "EOF",
      ')"',
    ].join("\n");
    none(shell(c, { cwd: dir, realHome: true }));
  });
  test("continuation lines are joined", () => {
    denied(shell("git \\\nstash pop", { cwd: dir }), R.S3);
  });
});

// ---- file rules --------------------------------------------------------------------------------------------------
describe("file rules", () => {
  const mz = mkRepo();
  const other = mkRepo({ stackade: false });
  const at = (...p) => path.join(mz, ...p);

  describe("F1: src/generated", () => {
    test("Write, native separators", () => denied(edit(at("src", "generated", "x.ts"), { tool: "Write" }), R.F1));
    test("Edit, forward slashes", () => denied(edit(fwd(at("src", "generated", "protocol.ts"))), R.F1));
    test("MultiEdit, nested file", () => denied(edit(at("src", "generated", "a", "b.ts"), { tool: "MultiEdit" }), R.F1));
    test("NotebookEdit via notebook_path", () =>
      denied(edit(at("src", "generated", "n.ipynb"), { tool: "NotebookEdit", key: "notebook_path" }), R.F1));
    test("relative path resolved against cwd", () =>
      denied(edit("src\\generated\\x.ts", { tool: "Write", cwd: mz }), R.F1));
    test("a nested worktree with its own .git is its own checkout", () => {
      const wt = path.join(mz, ".claude", "worktrees", "x");
      for (const d of ["crates/protocol", "src-tauri", "src/generated"]) fs.mkdirSync(path.join(wt, d), { recursive: true });
      fs.writeFileSync(path.join(wt, ".git"), "gitdir: nowhere\n");
      denied(edit(fwd(path.join(wt, "src", "generated", "a.ts"))), R.F1);
      denied(edit(path.join(wt, "src", "generated", "a.ts")), R.F1);
    });
    test("src/lib/a.ts gives no decision", () => none(edit(at("src", "lib", "a.ts"))));
    test("src/generated-notes.ts gives no decision", () => none(edit(at("src", "generated-notes.ts"))));
    test("a different repo does not match", () => none(edit(path.join(other, "src", "generated", "x.ts"))));
    test("C:/dev/claude-setup/src/generated/x.ts gives no decision", () =>
      none(edit("C:/dev/claude-setup/src/generated/x.ts")));
  });

  // F2 (owner files) was removed on the user's word, 2026-11-28: SCOPE.md's owner files are a written rule, not a block.
  describe("owner files give no decision", () => {
    for (const f of ["SCOPE.md", "docs/BRIEF.md", "LICENSE", "THIRD_PARTY_NOTICES.md", "SECURITY.md"]) {
      test(`Write ${f}`, () => none(edit(at(...f.split("/")), { tool: "Write" })));
    }
    test("backslashes", () => none(edit(`${mz}\\docs\\BRIEF.md`)));
  });

  describe("F3: security surface asks", () => {
    for (const f of [
      "src-tauri/capabilities/default.json",
      "src-tauri/tauri.conf.json",
      "src-tauri/tauri.windows.conf.json",
      "crates/core/src/server/guard.rs",
    ]) {
      test(`Edit ${f}`, () => asked(edit(at(...f.split("/"))), R.F3));
    }
    test("backslashes", () => asked(edit(`${mz}\\crates\\core\\src\\server\\guard.rs`, { tool: "MultiEdit" }), R.F3));
    test("other src-tauri files give no decision", () => none(edit(at("src-tauri", "src", "main.rs"))));
    test("other server files give no decision", () => none(edit(at("crates", "core", "src", "server", "mod.rs"))));
  });

  describe("F4: real CLI configuration and data", () => {
    const home = FAKE_HOME;
    for (const f of [
      path.join(home, ".codex", "config.toml"),
      path.join(home, ".stackade", "run", "endpoint.json"),
      path.join(home, ".claude", "agents", "a.md"),
      path.join(home, ".claude", "CLAUDE.md"),
      `${fwd(home)}/.claude/skills/x/SKILL.md`,
    ]) {
      test(`Write ${f}`, () => denied(edit(f, { tool: "Write" }), R.F4));
    }
    test("~/.claude.json is the real Claude user config", () => {
      denied(edit(path.join(home, ".claude.json"), { tool: "Write" }), R.F4);
      denied(edit("~/.claude.json"), R.F4);
    });
    test("a lookalike of .claude.json gives no decision", () => none(edit(path.join(home, ".claude.json-x"))));
    test("8.3 short name of the home folder is the real home", { skip: NO_SHORT }, () =>
      denied(edit(`${fwd(SHORT_HOME)}/.claude/agents/x.md`, { tool: "Write" }), R.F4));
    test("~ is expanded", () => denied(edit("~/.codex/config.toml"), R.F4));
    test("%USERPROFILE% is expanded", () => denied(edit("%USERPROFILE%\\.claude\\agents\\a.md"), R.F4));
    test("$HOME is expanded", () => denied(edit("$HOME/.stackade/x.json"), R.F4));
    test("$env:USERPROFILE is expanded", () => denied(edit("$env:USERPROFILE\\.codex\\auth.json"), R.F4));
    test("${HOME} is expanded", () => denied(edit("${HOME}/.codex/x"), R.F4));
    test("~/.claude/projects/*/memory/** gives no decision", () => {
      none(edit(path.join(home, ".claude", "projects", "C--dev-Airport", "memory", "x.md")));
      none(edit("~/.claude/projects/C--dev-Airport/memory/MEMORY.md"));
    });
    test("~/.claude/settings.json gives no decision", () => {
      none(edit(path.join(home, ".claude", "settings.json")));
      none(edit("~/.claude/settings.json"));
    });
    test("plan mode's ~/.claude/plans/*.md gives no decision", () => {
      none(edit(path.join(home, ".claude", "plans", "sunny-rolling-codd.md")));
      none(edit("~/.claude/plans/x.md", { tool: "Write" }));
    });
    test("deeper or non-markdown files under plans are still denied", () => {
      denied(edit(path.join(home, ".claude", "plans", "a", "b.md")), R.F4);
      denied(edit(path.join(home, ".claude", "plans", "x.json")), R.F4);
    });
    test("other projects folders are still denied", () =>
      denied(edit(path.join(home, ".claude", "projects", "p", "session.jsonl")), R.F4));
    test("a lookalike folder gives no decision", () => none(edit(path.join(home, ".claude-other", "a.md"))));
    test("the other agents' config folders are real config", () => {
      denied(edit(path.join(home, ".gemini", "antigravity-cli", "settings.json"), { tool: "Write" }), R.F4);
      denied(edit("~/.gemini/settings.json"), R.F4);
      denied(edit(path.join(home, ".copilot", "settings.json"), { tool: "Write" }), R.F4);
      denied(edit("$HOME/.qwen/settings.json"), R.F4);
    });
    test("lookalikes of the other agents' folders give no decision", () => {
      none(edit(path.join(home, ".gemini-notes", "a.md")));
      none(edit(path.join(home, ".qwenish", "a.md")));
    });
  });
});

// ---- S6 allows no start that the guard before the rename refused ---------------------------------------------------

describe("S6: each start that this file saw allowed sets what the guard before the rename asked for", () => {
  // Why: that guard still runs in every checkout cut before the rename, and what it asked for is what kept the old app
  // off the owner's real homes. Its list, as it stood on main.
  const asked = [...OLD_VARS, "CLAUDE_CONFIG_DIR", "CODEX_HOME", "COPILOT_HOME", "QWEN_HOME", "USERPROFILE"];
  // A command with its assignments taken out: `NAME=value`, `$env:NAME = value;`, and `export` left with names alone.
  const value = `(?:"[^"]*"|'[^']*'|[^\\s;]*)`;
  const bare = (command) =>
    command
      .replace(new RegExp(`\\$env:\\w+ ?= ?${value};?`, "g"), "")
      .replace(new RegExp(`(^|\\s)[A-Z][A-Z0-9_]*=${value}`, "g"), "$1")
      .replace(/\bexport(?: [A-Z][A-Z0-9_]*)*\s*(?=;|\n|$)/g, "")
      .replace(/^[\s;]+|[\s;]+$/g, "")
      .replace(/\s+/g, " ");
  const where = (call) => `${call.tool === "PowerShell" ? "PowerShell" : "Bash"}\n${call.cwd}\n${bare(call.command)}`;

  test("over every start in this file", () => {
    const starts = new Set(refusedStarts.map(where));
    const allowed = allowedCalls.filter((call) => starts.has(where(call)));
    // Not vacuous: each list of starts above runs with the set and without it.
    assert.ok(allowed.length > 150, `${allowed.length} starts allowed`);
    const lacks = allowed.flatMap(({ command }) =>
      asked.filter((name) => !new RegExp(`(?:^|\\s|\\$env:)${name} ?= ?["']?(?:/tmp/|C:\\\\s\\\\|"?${fwd(FAKE_HOME)}/AppData/|\\$\\{?(?:env:)?USERPROFILE)`, "m").test(command))
        .map((name) => `${name}: ${command}`));
    assert.deepEqual(lacks, []);
  });
});

// ---- the bash parse check (#276 item 4) --------------------------------------------------------------------------

describe("bash parses each command guard-shell.mjs let through", () => {
  test("in Git Bash, by `bash -n`", async (t) => {
    const r = await bashParseCheck(letThrough);
    if (r.skipped) return t.skip(r.skipped);
    t.diagnostic(`${r.commands} commands parsed in ${r.ms} ms`);
    assert.deepEqual(r.failures, []);
  });
});

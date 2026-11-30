// Tests for the PreToolUse guard hooks. Each case runs the hook as a child process with a JSON stdin.
import { test, describe, before, after } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const WIN = process.platform === "win32";

// ---- reasons, copied verbatim from the plan's tables -------------------------------------------------------------
const R = {
  S1: "Stop processes by PID only, after listing the tree: real agent CLIs run on this machine (SCOPE.md).",
  S2: "Don't delete a variable-built path recursively. Use a literal scratch path, and ask before cleaning scratch folders.",
  S3: 'The stash is shared with other sessions. Use a WIP commit, or git stash push -u -m "<tag>" and apply by SHA.',
  S3D: "The stash is shared by every session and worktree, so clear or an unnamed drop can destroy another session's work. Drop a stash by its SHA, and only your own.",
  S4: "Credential files and the real Marshell token are off limits (SCOPE.md). A live check reads its scratch home's token.",
  S5: "Don't name a test binary like a real CLI. Use a name like codex-marshell-test.exe.",
  S6: "A live check runs with MARSHELL_HOME, CLAUDE_CONFIG_DIR, MARSHELL_CLAUDE_SETTINGS and MARSHELL_DEFAULT_FOLDER set to scratch folders. See the marshell-live-check skill.",
  S7: "This can't be undone. Confirm with the user first.",
  S8: "Run cargo fmt --all before a Rust commit.",
  S9: `Run agy only through the agy-ask skill's script (node .claude/skills/agy-ask/run.mjs <brief file> <output file>), which starts it read-only with no shell; from the shell itself only agy --version, --help or models. Text that mentions agy is fine as a message: -m, --grep, --title or --body, or a quoted heredoc, in git commit, tag, notes, log or show, or gh pr or issue. To search for the word, use the Grep tool.`,
  S10: "Run cargo through the machine-wide cargo lock, so parallel builds can't run rustc out of memory: node .claude/hooks/cargo-lock.mjs cargo <args>, from the repo root.",
  F1: "src/generated is written by ts-rs. Change crates/protocol and run cargo test -p marshell-protocol.",
  F3: "Capabilities, the CSP and the API guard change only with the user's word (SCOPE.md).",
  F4: "Real CLI configuration and Marshell data are off limits while developing (SCOPE.md).",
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
  return run("guard-shell.mjs", JSON.stringify({ tool_name: tool, tool_input: { command }, cwd }), { env, realHome });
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
const denied = (r, reason) => decision(r, "deny", reason);
const asked = (r, reason) => decision(r, "ask", reason);
function none(r) {
  assert.equal(r.status, 0, r.stderr);
  assert.equal(r.stdout, "");
}

const GIT_ID = ["-c", "user.name=t", "-c", "user.email=t@t"];
function git(dir, ...args) {
  const r = spawnSync("git", [...GIT_ID, "-C", dir, ...args], { encoding: "utf8" });
  assert.equal(r.status, 0, `git ${args.join(" ")}: ${r.stderr}`);
  return r.stdout;
}

/** A temp git repo. With `marshell`, it has crates/protocol and src-tauri, which makes it look like a checkout of this repo. */
function mkRepo({ marshell = true } = {}) {
  const dir = tmp("guards-repo-");
  git(dir, "init", "-q");
  if (marshell) {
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

// ---- S4 ----------------------------------------------------------------------------------------------------------
describe("S4: credential files and the real token", () => {
  const bad = [
    "cat ~/.claude/.credentials.json",
    "cat C:\\Users\\x\\.claude\\.credentials.json",
    "cat ~/.codex/auth.json",
    "cat ~/.marshell/run/endpoint.json",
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
    "Get-Content $env:USERPROFILE\\.marshell\\run\\endpoint.json",
    "type %USERPROFILE%\\.marshell\\run\\endpoint.json",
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
    'grep -rn ".marshell/run/endpoint.json" docs/',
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

  const ok = ["cp a.exe codex-marshell-test.exe", "ls codex.exe", "echo codex.exe", "cp a b"];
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
    "MARSHELL_HOME=/tmp/mh pnpm tauri dev",
    "CLAUDE_CONFIG_DIR=/tmp/cc pnpm tauri dev",
    "MARSHELL_HOME=~/.marshell CLAUDE_CONFIG_DIR=/tmp/cc pnpm tauri dev",
    "MARSHELL_HOME=/tmp/mh CLAUDE_CONFIG_DIR=$HOME/.claude pnpm tauri dev",
    "cd x && pnpm tauri dev",
    "nohup pnpm tauri dev &",
    "MARSHELL_HOME=/tmp/mh CLAUDE_CONFIG_DIR=/tmp/cc pnpm tauri dev",
    "MARSHELL_HOME=/tmp/mh CLAUDE_CONFIG_DIR=/tmp/cc MARSHELL_CLAUDE_SETTINGS= pnpm tauri dev",
    'MARSHELL_HOME=/tmp/mh CLAUDE_CONFIG_DIR=/tmp/cc MARSHELL_CLAUDE_SETTINGS="" pnpm tauri dev',
    "MARSHELL_HOME=/tmp/mh CLAUDE_CONFIG_DIR=/tmp/cc MARSHELL_CLAUDE_SETTINGS=~/.claude/settings.json pnpm tauri dev",
    "MARSHELL_HOME=/tmp/mh CLAUDE_CONFIG_DIR=/tmp/cc MARSHELL_CLAUDE_SETTINGS=$HOME/.claude.json pnpm tauri dev",
    "MARSHELL_HOME=/tmp/mh CLAUDE_CONFIG_DIR=/tmp/cc MARSHELL_CLAUDE_SETTINGS=~/.claude/x/settings.local.json pnpm tauri dev",
    // The app makes its default folder at start: without a scratch one it would make Marshell in the real home folder.
    "MARSHELL_HOME=/tmp/mh CLAUDE_CONFIG_DIR=/tmp/cc MARSHELL_CLAUDE_SETTINGS=/tmp/p/settings.local.json pnpm tauri dev",
    "MARSHELL_HOME=/tmp/mh CLAUDE_CONFIG_DIR=/tmp/cc MARSHELL_CLAUDE_SETTINGS=/tmp/p/settings.local.json MARSHELL_DEFAULT_FOLDER= pnpm tauri dev",
    "MARSHELL_HOME=/tmp/mh CLAUDE_CONFIG_DIR=/tmp/cc MARSHELL_CLAUDE_SETTINGS=/tmp/p/settings.local.json MARSHELL_DEFAULT_FOLDER=~/Marshell pnpm tauri dev",
    "MARSHELL_HOME=/tmp/mh CLAUDE_CONFIG_DIR=/tmp/cc MARSHELL_CLAUDE_SETTINGS=/tmp/p/settings.local.json MARSHELL_DEFAULT_FOLDER=$HOME/marshell pnpm tauri dev",
    // A folder inside it: the app would make Marshell in the real home folder on the way.
    "MARSHELL_HOME=/tmp/mh CLAUDE_CONFIG_DIR=/tmp/cc MARSHELL_CLAUDE_SETTINGS=/tmp/p/settings.local.json MARSHELL_DEFAULT_FOLDER=~/Marshell/lc pnpm tauri dev",
    "MARSHELL_HOME=/tmp/mh CLAUDE_CONFIG_DIR=/tmp/cc MARSHELL_CLAUDE_SETTINGS=/tmp/p/settings.local.json MARSHELL_DEFAULT_FOLDER=$HOME/Marshell/a/b pnpm tauri dev",
  ];
  for (const c of bad) test(`Bash: ${c}`, () => denied(shell(c), R.S6));
  const badPs = [
    'pnpm tauri dev',
    '$env:MARSHELL_HOME="C:\\s\\mh"; pnpm tauri dev',
    '$env:MARSHELL_HOME="C:\\s\\mh"; $env:CLAUDE_CONFIG_DIR="$env:USERPROFILE\\.claude"; pnpm tauri dev',
    '$env:MARSHELL_HOME="$env:USERPROFILE\\.marshell"; $env:CLAUDE_CONFIG_DIR="C:\\s\\cc"; pnpm tauri dev',
    '$env:MARSHELL_HOME="C:\\s\\mh"; $env:CLAUDE_CONFIG_DIR="C:\\s\\cc"; pnpm tauri dev',
    '$env:MARSHELL_HOME="C:\\s\\mh"; $env:CLAUDE_CONFIG_DIR="C:\\s\\cc"; $env:MARSHELL_CLAUDE_SETTINGS="$env:USERPROFILE\\.claude\\settings.json"; pnpm tauri dev',
    '$env:MARSHELL_HOME="C:\\s\\mh"; $env:CLAUDE_CONFIG_DIR="C:\\s\\cc"; $env:MARSHELL_CLAUDE_SETTINGS="C:\\s\\p\\settings.local.json"; pnpm tauri dev',
    '$env:MARSHELL_HOME="C:\\s\\mh"; $env:CLAUDE_CONFIG_DIR="C:\\s\\cc"; $env:MARSHELL_CLAUDE_SETTINGS="C:\\s\\p\\settings.local.json"; $env:MARSHELL_DEFAULT_FOLDER="$env:USERPROFILE\\Marshell"; pnpm tauri dev',
  ];
  for (const c of badPs) test(`PowerShell: ${c}`, () => denied(ps(c), R.S6));

  const SCRATCH4 =
    "MARSHELL_HOME=/tmp/mh CLAUDE_CONFIG_DIR=/tmp/cc MARSHELL_CLAUDE_SETTINGS=/tmp/p/settings.local.json MARSHELL_DEFAULT_FOLDER=/tmp/home/Marshell";
  test("Bash: all four set to scratch folders", () =>
    none(shell(`${SCRATCH4} WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333 pnpm tauri dev`)));
  test("Bash: env prefix with all four set", () => none(shell(`env ${SCRATCH4} pnpm tauri dev`)));
  test("Bash: nohup with all four set", () => none(shell(`${SCRATCH4} nohup pnpm tauri dev &`)));
  test("PowerShell: all four set to scratch folders", () =>
    none(
      ps(
        '$env:MARSHELL_HOME="C:\\s\\mh"; $env:CLAUDE_CONFIG_DIR="C:\\s\\cc"; $env:MARSHELL_CLAUDE_SETTINGS="C:\\s\\p\\settings.local.json"; $env:MARSHELL_DEFAULT_FOLDER="C:\\s\\home\\Marshell"; pnpm tauri dev',
      ),
    ));
  test("Bash: 8.3 short name of the home folder is the real home", { skip: NO_SHORT }, () =>
    denied(
      shell(
        `MARSHELL_HOME=${fwd(SHORT_HOME)}/.marshell CLAUDE_CONFIG_DIR=/c/s/cc MARSHELL_CLAUDE_SETTINGS=/c/s/p/settings.local.json MARSHELL_DEFAULT_FOLDER=/c/s/home/Marshell pnpm tauri dev`,
      ),
      R.S6,
    ));
  test('no decision: grep -n "tauri dev" docs/PLAN.md', () => none(shell('grep -n "tauri dev" docs/PLAN.md')));
  test("no decision: pnpm tauri build", () => none(shell("pnpm tauri build --no-bundle")));
});

// ---- S10 ---------------------------------------------------------------------------------------------------------
describe("S10: cargo only through the cargo lock", () => {
  const bad = [
    "cargo test -p marshell-core -j 4",
    "cargo build",
    "cd crates/core && cargo test -j 4",
    "CARGO_BUILD_JOBS=4 cargo clippy --workspace --all-targets -- -D warnings",
    "cargo.exe test",
    "~/.cargo/bin/cargo test",
    "cargo test 2>&1 | tail -5",
    "cargo fmt --all",
  ];
  for (const c of bad) test(`Bash: ${c}`, () => denied(shell(c), R.S10));
  test("PowerShell: cargo test --workspace -j 4", () => denied(ps("cargo test --workspace -j 4"), R.S10));
  test("PowerShell: & cargo build", () => denied(ps("& cargo build"), R.S10));
  test("Monitor: a cargo build it watches", () =>
    denied(shell("cargo build 2>&1 | grep -m1 error", { tool: "Monitor" }), R.S10));
  test("without any Claude Code variable (Copilot CLI)", () => {
    const env = {};
    for (const [k, v] of Object.entries(process.env)) if (!/^CLAUDE/i.test(k)) env[k] = v;
    denied(shell("cargo test", { env: { ...env, ...FAKE_HOME_ENV } }), R.S10);
  });
  test("a second cargo after a locked one is still denied", () =>
    denied(shell("node .claude/hooks/cargo-lock.mjs cargo build && cargo test"), R.S10));

  const fine = [
    "node .claude/hooks/cargo-lock.mjs cargo test -p marshell-core -j 4",
    "node .claude/hooks/cargo-lock.mjs cargo test 2>&1 | tail -5",
    "grep -n cargo Cargo.toml",
    'git commit -m "run cargo test"',
  ];
  for (const c of fine) test(`no decision: ${c}`, () => none(shell(c)));
  test("no decision: PowerShell through the lock", () =>
    none(ps("node .claude/hooks/cargo-lock.mjs cargo test --workspace -j 4")));
  test("no decision: Monitor through the lock", () =>
    none(shell("node .claude/hooks/cargo-lock.mjs cargo build 2>&1 | grep -m1 error", { tool: "Monitor" })));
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
    "git branch -D marshell-canary-none",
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
    const dir = mkRepo({ marshell: false });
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
  const other = mkRepo({ marshell: false });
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
      path.join(home, ".marshell", "run", "endpoint.json"),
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
    test("$HOME is expanded", () => denied(edit("$HOME/.marshell/x.json"), R.F4));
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

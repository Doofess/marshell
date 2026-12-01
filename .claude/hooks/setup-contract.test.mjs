// The setup contract: Claude Code's project setup as spec #250 decided it, read as data. It pins promises, not
// layout. Each section reads one part of the setup; the later Setup tickets add the agent files and folder ownership
// as sections of their own, beside these.
import { describe, test } from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');

function readJson(...parts) {
  return JSON.parse(readFileSync(path.join(ROOT, ...parts), 'utf8'));
}

const settings = readJson('.claude', 'settings.json');

describe('project settings (#251)', () => {
  test('superpowers is gone: no plugin entry, no telemetry variable, no deny line', () => {
    // Why: #250 replaces superpowers with Matt's tdd, diagnosing-bugs and code-review, so each session loads one method.
    const named = (key) => /superpowers/i.test(key);
    assert.deepEqual(Object.keys(settings.enabledPlugins ?? {}).filter(named), []);
    assert.deepEqual(Object.keys(settings.env ?? {}).filter(named), []);
    assert.deepEqual((settings.permissions?.deny ?? []).filter(named), []);
  });

  test('Claude Code disables every .mcp.json server, and .mcp.json keeps its three for the other CLIs', () => {
    // Why: the lead loads no MCP server. Under bypassPermissions with skipDangerousModePermissionPrompt (the owner's
    // user settings) Claude Code approves a pending .mcp.json server by itself; a name in disabledMcpjsonServers is
    // rejected before that step (docs/research/2026-12-01-mcp-disable.md). Copilot CLI and Qwen Code still read
    // .mcp.json and read no MCP key from Claude Code's settings.
    const servers = Object.keys(readJson('.mcp.json').mcpServers).sort();
    assert.deepEqual(servers, ['context7', 'microsoft-learn', 'webview']);
    const disabled = settings.disabledMcpjsonServers ?? [];
    assert.deepEqual(servers.filter((name) => !disabled.includes(name)), [], '.mcp.json servers missing from disabledMcpjsonServers');
    assert.equal('enabledMcpjsonServers' in settings, false);
    assert.equal(settings.enableAllProjectMcpServers ?? false, false);
  });

  const gates = () =>
    (settings.hooks?.PreToolUse ?? []).flatMap((group) =>
      group.hooks.filter((hook) => hook.command.includes('pre-merge-review/gate.py')).map((hook) => ({ group, hook })),
    );

  test("the pre-merge gate reads Bash, PowerShell and Monitor commands, and fails closed", () => {
    assert.equal(gates().length, 1);
    const { group, hook } = gates()[0];
    // Why Monitor: it runs a shell command too, so a `gh pr merge` started from it must not skip the reviewed head.
    assert.deepEqual(group.matcher.split('|').sort(), ['Bash', 'Monitor', 'PowerShell']);
    // Why: block refuses the call when the hook exits non-zero, so a missing python or gate.py refuses instead of
    // letting a merge through. It works only while the command's exit status is the gate's own: a trailing
    // `; exit 0` (or `|| true`) turns that failure into an allow; `; exit 0` did before #267.
    assert.equal(hook.onFailure, 'block');
    assert.equal(hook.command, 'python -I -S ~/.claude/skills/pre-merge-review/gate.py check');
  });

  /** The shell Claude Code runs a command hook in: Git Bash on Windows, sh elsewhere (its hooks docs, "Exec form and shell form"). */
  function hookShell() {
    if (process.platform !== 'win32') return 'sh';
    if (process.env.CLAUDE_CODE_GIT_BASH_PATH) return process.env.CLAUDE_CODE_GIT_BASH_PATH;
    const exec = spawnSync('git', ['--exec-path'], { encoding: 'utf8' }).stdout.trim(); // <Git>/mingw64/libexec/git-core
    const bash = path.resolve(exec, '..', '..', '..', 'bin', 'bash.exe');
    assert.ok(existsSync(bash), `no Git Bash at ${bash}`);
    return bash;
  }

  /** The gate's settings command, run as its hook runs, with a scratch home and a tool call on stdin. */
  function runGate(home, command, extraEnv = {}) {
    const set = { HOME: home, USERPROFILE: home, ...extraEnv };
    // Windows env names ignore case, so a replaced variable goes first under any spelling (Path, PATH).
    const kept = Object.entries(process.env).filter(([k]) => !Object.keys(set).some((s) => s.toLowerCase() === k.toLowerCase()));
    return spawnSync(hookShell(), ['-c', gates()[0].hook.command], {
      input: JSON.stringify({ tool_name: 'Bash', tool_input: { command }, cwd: home }),
      encoding: 'utf8',
      env: { ...Object.fromEntries(kept), ...set },
    });
  }

  test("the gate's settings command exits non-zero when it can't run, so onFailure blocks, and exits 0 when it can", () => {
    // Why: a wiring that exits 0 on failure lets a merge through unreviewed, and one that fails on success refuses
    // every shell call; both are pinned by running the command, not by reading it.
    const home = mkdtempSync(path.join(os.tmpdir(), 'gate-home-'));
    try {
      const missing = runGate(home, 'gh pr merge 1');
      assert.notEqual(missing.status, 0, 'gate.py missing');
      const gateDir = path.join(home, '.claude', 'skills', 'pre-merge-review');
      mkdirSync(gateDir, { recursive: true });
      // A stand-in with the real gate's contract: `check`, the tool call on stdin, a deny JSON for a merge, exit 0.
      writeFileSync(
        path.join(gateDir, 'gate.py'),
        [
          'import json, sys',
          "if sys.argv[1:] != ['check'] or not sys.flags.isolated or not sys.flags.no_site: sys.exit(3)",
          "command = json.load(sys.stdin)['tool_input']['command']",
          "if 'gh pr merge' in command:",
          "    print(json.dumps({'hookSpecificOutput': {'hookEventName': 'PreToolUse', 'permissionDecision': 'deny'}}))",
          '',
        ].join('\n'),
      );
      const allowed = runGate(home, 'ls');
      assert.deepEqual([allowed.status, allowed.stdout], [0, ''], allowed.stderr);
      const merge = runGate(home, 'gh pr merge 1');
      assert.equal(merge.status, 0, merge.stderr);
      assert.equal(JSON.parse(merge.stdout).hookSpecificOutput.permissionDecision, 'deny');
      const noPython = runGate(home, 'ls', { PATH: '' });
      assert.notEqual(noPython.status, 0, 'python not found');
    } finally {
      rmSync(home, { recursive: true, force: true });
    }
  });

  test('cargo runs through the machine-wide lock: route-cargo reads Bash, PowerShell and Monitor, and fails open (#259)', () => {
    const routes = (settings.hooks?.PreToolUse ?? []).flatMap((group) =>
      group.hooks.filter((hook) => hook.command.includes('.claude/hooks/route-cargo.mjs')).map((hook) => ({ group, hook })),
    );
    assert.equal(routes.length, 1);
    const { group, hook } = routes[0];
    // Why Monitor: a build it watches must take the lock too.
    assert.deepEqual(group.matcher.split('|').sort(), ['Bash', 'Monitor', 'PowerShell']);
    // Why not block: it is a router, not a guard, so a broken router lets commands run unrouted rather than refusing
    // every shell call. The guards in the same matcher still block when node itself is missing.
    assert.notEqual(hook.onFailure, 'block');
  });

  test('every PreToolUse hook but the router fails closed', () => {
    const others = (settings.hooks?.PreToolUse ?? []).flatMap((group) =>
      group.hooks.filter((hook) => !hook.command.includes('.claude/hooks/route-cargo.mjs')),
    );
    assert.ok(others.length >= 3, 'the guards are missing');
    // Why: a guard that can't run (no node or python, a syntax error) would let what it guards through.
    for (const hook of others) assert.equal(hook.onFailure, 'block', hook.command);
  });

  test('the cargo lock starts with one slot at -j 4, with its reason beside it', () => {
    const lock = readFileSync(path.join(ROOT, '.claude', 'hooks', 'cargo-lock.mjs'), 'utf8').split(/\r?\n/);
    const slots = lock.findIndex((l) => /^export const SLOTS = \d+;$/.test(l));
    assert.notEqual(slots, -1, 'no SLOTS setting');
    assert.equal(lock[slots], 'export const SLOTS = 1;');
    assert.ok(lock.includes('export const JOBS = "4";'));
    const reason = lock[slots - 1];
    assert.match(reason, /^\/\/ Why/);
    assert.match(reason, /out of memory above -j 4/);
    assert.match(reason, /shared target folder breaks tests/);
    assert.equal(settings.env?.CARGO_BUILD_JOBS, '4');
  });

  test("an agent's worktree starts from the lead's current head", () => {
    // Why: without it an isolated agent's worktree starts at the default branch, not at the integration branch's tip.
    assert.deepEqual(settings.worktree, { baseRef: 'head' });
  });
});

// ---- the six area builders and the two writers (#260) -------------------------------------------------------------

const TDD = 'mattpocock-skills:tdd';
const WRITING = 'mattpocock-skills:writing-for-agents';
const DESIGN = 'frontend-design';
const LOOP = 'ticket-loop';
// name: model, effort, preloaded skills, and the words its description needs to say when the lead picks it (#250's
// "Areas and ownership").
const AREA_AGENTS = {
  'shell-builder': ['sonnet', 'high', [TDD, DESIGN, LOOP], ['shell', 'launcher', 'palette', 'sidebar', 'settings', 'onboarding']],
  'side-pane-builder': ['sonnet', 'high', [TDD, DESIGN, LOOP], ['side pane', 'browser', 'pdf', 'editor', 'files', 'changes', 'github']],
  'adapters-builder': ['opus', 'high', [TDD, LOOP], ['agent cli', 'detect', 'launch', 'hooks', 'transcript', 'instruction files']],
  'config-builder': ['opus', 'high', [TDD, DESIGN, LOOP], ['config service', 'doctor', 'instruction library', 'managed files']],
  'core-builder': ['opus', 'high', [TDD, LOOP], ['pty', 'conpty', 'terminal', 'local api', 'guard', 'persistence']],
  'release-builder': ['opus', 'high', [TDD, LOOP], ['installer', 'release', 'workflows', 'owner approved']],
  'setup-writer': ['opus', 'high', [WRITING, LOOP], ['claude code setup', 'agents.md', 'claude.md']],
  'docs-writer': ['sonnet', 'medium', [WRITING, LOOP], ['docs', 'plan.md', 'memory']],
};
const loopSkill = () => readFileSync(path.join(ROOT, '.claude', 'skills', LOOP, 'SKILL.md'), 'utf8').replace(/\r\n/g, '\n');
const BUILDERS = Object.keys(AREA_AGENTS).filter((name) => name.endsWith('-builder'));
const AREA_TOOLS = ['Bash', 'Edit', 'Glob', 'Grep', 'LSP', 'PowerShell', 'Read', 'Write'];
const HOOK = (script) => `node "\${CLAUDE_PROJECT_DIR}/.claude/hooks/${script}`;

/** An agent file's frontmatter (top-level keys: a scalar keeps its text, a block keeps its lines) and body. */
function readAgent(name) {
  const text = readFileSync(path.join(ROOT, '.claude', 'agents', `${name}.md`), 'utf8').replace(/\r\n/g, '\n');
  assert.ok(text.startsWith('---\n'), name);
  const end = text.indexOf('\n---\n', 4);
  const front = text.slice(4, end);
  const keys = {};
  let current = null;
  for (const line of front.split('\n')) {
    const m = line.match(/^([A-Za-z]\w*):(?: (.*))?$/);
    if (m) {
      current = m[1];
      keys[current] = m[2] ?? [];
    } else if (line.trim() && !line.trim().startsWith('#')) {
      keys[current].push(line);
    }
  }
  return { keys, front, body: text.slice(end + 5) };
}

const items = (block) => (Array.isArray(block) ? block.map((line) => line.trim().replace(/^- /, '')) : []);

/** Each MCP server in an mcpServers block, as { name: { field: value } }. */
function serversOf(block) {
  const servers = {};
  let current = null;
  for (const line of block ?? []) {
    const start = line.match(/^ {2}- ([\w-]+):$/);
    const field = line.match(/^ {6}(\w+): (.+)$/);
    if (start) servers[(current = start[1])] = {};
    else if (field && current) servers[current][field[1]] = field[2];
  }
  return servers;
}

/** Each hook as { event, matcher, command, onFailure, why }, `why` being the comment right above its matcher. */
function hooksOf(front) {
  const found = [];
  const lines = front.split('\n');
  let event = null;
  let matcher = null;
  let why = null;
  lines.forEach((line, i) => {
    let m = line.match(/^ {2}(\w+):$/);
    if (m) event = m[1];
    m = line.match(/^ {4}- matcher: (.+)$/);
    if (m) [matcher, why] = [m[1], lines[i - 1].trim()];
    m = line.match(/^ {10}command: (.+)$/);
    if (m) found.push({ event, matcher, command: m[1], onFailure: undefined, why });
    m = line.match(/^ {10}onFailure: (.+)$/);
    if (m) found.at(-1).onFailure = m[1];
  });
  return found;
}

describe('the six area builders and the two writers (#260)', () => {
  const agents = Object.fromEntries(Object.keys(AREA_AGENTS).map((name) => [name, readAgent(name)]));

  test('each has its name, model, effort and preloaded skills', () => {
    for (const [name, [model, effort, skills]] of Object.entries(AREA_AGENTS)) {
      const { keys } = agents[name];
      assert.deepEqual([keys.name, keys.model, keys.effort], [name, model, effort], name);
      assert.deepEqual(items(keys.skills), skills, name);
    }
    // frontend-design and ticket-loop are the repo's own skills; the others come from Matt's plugin, which settings enable.
    assert.ok(existsSync(path.join(ROOT, '.claude', 'skills', DESIGN, 'SKILL.md')));
    assert.ok(existsSync(path.join(ROOT, '.claude', 'skills', LOOP, 'SKILL.md')));
    assert.equal(settings.enabledPlugins['mattpocock-skills@claude-plugins-official'], true);
  });

  test('each has exactly the eight tools a builder needs, and so no Agent', () => {
    for (const name of Object.keys(AREA_AGENTS)) {
      assert.deepEqual(agents[name].keys.tools.split(', ').sort(), AREA_TOOLS, name);
    }
  });

  test('each brings context7 and microsoft-learn in its own frontmatter, defined as .mcp.json defines them', () => {
    // Why: the lead loads no MCP server, as settings disable .mcp.json's; an agent's own servers start for that agent
    // only.
    const shared = readJson('.mcp.json').mcpServers;
    for (const name of Object.keys(AREA_AGENTS)) {
      const servers = serversOf(agents[name].keys.mcpServers);
      assert.deepEqual(Object.keys(servers).sort(), ['context7', 'microsoft-learn'], name);
      for (const [server, fields] of Object.entries(servers)) {
        assert.deepEqual(fields, { type: shared[server].type, url: shared[server].url }, `${name}: ${server}`);
      }
    }
  });

  test('each runs the role git guard as builder on every shell tool, failing closed, with its reason beside it', () => {
    for (const name of Object.keys(AREA_AGENTS)) {
      const guards = hooksOf(agents[name].front).filter((hook) => hook.event === 'PreToolUse');
      assert.deepEqual(
        guards.map(({ matcher, command, onFailure }) => [matcher, command, onFailure]),
        [['Bash|PowerShell|Monitor', `${HOOK('git-guard.mjs')}" builder`, 'block']],
        name,
      );
      assert.match(guards[0].why, /^# Why: .{30,}/, name);
    }
  });

  test("the wired guard script and role refuse a builder's push", () => {
    const r = spawnSync(process.execPath, [path.join(ROOT, '.claude', 'hooks', 'git-guard.mjs'), 'builder'], {
      input: JSON.stringify({ tool_name: 'Bash', tool_input: { command: 'git push origin HEAD' }, cwd: os.tmpdir() }),
      encoding: 'utf8',
    });
    assert.equal(JSON.parse(r.stdout).hookSpecificOutput.permissionDecision, 'deny');
  });

  test('each gets the after-edit Rust format check as advice, never as a refusal', () => {
    for (const name of Object.keys(AREA_AGENTS)) {
      const checks = hooksOf(agents[name].front).filter((hook) => hook.event === 'PostToolUse');
      // No onFailure: a check that can't run leaves the edit alone, which is what advice should do.
      assert.deepEqual(
        checks.map(({ matcher, command, onFailure }) => [matcher, command, onFailure]),
        [['Edit|Write', `${HOOK('check-edit.mjs')}"`, undefined]],
        name,
      );
      assert.match(checks[0].why, /^# Why: .*advice.{20,}/i, name);
    }
    assert.ok(existsSync(path.join(ROOT, '.claude', 'hooks', 'check-edit.mjs')));
  });

  test('each works in its own worktree, which starts from the lead\'s current head', () => {
    // Why: three or four writers run at once, and two in one checkout collide (#250); settings' baseRef makes the
    // worktree start at the integration branch's tip, not the default branch.
    assert.deepEqual(settings.worktree, { baseRef: 'head' });
    for (const name of Object.keys(AREA_AGENTS)) assert.equal(agents[name].keys.isolation, 'worktree', name);
  });

  test('each keeps AGENTS.md and SCOPE.md loaded and has a turn limit', () => {
    // omitClaudeMd: false keeps the project CLAUDE.md, which imports both.
    const claudeMd = readFileSync(path.join(ROOT, 'CLAUDE.md'), 'utf8').split(/\r?\n/);
    assert.ok(claudeMd.includes('@AGENTS.md') && claudeMd.includes('@SCOPE.md'));
    for (const name of Object.keys(AREA_AGENTS)) {
      const { keys } = agents[name];
      assert.equal(keys.omitClaudeMd, 'false', name);
      // Why at least 100: a turn limit ends the agent with no report, so it is there to stop a runaway, not a ticket.
      assert.match(keys.maxTurns, /^\d+$/, name);
      assert.ok(Number(keys.maxTurns) >= 100, name);
    }
  });

  test('each description names its area, as #250 draws it', () => {
    for (const [name, [, , , words]] of Object.entries(AREA_AGENTS)) {
      const description = agents[name].keys.description;
      assert.doesNotMatch(description, /: /, name); // an unquoted `: ` would break the YAML
      for (const word of words) assert.ok(description.toLowerCase().includes(word), `${name}: ${word}`);
    }
  });

  test('the release builder takes only a ticket the owner approved', () => {
    assert.match(agents['release-builder'].body, /owner approved/i);
    assert.match(agents['release-builder'].body, /SCOPE\.md/);
  });

  test("each preloads the one ticket loop and keeps only its own area, commands, build step and pitfalls", () => {
    // Why: the loop, the shared files and the guards were eight near-copies that drifted; the skill holds them once.
    for (const name of Object.keys(AREA_AGENTS)) {
      const { body } = agents[name];
      assert.ok(body.includes('`ticket-loop`'), name);
      for (const shared of ['gh issue view', '## Ticket loop', 'Refused by the git guard', 'API router']) {
        assert.ok(!body.includes(shared), `${name} still carries the loop's own text: ${shared}`);
      }
      assert.match(body, /^- \*\*(Build|Write)\*\*/m, name);
      assert.match(body, /^- \*\*Checks\*\*/m, name);
    }
    for (const name of BUILDERS) assert.match(agents[name].body, /^- \*\*Build\*\*[^\n]*`tdd`/m, name);
  });
});

describe('the ticket-loop skill the builders and writers preload (#250 end review)', () => {
  test("it reads the ticket with the tracker doc's JSON read and builds only from the owner's side", () => {
    const skill = loopSkill();
    assert.ok(skill.includes('gh issue view <n> --json number,title,author,body,labels,comments'));
    assert.ok(skill.includes('docs/agents/issue-tracker.md'));
    assert.ok(skill.includes('.author_association')); // the issue's own author, which the JSON read lacks
    assert.ok(skill.includes('OWNER, MEMBER or COLLABORATOR'));
    assert.match(skill, /outside text, not built/);
    assert.match(skill, /issue's own author is none of those, stop and report/);
  });

  test('it bases on the integration branch by fast-forward, merges its tip with a conforming message, reports, never pushes', () => {
    const skill = loopSkill();
    const base = skill.indexOf('`git merge --ff-only <integration branch>`');
    // Why the message: AGENTS.md's commit format holds for merge commits too, and git's default message breaks it.
    const tip = skill.indexOf('`git merge -m "merge: <integration branch> into <your branch>" <integration branch>`');
    const report = skill.indexOf('**Report**');
    assert.ok(base > 0 && base < tip && tip < report);
    // Why: a hard reset is on SCOPE.md's ask-first list, and the guard refuses it.
    assert.doesNotMatch(skill, /reset --hard/);
    assert.match(skill, /needs a live check/);
    for (const part of ['changed files', 'commits', 'test command with its result line']) {
      assert.ok(skill.slice(report).includes(part), part);
    }
    assert.match(skill, /Never push/);
  });

  test("a resumed agent first confirms its own worktree and branch, then fixes test-first", () => {
    const skill = loopSkill();
    const body = skill.slice(skill.indexOf('\n---\n', 4) + 5); // the description says when, the body what
    const resumed = body.split('\n').find((line) => line.includes('resume'));
    assert.ok(resumed);
    for (const part of ['`git rev-parse --show-toplevel`', '`git branch --show-current`', 'failing test first']) {
      assert.ok(resumed.includes(part), part);
    }
  });

  test('it holds the cargo lock, the shared files as the roster names them, and both guards', () => {
    const skill = loopSkill();
    assert.match(skill, /cargo lock/);
    for (const file of ['crates/core/src/server/mod.rs', 'src/App.tsx', 'src/features/window/MainWindow.tsx', 'src/lib/keymap.ts', 'src/lib/appShortcuts.ts']) {
      assert.ok(skill.includes(`\`${file}\``), file);
    }
    assert.ok(skill.includes('check-edit.mjs') && skill.includes('git-guard.mjs'));
  });
});

// ---- the scout, live checker, merger, test runner and reviewer (#261) ---------------------------------------------

const LIVE_CHECK = 'marshell-live-check';
// name: model, effort, preloaded skills, tools, the git guard's role, omitClaudeMd, and whether it works in its own
// worktree. The merger, test runner and scout omit the instruction files (#250, the lead's ruling); the reviewer keeps
// them, and so does the live checker, which needs SCOPE.md's rules on real config, sessions and processes. The scout
// preloads nothing: Matt's research skill starts with a background agent, which a scout, having no Agent tool, can't.
const SUPPORT_AGENTS = {
  scout: ['sonnet', 'medium', [], ['Bash', 'Edit', 'Glob', 'Grep', 'Read', 'WebFetch', 'WebSearch', 'Write'], 'scout', 'true', true],
  'live-checker': ['sonnet', 'medium', [LIVE_CHECK], ['Bash', 'Edit', 'Glob', 'Grep', 'PowerShell', 'Read', 'Write'], 'builder', 'false', true],
  merger: ['sonnet', 'medium', [], ['Bash', 'Edit', 'Glob', 'Grep', 'Read'], 'merger', 'true', false],
  'test-runner': ['haiku', 'low', [], ['Bash', 'Read'], 'reviewer', 'true', false],
  'marshell-reviewer': ['opus', 'xhigh', [], ['Bash', 'Glob', 'Grep', 'LSP', 'Read'], 'reviewer', 'false', false],
};
const WEBVIEW_OFF = ['mcp__webview__close_page', 'mcp__webview__new_page', 'mcp__webview__select_page'];

/** A frontmatter value written as a JSON-style flow sequence or mapping, parsed; any other value as it stands. */
const flow = (value) => (/^[[{]/.test(value) ? JSON.parse(value) : value);

/** Every agent file under .claude/agents, by name. */
function allAgents() {
  const dir = path.join(ROOT, '.claude', 'agents');
  return Object.fromEntries(
    readdirSync(dir)
      .filter((file) => file.endsWith('.md'))
      .map((file) => [file.slice(0, -3), readAgent(file.slice(0, -3))]),
  );
}

describe('the scout, live checker, merger, test runner and reviewer (#261)', () => {
  const agents = Object.fromEntries(Object.keys(SUPPORT_AGENTS).map((name) => [name, readAgent(name)]));

  test('each has its name, model, effort, preloaded skills and exactly its tools', () => {
    for (const [name, [model, effort, skills, tools]] of Object.entries(SUPPORT_AGENTS)) {
      const { keys } = agents[name];
      assert.deepEqual([keys.name, keys.model, keys.effort], [name, model, effort], name);
      assert.deepEqual(items(keys.skills), skills, name);
      assert.deepEqual(keys.tools.split(', ').sort(), tools, name);
      assert.doesNotMatch(keys.description, /: /, name); // an unquoted `: ` would break the YAML
    }
    assert.ok(existsSync(path.join(ROOT, '.claude', 'skills', LIVE_CHECK, 'SKILL.md')));
  });

  test('each runs the role git guard with its role on every shell tool, failing closed, with its reason beside it', () => {
    for (const [name, [, , , , role]] of Object.entries(SUPPORT_AGENTS)) {
      const guards = hooksOf(agents[name].front).filter((hook) => hook.event === 'PreToolUse' && hook.command.includes('git-guard.mjs'));
      assert.deepEqual(
        guards.map(({ matcher, command, onFailure }) => [matcher, command, onFailure]),
        [['Bash|PowerShell|Monitor', `${HOOK('git-guard.mjs')}" ${role}`, 'block']],
        name,
      );
      assert.match(guards[0].why, /^# Why: .{30,}/, name);
    }
  });

  test('the instruction files load as #250 decided, each has a turn limit, and the writers work in their own worktree', () => {
    for (const [name, [, , , , , omit, isolated]] of Object.entries(SUPPORT_AGENTS)) {
      const { keys } = agents[name];
      assert.equal(keys.omitClaudeMd, omit, name);
      assert.match(keys.maxTurns, /^\d+$/, name);
      // Why at least 30: a turn limit ends the agent with no report, so it is there to stop a runaway, not the job.
      assert.ok(Number(keys.maxTurns) >= 30, name);
      assert.equal(keys.isolation, isolated ? 'worktree' : undefined, name);
    }
  });

  test('the scout brings the documentation servers, as .mcp.json defines them, and writes only notes in docs/research', () => {
    const shared = readJson('.mcp.json').mcpServers;
    const servers = serversOf(agents.scout.keys.mcpServers);
    assert.deepEqual(Object.keys(servers).sort(), ['context7', 'microsoft-learn']);
    for (const [server, fields] of Object.entries(servers)) {
      assert.deepEqual(fields, { type: shared[server].type, url: shared[server].url }, server);
    }
    const notes = hooksOf(agents.scout.front).filter((hook) => hook.command.includes('notes-guard.mjs'));
    assert.deepEqual(
      notes.map(({ event, matcher, command, onFailure }) => [event, matcher, command, onFailure]),
      [['PreToolUse', 'Edit|Write|MultiEdit|NotebookEdit', `${HOOK('notes-guard.mjs')}" docs/research`, 'block']],
    );
    assert.match(notes[0].why, /^# Why: .{30,}/);
    const { body } = agents.scout;
    assert.ok(body.includes('research-<topic>'));
    assert.ok(body.includes('docs/research/'));
  });

  test('the wired notes guard refuses a scout write outside docs/research', () => {
    const r = spawnSync(process.execPath, [path.join(ROOT, '.claude', 'hooks', 'notes-guard.mjs'), 'docs/research'], {
      input: JSON.stringify({ tool_name: 'Write', tool_input: { file_path: path.join(ROOT, 'AGENTS.md') }, cwd: ROOT }),
      encoding: 'utf8',
    });
    assert.equal(JSON.parse(r.stdout).hookSpecificOutput.permissionDecision, 'deny');
  });

  test('the live checker brings the webview server, as .mcp.json defines it, with the three page tools withheld', () => {
    const shared = readJson('.mcp.json').mcpServers.webview;
    const servers = serversOf(agents['live-checker'].keys.mcpServers);
    assert.deepEqual(Object.keys(servers), ['webview']);
    const fields = Object.fromEntries(Object.entries(servers.webview).map(([field, value]) => [field, flow(value)]));
    assert.deepEqual(fields, shared);
    // Why: select_page can bring the window to the front, and new_page and close_page open and close the app's webviews.
    assert.deepEqual(agents['live-checker'].keys.disallowedTools.split(', ').sort(), WEBVIEW_OFF);
  });

  test("the live checker's instructions hold the owner's four rules", () => {
    const { body } = agents['live-checker'];
    assert.match(body, /never bring[^.\n]*window to the front/i);
    assert.match(body, /stop only the PIDs you started/i);
    assert.match(body, /real mouse or keyboard input[^\n]*lead/i);
    assert.match(body, /needs? the owner[^\n]*stop and report what to ask/i);
  });

  test("live-check.ps1 starts the dev app through the machine-wide cargo lock, which the routing hook can't see it start", () => {
    const script = readFileSync(path.join(ROOT, '.claude', 'skills', LIVE_CHECK, 'live-check.ps1'), 'utf8');
    const starts = script.split(/\r?\n/).filter((line) => /Start-Process\b/.test(line) && /tauri/.test(line));
    assert.equal(starts.length, 1, starts.join('\n'));
    assert.match(starts[0], /-FilePath 'node' -ArgumentList "`"\$CargoLock`"", 'pnpm', 'tauri', 'dev'/);
    const lock = script.match(/^\$CargoLock = (.+)$/m);
    assert.ok(lock, 'the script names the lock it starts through');
    assert.match(lock[1], /Join-Path \$PSScriptRoot '\.\.\\\.\.\\hooks\\cargo-lock\.mjs'/);
    assert.ok(existsSync(path.join(ROOT, '.claude', 'hooks', 'cargo-lock.mjs')));
  });

  test('marshell-live-check is written for the live checker, not only for the lead', () => {
    const skill = readFileSync(path.join(ROOT, '.claude', 'skills', LIVE_CHECK, 'SKILL.md'), 'utf8');
    assert.match(skill, /live checker/);
    assert.doesNotMatch(skill, /never in a subagent|only in the lead|in this session/i);
  });

  test('the merger resolves only trivial conflicts and sends the rest back, and gets the after-edit format check', () => {
    const { body, front } = agents.merger;
    assert.match(body, /trivial/i);
    assert.ok(body.includes('git merge --abort'));
    assert.match(body, /back to the builder/i);
    assert.match(body, /never[^\n]*force/i);
    const checks = hooksOf(front).filter((hook) => hook.event === 'PostToolUse');
    assert.deepEqual(
      checks.map(({ matcher, command, onFailure }) => [matcher, command, onFailure]),
      [['Edit|Write', `${HOOK('check-edit.mjs')}"`, undefined]],
    );
    assert.match(checks[0].why, /^# Why: .*advice.{20,}/i);
  });

  test("the merger undoes its own failed merge with a keep reset, and takes the live checker's branch too", () => {
    const { body, keys } = agents.merger;
    // Why: a hard reset is on SCOPE.md's ask-first list; --keep refuses rather than drop a change in the tree.
    assert.ok(body.includes('`git reset --keep HEAD~1`'));
    assert.doesNotMatch(body, /reset --hard/);
    assert.match(keys.description, /live checker/i);
  });

  test("the wired guard script refuses the merger's worktree removal", () => {
    const r = spawnSync(process.execPath, [path.join(ROOT, '.claude', 'hooks', 'git-guard.mjs'), 'merger'], {
      input: JSON.stringify({ tool_name: 'Bash', tool_input: { command: 'git worktree remove ../x' }, cwd: os.tmpdir() }),
      encoding: 'utf8',
    });
    assert.equal(JSON.parse(r.stdout).hookSpecificOutput.permissionDecision, 'deny');
  });

  test("the test runner runs CI's checks one per call in the foreground, under the cargo lock, and reports result lines", () => {
    const { body } = agents['test-runner'];
    assert.match(body, /one (command )?per call/i);
    assert.match(body, /foreground/i);
    assert.match(body, /cargo lock/);
    assert.match(body, /result line/);
    assert.ok(body.includes('.claude/skills/marshell-ship/SKILL.md')); // CI's list lives there, once
  });

  test('marshell-reviewer reviews one high-risk ticket before the merger and grades as AGENTS.md says', () => {
    const { body, keys } = agents['marshell-reviewer'];
    assert.match(keys.description, /high-risk ticket/i);
    assert.match(body, /before the merger/i);
    assert.match(body, /AGENTS\.md/);
  });

  test('a resumed scout, live checker or merger first confirms where it works', () => {
    for (const name of ['scout', 'live-checker', 'merger']) {
      const resumed = agents[name].body.split('\n').find((line) => /resume/i.test(line));
      assert.ok(resumed, name);
      for (const part of ['`git rev-parse --show-toplevel`', '`git branch --show-current`', 'stop and report']) {
        assert.ok(resumed.includes(part), `${name}: ${part}`);
      }
    }
  });
});

describe('MCP servers and guards across every agent file (#261)', () => {
  const agents = allAgents();
  /** The agents whose frontmatter names a server, in mcpServers, tools or disallowedTools. */
  const naming = (server) => Object.keys(agents).filter((name) => agents[name].front.includes(server)).sort();

  test("every agent's MCP server is defined inline, never named bare", () => {
    // Why: an inline server has agent scope and skips disabledMcpjsonServers; a bare name resolves through .mcp.json,
    // whose servers settings disable, so it would start nothing (docs/research/2026-12-01-mcp-disable.md).
    for (const [name, { keys }] of Object.entries(agents)) {
      for (const line of Array.isArray(keys.mcpServers) ? keys.mcpServers : []) {
        if (/^ {2}- /.test(line)) assert.match(line, /^ {2}- [\w-]+:$/, `${name}: ${line.trim()}`);
      }
      assert.ok(typeof keys.mcpServers !== 'string' || keys.mcpServers === '', `${name}: mcpServers written on one line`);
    }
  });

  test('webview appears in no agent but the live checker', () => {
    assert.deepEqual(naming('webview'), ['live-checker']);
  });

  test('context7 and microsoft-learn appear in no agent but the scout and the six builders and two writers', () => {
    const allowed = ['scout', ...Object.keys(AREA_AGENTS)].sort();
    assert.deepEqual(naming('context7'), allowed);
    assert.deepEqual(naming('microsoft-learn'), allowed);
  });

  test('every guard in every agent file fails closed and carries its reason', () => {
    for (const [name, { front }] of Object.entries(agents)) {
      for (const hook of hooksOf(front).filter((h) => h.event === 'PreToolUse')) {
        assert.equal(hook.onFailure, 'block', `${name}: ${hook.command}`);
        assert.match(hook.why ?? '', /^# Why: .{30,}/, `${name}: ${hook.command}`);
      }
    }
  });
});

// ---- the instruction files: the roster table, folder ownership, routing, and the old method gone (#262) -----------

const claudeMd = () => readFileSync(path.join(ROOT, 'CLAUDE.md'), 'utf8').replace(/\r\n/g, '\n');

/** CLAUDE.md's `## Roster` section, from its heading to the next `## ` heading. */
function rosterSection() {
  const text = claudeMd();
  const start = text.indexOf('\n## Roster\n');
  assert.notEqual(start, -1, 'CLAUDE.md has no "## Roster" section');
  const end = text.indexOf('\n## ', start + 1);
  return text.slice(start, end === -1 ? undefined : end);
}

/** The roster table's rows, as { name, model, effort, area }. */
function rosterRows() {
  return rosterSection()
    .split('\n')
    .map((line) => line.match(/^\| `([\w-]+)` \| (\w+), (\w+) \| (.+) \|$/))
    .filter(Boolean)
    .map(([, name, model, effort, area]) => ({ name, model: model.toLowerCase(), effort, area }));
}

/** Each `<folder>/` an ownership text names, with the entries listed after its colon ([] when it names the whole folder). */
function groupsIn(text) {
  return [...text.matchAll(/`([^`\s]+)\/`(?::\s*([^;`]+))?/g)].map(([, dir, names]) => ({
    dir,
    names: (names ?? '')
      .split(',')
      .map((name) => name.trim().replace(/\.$/, ''))
      .filter(Boolean),
  }));
}

/** An entry's name without its extensions, so `review-departures.test.ts` and `.js` are one entry. */
const entryName = (file) => file.split('.')[0];

// The roots whose every entry has one owner (#250, "Areas and ownership"): a folder or a module file, by name.
const OWNED_ROOTS = ['src', 'src/features', 'crates', 'crates/core/src', 'src-tauri/src', 'scripts'];

describe('the instruction files (#262)', () => {
  test('the roster table lists every agent file once, with its model and effort, and no other agent', () => {
    const rows = rosterRows();
    const files = allAgents();
    assert.deepEqual(rows.map((row) => row.name).sort(), Object.keys(files).sort());
    for (const { name, model, effort } of rows) {
      assert.deepEqual([model, effort], [files[name].keys.model, files[name].keys.effort], name);
    }
  });

  test("every folder and module under the areas' roots has exactly one owner, an area or the shared list", () => {
    const shared = rosterSection()
      .split('\n')
      .find((line) => line.startsWith('- **Shared, no owner:**'));
    assert.ok(shared, 'the roster section lists the shared files');
    const owners = new Map();
    const owned = [...rosterRows().map((row) => [row.name, row.area]), ['shared', shared]];
    for (const [owner, text] of owned) {
      for (const { dir, names } of groupsIn(text)) {
        for (const key of names.length ? names.map((name) => `${dir}/${name}`) : [dir]) {
          // A deeper listing (`crates/core/src/server/`: changes) is its own key and wins over its folder's owner.
          assert.ok(!owners.has(key), `${key} is listed for both ${owners.get(key)} and ${owner}`);
          owners.set(key, owner);
          const parent = path.join(ROOT, path.dirname(key));
          const exists = names.length
            ? existsSync(parent) && readdirSync(parent).some((file) => entryName(file) === path.basename(key))
            : existsSync(path.join(ROOT, key));
          assert.ok(exists, `${key} (${owner}) is not in the tree`);
        }
      }
    }
    const missing = [];
    for (const root of OWNED_ROOTS) {
      for (const name of new Set(readdirSync(path.join(ROOT, root)).map(entryName))) {
        const key = `${root}/${name}`;
        // A folder that holds another root (`src/features`, `crates/core`) is drawn by that root's entries.
        if (OWNED_ROOTS.some((other) => other === key || other.startsWith(`${key}/`))) continue;
        if (!owners.has(key)) missing.push(key);
      }
    }
    assert.deepEqual(missing, [], "entries with no owner in CLAUDE.md's roster section");
    // #250's shared list names the main window, the keymap and the shortcuts; the deepest listing decides a file's owner.
    const ownerOf = (file) => {
      const parts = path.posix.dirname(file).split('/');
      for (let key = `${parts.join('/')}/${entryName(path.posix.basename(file))}`; key !== '.'; key = path.posix.dirname(key)) {
        if (owners.has(key)) return owners.get(key);
      }
      return undefined;
    };
    for (const file of ['src/features/window/MainWindow.tsx', 'src/lib/keymap.ts', 'src/lib/appShortcuts.ts']) {
      assert.equal(ownerOf(file), 'shared', file);
    }
    assert.equal(ownerOf('src/features/window/Rail.tsx'), 'shell-builder');
    assert.equal(ownerOf('src/features/shortcuts/ShortcutSheet.tsx'), 'shell-builder');
  });

  test("Ticket routing sits in the Agent skills block, with the comment that keeps it when Matt's setup re-runs", () => {
    const text = claudeMd();
    const block = text.indexOf('\n## Agent skills\n');
    const routing = text.indexOf('\n### Ticket routing\n');
    const next = text.indexOf('\n## ', block + 1);
    assert.ok(block !== -1 && routing > block && (next === -1 || routing < next));
    assert.match(text.slice(routing + 1).split('\n')[1], /^<!-- Why: .*keep this subsection.* -->$/);
  });

  test('the old plan method is gone: no vendored folder, and no setup file names it', () => {
    // Why: #250 replaced superpowers with Matt's chain, tdd, diagnosing-bugs and code-review, so each session loads one
    // method; a stale step would send an agent to a skill or a ledger that no longer exists.
    assert.equal(existsSync(path.join(ROOT, '.claude', 'skills', 'superpowers')), false);
    const files = ['CLAUDE.md', 'AGENTS.md', path.join('.claude', 'settings.json')];
    const walk = (dir) => {
      for (const entry of readdirSync(path.join(ROOT, dir), { withFileTypes: true })) {
        const rel = path.join(dir, entry.name);
        if (entry.isDirectory()) walk(rel);
        // The tests name the old method to prove it gone.
        else if (/\.(md|mjs|json|ps1)$/.test(entry.name) && !entry.name.endsWith('.test.mjs')) files.push(rel);
      }
    };
    for (const dir of ['agents', 'hooks', 'rules']) walk(path.join('.claude', dir));
    for (const skill of ['agy-ask', 'marshell-live-check', 'marshell-ship', 'ticket-loop']) walk(path.join('.claude', 'skills', skill));
    walk(path.join('docs', 'agents'));
    // The one mention left is the old plans folder, which AGENTS.md names as history.
    const named = files.filter((file) =>
      /superpowers(?!\/plans\/)|\bledger|writing-plans|executing-plans/i.test(readFileSync(path.join(ROOT, file), 'utf8')),
    );
    assert.deepEqual(named, []);
  });
});

describe("the shell guard's reach (#270)", () => {
  const shellGuards = () =>
    (settings.hooks?.PreToolUse ?? []).flatMap((group) =>
      group.hooks.filter((hook) => hook.command.includes('.claude/hooks/guard-shell.mjs')).map((hook) => ({ group, hook })),
    );

  test('guard-shell reads Bash, PowerShell and Monitor commands, and fails closed', () => {
    assert.equal(shellGuards().length, 1);
    const { group, hook } = shellGuards()[0];
    // Why Monitor: the lead and general-purpose agents hold it, and it runs a shell command, so S1 to S9 must reach it.
    assert.deepEqual(group.matcher.split('|').sort(), ['Bash', 'Monitor', 'PowerShell']);
    assert.equal(hook.onFailure, 'block');
  });

  test("the Read tool is denied each sign-in file S4 refuses in the shell", () => {
    // Why: S4 covers only shell commands; these entries keep the Read tool off the same files.
    const deny = settings.permissions?.deny ?? [];
    for (const file of ['~/.claude/.credentials.json', '~/.codex/auth.json', '~/.gemini/oauth_creds.json', '~/.qwen/oauth_creds.json']) {
      assert.ok(deny.includes(`Read(${file})`), file);
    }
  });
});

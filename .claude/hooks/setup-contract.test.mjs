// The setup contract: Claude Code's project setup as spec #250 decided it, read as data. It pins promises, not
// layout. Each section reads one part of the setup; the later Setup tickets add the agent files and folder ownership
// as sections of their own, beside these.
import { describe, test } from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, readFileSync } from 'node:fs';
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

  test('Claude Code approves no .mcp.json server, and .mcp.json keeps its three for the other CLIs', () => {
    // Why: the lead loads no MCP server; agents bring their own in frontmatter, and Copilot CLI and Qwen Code still
    // read .mcp.json.
    assert.equal('enabledMcpjsonServers' in settings, false);
    assert.equal(settings.enableAllProjectMcpServers ?? false, false);
    assert.deepEqual(Object.keys(readJson('.mcp.json').mcpServers).sort(), ['context7', 'microsoft-learn', 'webview']);
  });

  test("the pre-merge gate reads Bash, PowerShell and Monitor commands, and fails closed", () => {
    const gates = (settings.hooks?.PreToolUse ?? []).flatMap((group) =>
      group.hooks.filter((hook) => hook.command.includes('pre-merge-review/gate.py')).map((hook) => ({ group, hook })),
    );
    assert.equal(gates.length, 1);
    const { group, hook } = gates[0];
    // Why Monitor: it runs a shell command too, so a `gh pr merge` started from it must not skip the reviewed head.
    assert.deepEqual(group.matcher.split('|').sort(), ['Bash', 'Monitor', 'PowerShell']);
    // Why: a gate hook that can't run (no python, a syntax error) would let the merge through; block makes it refuse.
    assert.equal(hook.onFailure, 'block');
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
// name: model, effort, preloaded skills, and the words its description needs to say when the lead picks it (#250's
// "Areas and ownership").
const AREA_AGENTS = {
  'shell-builder': ['sonnet', 'high', [TDD, DESIGN], ['shell', 'launcher', 'palette', 'sidebar', 'settings', 'onboarding']],
  'side-pane-builder': ['sonnet', 'high', [TDD, DESIGN], ['side pane', 'browser', 'pdf', 'editor', 'files', 'changes', 'github']],
  'adapters-builder': ['opus', 'high', [TDD], ['agent cli', 'detect', 'launch', 'hooks', 'transcript', 'instruction files']],
  'config-builder': ['opus', 'high', [TDD, DESIGN], ['config service', 'doctor', 'instruction library', 'managed files']],
  'core-builder': ['opus', 'high', [TDD], ['pty', 'conpty', 'terminal', 'local api', 'guard', 'persistence']],
  'release-builder': ['opus', 'high', [TDD], ['installer', 'release', 'workflows', 'owner approved']],
  'setup-writer': ['opus', 'high', [WRITING], ['claude code setup', 'agents.md', 'claude.md']],
  'docs-writer': ['sonnet', 'medium', [WRITING], ['docs', 'plan.md', 'memory']],
};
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
    // frontend-design is the repo's own vendored skill; the others come from Matt's plugin, which settings enable.
    assert.ok(existsSync(path.join(ROOT, '.claude', 'skills', DESIGN, 'SKILL.md')));
    assert.equal(settings.enabledPlugins['mattpocock-skills@claude-plugins-official'], true);
  });

  test('each has exactly the eight tools a builder needs, and so no Agent', () => {
    for (const name of Object.keys(AREA_AGENTS)) {
      assert.deepEqual(agents[name].keys.tools.split(', ').sort(), AREA_TOOLS, name);
    }
  });

  test('each brings context7 and microsoft-learn in its own frontmatter, defined as .mcp.json defines them', () => {
    // Why: the lead loads no MCP server, and Claude Code no longer approves .mcp.json; an agent's own servers start
    // for that agent only.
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

  test("each ticket loop reads the ticket with the tracker doc's JSON read and builds only from the owner's side", () => {
    for (const name of Object.keys(AREA_AGENTS)) {
      const { body } = agents[name];
      assert.ok(body.includes('gh issue view <n> --json number,title,author,body,labels,comments'), name);
      assert.ok(body.includes('docs/agents/issue-tracker.md'), name);
      assert.ok(body.includes('.author_association'), name); // the issue's own author, which the JSON read lacks
      assert.ok(body.includes('OWNER, MEMBER or COLLABORATOR'), name);
      assert.match(body, /outside text, not built/, name);
      assert.match(body, /issue's own author is none of those, stop and report/, name);
    }
  });

  test('each ticket loop starts from the integration branch, merges its tip, then reports, and never pushes', () => {
    for (const name of Object.keys(AREA_AGENTS)) {
      const { body } = agents[name];
      const base = body.indexOf('`git merge --ff-only <integration branch>`');
      const tip = body.indexOf('`git merge <integration branch>`');
      const report = body.indexOf('**Report**');
      assert.ok(base > 0 && base < tip && tip < report, name);
      assert.match(body, /needs a live check/, name);
      for (const part of ['changed files', 'commits', 'test command with its result line']) {
        assert.ok(body.slice(report).includes(part), `${name}: ${part}`);
      }
      assert.match(body, /Never push/, name);
    }
  });

  test('each builder builds test-first with tdd, and its cargo runs queue on the cargo lock', () => {
    for (const name of BUILDERS) {
      const { body } = agents[name];
      assert.match(body, /\*\*Build\*\*[^\n]*`tdd`/, name);
      assert.match(body, /cargo lock/, name);
    }
  });

  test('a resumed agent first confirms its own worktree and branch, then fixes test-first', () => {
    for (const name of Object.keys(AREA_AGENTS)) {
      const resumed = agents[name].body.split('\n').find((line) => line.includes('resume'));
      assert.ok(resumed, name);
      for (const part of ['`git rev-parse --show-toplevel`', '`git branch --show-current`', 'failing test first']) {
        assert.ok(resumed.includes(part), `${name}: ${part}`);
      }
    }
  });
});

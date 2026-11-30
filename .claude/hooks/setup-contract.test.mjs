// The setup contract: Claude Code's project setup as spec #250 decided it, read as data. It pins promises, not
// layout. Each section reads one part of the setup; the later Setup tickets add the agent files and folder ownership
// as sections of their own, beside these.
import { describe, test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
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

  test("an agent's worktree starts from the lead's current head", () => {
    // Why: without it an isolated agent's worktree starts at the default branch, not at the integration branch's tip.
    assert.deepEqual(settings.worktree, { baseRef: 'head' });
  });
});

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, mkdtempSync, mkdirSync, writeFileSync, rmSync, realpathSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const hook = path.join(path.dirname(fileURLToPath(import.meta.url)), 'session-start.mjs');

// Why: the machine's global config (its excludes file, its identity) would change what the scratch repos commit and
// what the hook reports, so the tests' own git reads none: a global file and an XDG folder (the default excludes
// file's) that never exist, and no system file.
const NO_GLOBAL = {
  GIT_CONFIG_GLOBAL: path.join(tmpdir(), 'ss-hook-no-global-gitconfig'),
  XDG_CONFIG_HOME: path.join(tmpdir(), 'ss-hook-no-xdg-config'),
  GIT_CONFIG_NOSYSTEM: '1',
};

function git(cwd, ...args) {
  const r = spawnSync('git', ['-c', 'user.name=t', '-c', 'user.email=t@t', '-C', cwd, ...args], {
    encoding: 'utf8',
    env: { ...process.env, ...NO_GLOBAL },
  });
  assert.equal(r.status, 0, r.stderr);
  return r.stdout;
}

/**
 * A scratch root holding a one-commit repo (`dir`, on branch work, with its own commit identity) and a scratch home
 * (`home`), passed to `fn`; the root is removed afterwards.
 */
function withRepo(fn) {
  const root = realpathSync.native(mkdtempSync(path.join(tmpdir(), 'ss-hook-')));
  const dir = path.join(root, 'repo');
  const home = path.join(root, 'home');
  mkdirSync(dir);
  mkdirSync(home);
  try {
    git(dir, 'init', '-q', '-b', 'work');
    git(dir, 'config', 'user.name', 't');
    git(dir, 'config', 'user.email', 't@t');
    writeFileSync(path.join(dir, 'a.txt'), 'a\n');
    git(dir, 'add', '.');
    git(dir, 'commit', '-q', '-m', 'init');
    return fn({ root, dir, home });
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

const ISOLATED =
  /^(HOME|USERPROFILE|CLAUDE_CONFIG_DIR|GIT_CONFIG_GLOBAL|GIT_CONFIG_NOSYSTEM|XDG_CONFIG_HOME|SESSION_NOTE_OPTIONAL_MS)$/i;

/** The hook's env: the real one with the home, git's global config and the system config moved to scratch. */
function envFor(home, extra = {}) {
  const base = Object.fromEntries(Object.entries(process.env).filter(([k]) => !ISOLATED.test(k)));
  return { ...base, HOME: home, USERPROFILE: home, GIT_CONFIG_GLOBAL: path.join(home, '.gitconfig'), GIT_CONFIG_NOSYSTEM: '1', ...extra };
}

function run(cwd, home, extra) {
  const r = spawnSync(process.execPath, [hook], {
    input: JSON.stringify({ cwd, hook_event_name: 'SessionStart' }),
    encoding: 'utf8',
    env: home ? envFor(home, extra) : process.env,
  });
  assert.equal(r.status, 0);
  return r.stdout;
}

function context(stdout) {
  const o = JSON.parse(stdout);
  assert.equal(o.hookSpecificOutput.hookEventName, 'SessionStart');
  return o.hookSpecificOutput.additionalContext;
}

test('the_note_is_the_branch_and_its_uncommitted_files', () => {
  withRepo(({ dir, home }) => {
    writeFileSync(path.join(dir, 'b.txt'), 'b\n');
    assert.equal(context(run(dir, home)), 'Branch work, 1 uncommitted files.');
  });
});

test('a_plan_ledger_left_from_the_old_method_adds_nothing', () => {
  // Why: #250 removed the superpowers method; its gitignored ledgers can outlive it in a checkout or a worktree, and
  // the note must not send a resumed session back to them.
  withRepo(({ dir, home }) => {
    writeFileSync(path.join(dir, '.gitignore'), '.superpowers/\n');
    git(dir, 'add', '.');
    git(dir, 'commit', '-q', '-m', 'ignore');
    const ledger = '# SDD ledger — plan: docs/p.md\nTask 1: complete (a)\n';
    for (const root of [dir, path.join(dir, '.claude', 'worktrees', 'w')]) {
      mkdirSync(path.join(root, '.superpowers', 'sdd', 'p'), { recursive: true });
      writeFileSync(path.join(root, '.superpowers', 'sdd', 'p', 'progress.md'), ledger);
    }
    assert.equal(context(run(dir, home)), 'Branch work, 0 uncommitted files.');
  });
});

test('fails_open_outside_git', () => {
  const dir = realpathSync.native(mkdtempSync(path.join(tmpdir(), 'ss-hook-nogit-')));
  try {
    assert.equal(run(dir), '');
    const bad = spawnSync(process.execPath, [hook], { input: 'not json', encoding: 'utf8' });
    assert.equal(bad.status, 0);
    assert.equal(bad.stdout, '');
    const empty = spawnSync(process.execPath, [hook], { input: '', encoding: 'utf8' });
    assert.equal(empty.status, 0);
    assert.equal(empty.stdout, '');
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

const SWITCHES_OFF = '{ "syncClaudeAiSkills": false, "syncClaudeAiPlugins": false }\n';

function claudeSettings(dir, local, settings = {}) {
  mkdirSync(path.join(dir, '.claude'), { recursive: true });
  writeFileSync(path.join(dir, '.claude', 'settings.json'), `${JSON.stringify(settings)}\n`);
  if (local !== undefined) writeFileSync(path.join(dir, '.claude', 'settings.local.json'), local);
}

test('warns_when_local_settings_lack_both_switches', () => {
  withRepo(({ dir, home }) => {
    claudeSettings(dir);
    const ctx = context(run(dir, home));
    assert.match(
      ctx,
      /\.claude\/settings\.local\.json lacks "syncClaudeAiSkills": false and "syncClaudeAiPlugins": false, so claude\.ai's synced skills or plugins load here \(CLAUDE\.md, Worktrees\)\./,
    );
  });
});

test('warns_about_only_the_missing_switch', () => {
  withRepo(({ dir, home }) => {
    claudeSettings(dir, '﻿{ "outputStyle": "default", "syncClaudeAiSkills": false, "syncClaudeAiPlugins": true }\n');
    const ctx = context(run(dir, home));
    assert.match(ctx, /lacks "syncClaudeAiPlugins": false, so/);
    assert.doesNotMatch(ctx, /"syncClaudeAiSkills": false/);
  });
});

test('quiet_when_both_switches_are_off', () => {
  withRepo(({ dir, home }) => {
    claudeSettings(dir, SWITCHES_OFF);
    const ctx = context(run(dir, home));
    assert.doesNotMatch(ctx, /settings\.local\.json/);
    assert.equal(ctx.split('\n').length, 1);
  });
});

test('warns_when_local_settings_are_not_json', () => {
  withRepo(({ dir, home }) => {
    claudeSettings(dir, '{ not json');
    const ctx = context(run(dir, home));
    assert.match(ctx, /lacks "syncClaudeAiSkills": false and "syncClaudeAiPlugins": false/);
  });
});

test('names_a_detached_head', () => {
  withRepo(({ dir, home }) => {
    git(dir, 'checkout', '-q', '--detach');
    const ctx = context(run(dir, home));
    assert.match(ctx, /^Detached HEAD at [0-9a-f]{7,}, not on a branch, 0 uncommitted files\./);
  });
});

test('says_unknown_when_git_cannot_run', () => {
  withRepo(({ dir, home }) => {
    // No PATH, so the hook's `git` calls fail as a timeout would: the note says unknown, never "0 uncommitted files",
    // and claims nothing about the commit identity it couldn't read.
    const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => k.toLowerCase() !== 'path'));
    const r = spawnSync(process.execPath, [hook], {
      input: JSON.stringify({ cwd: dir, hook_event_name: 'SessionStart' }),
      encoding: 'utf8',
      env: { ...env, ...envFor(home), PATH: '' },
    });
    assert.equal(r.status, 0);
    assert.equal(context(r.stdout), 'Branch unknown, uncommitted files unknown.');
  });
});

// ---- the pre-merge gate (#267) ------------------------------------------------------------------------------------

const GATE = 'python -I -S ~/.claude/skills/pre-merge-review/gate.py check';
const WIRED = { hooks: { PreToolUse: [{ matcher: 'Bash|PowerShell|Monitor', hooks: [{ type: 'command', command: GATE, onFailure: 'block' }] }] } };

function installGate(home) {
  const dir = path.join(home, '.claude', 'skills', 'pre-merge-review');
  mkdirSync(dir, { recursive: true });
  writeFileSync(path.join(dir, 'gate.py'), 'import sys\nsys.exit(0)\n');
  return path.join(dir, 'gate.py');
}

/** A PATH holding only a folder with git in it and no python, or null when this machine has none. */
function pathWithoutPython() {
  const exe = process.platform === 'win32' ? '.exe' : '';
  const dir = (process.env.PATH ?? process.env.Path ?? '')
    .split(path.delimiter)
    .find((d) => d && existsSync(path.join(d, `git${exe}`)) && !existsSync(path.join(d, `python${exe}`)));
  return dir ?? null;
}

const gateLine = (ctx) => ctx.split('\n').find((l) => l.startsWith('The pre-merge gate'));

test('the_gate_note_goes_once_python_and_the_gate_script_are_there', () => {
  withRepo(({ dir, home }) => {
    claudeSettings(dir, SWITCHES_OFF, WIRED);
    assert.ok(gateLine(context(run(dir, home))));
    installGate(home);
    assert.equal(context(run(dir, home)), 'Branch work, 1 uncommitted files.');
  });
});

test('names_a_missing_gate_script_and_says_every_shell_call_is_refused', () => {
  withRepo(({ dir, home }) => {
    claudeSettings(dir, SWITCHES_OFF, WIRED);
    const ctx = context(run(dir, home));
    const script = path.join(home, '.claude', 'skills', 'pre-merge-review', 'gate.py');
    const line = gateLine(ctx);
    assert.ok(line, ctx);
    assert.ok(line.includes(`${script} is missing`), line);
    assert.match(line, /every shell call is refused/);
    assert.doesNotMatch(line, /python/);
  });
});

test('names_python_when_it_is_not_found', (t) => {
  const only = pathWithoutPython();
  if (!only) return t.skip('no folder with git and without python on PATH');
  withRepo(({ dir, home }) => {
    claudeSettings(dir, SWITCHES_OFF, WIRED);
    installGate(home);
    const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => k.toLowerCase() !== 'path'));
    const r = spawnSync(process.execPath, [hook], {
      input: JSON.stringify({ cwd: dir, hook_event_name: 'SessionStart' }),
      encoding: 'utf8',
      env: { ...env, ...envFor(home), PATH: only },
    });
    const ctx = context(r.stdout);
    assert.match(ctx, /^Branch work, 1 uncommitted files\.\nThe pre-merge gate can't run: python doesn't start \(ENOENT\)\./);
    assert.doesNotMatch(ctx, /gate\.py is missing/);
  });
});

test('no_gate_note_where_settings_do_not_wire_the_gate', () => {
  withRepo(({ dir, home }) => {
    claudeSettings(dir, SWITCHES_OFF, WIRED);
    assert.ok(gateLine(context(run(dir, home))));
    claudeSettings(dir, SWITCHES_OFF, { hooks: {} });
    assert.equal(context(run(dir, home)), 'Branch work, 1 uncommitted files.');
  });
});

// ---- the commit identity (#267) -----------------------------------------------------------------------------------

test('warns_when_the_clone_has_no_commit_identity', () => {
  withRepo(({ dir, home }) => {
    git(dir, 'config', '--unset', 'user.name');
    git(dir, 'config', '--unset', 'user.email');
    const ctx = context(run(dir, home));
    assert.match(
      ctx,
      /\nThis clone has no commit identity: git config user\.name and user\.email resolve empty, so every commit here fails\./,
    );
  });
});

test('names_only_the_identity_part_that_is_empty', () => {
  withRepo(({ dir, home }) => {
    git(dir, 'config', 'user.email', '');
    const ctx = context(run(dir, home));
    assert.match(ctx, /no commit identity: git config user\.email resolves empty/);
    assert.doesNotMatch(ctx, /user\.name/);
  });
});

test('an_identity_from_the_global_config_counts', () => {
  withRepo(({ dir, home }) => {
    git(dir, 'config', '--unset', 'user.name');
    git(dir, 'config', '--unset', 'user.email');
    assert.match(context(run(dir, home)), /no commit identity/);
    writeFileSync(path.join(home, '.gitconfig'), '[user]\n\tname = g\n\temail = g@g\n');
    assert.equal(context(run(dir, home)), 'Branch work, 0 uncommitted files.');
  });
});

// ---- Matt's plugin (#267) -----------------------------------------------------------------------------------------

const MATT = 'mattpocock-skills@claude-plugins-official';
const ENABLED = { enabledPlugins: { [MATT]: true } };

function pluginRecord(home, entries) {
  const dir = path.join(home, '.claude', 'plugins');
  mkdirSync(dir, { recursive: true });
  writeFileSync(path.join(dir, 'installed_plugins.json'), JSON.stringify({ version: 2, plugins: { [MATT]: entries } }));
}

const projectEntry = (projectPath) => ({ scope: 'project', projectPath, installPath: 'x', version: '1.3.1' });
const pluginLine = (ctx) => ctx.split('\n').find((l) => l.includes(MATT));

test('warns_when_no_plugins_record_exists', () => {
  withRepo(({ dir, home }) => {
    claudeSettings(dir, SWITCHES_OFF, ENABLED);
    const line = pluginLine(context(run(dir, home)));
    assert.ok(line);
    assert.ok(line.includes(`has no project-scope install for this clone's main checkout, ${dir},`), line);
    // Why: DEVELOPING.md's per-clone step is the one source for the fix; a command copied here would drift from it.
    assert.ok(line.endsWith("docs/DEVELOPING.md's setup steps install it once per clone (step 7), then start a new session."), line);
    assert.doesNotMatch(line, /claude plugin install|install\.cmd/);
  });
});

test('quiet_when_the_record_has_this_clones_project_entry', () => {
  withRepo(({ dir, home }) => {
    claudeSettings(dir, SWITCHES_OFF, ENABLED);
    pluginRecord(home, [projectEntry(path.join(path.dirname(dir), 'other'))]);
    assert.ok(pluginLine(context(run(dir, home))));
    // Spelled with the other case and slashes, as a record written from another shell can be.
    const spelled = process.platform === 'win32' ? dir.toLowerCase().replace(/\\/g, '/') : dir;
    pluginRecord(home, [projectEntry(path.join(path.dirname(dir), 'other')), projectEntry(spelled)]);
    assert.equal(context(run(dir, home)), 'Branch work, 1 uncommitted files.');
  });
});

test('warns_when_the_record_has_only_other_clones_or_other_scopes', () => {
  withRepo(({ dir, home }) => {
    claudeSettings(dir, SWITCHES_OFF, ENABLED);
    pluginRecord(home, [projectEntry(path.join(path.dirname(dir), 'other')), { scope: 'local', projectPath: dir, installPath: 'x' }]);
    assert.ok(pluginLine(context(run(dir, home))));
  });
});

test('a_linked_worktree_checks_its_main_checkout', () => {
  withRepo(({ root, dir, home }) => {
    claudeSettings(dir, SWITCHES_OFF, ENABLED);
    git(dir, 'add', '.');
    git(dir, 'commit', '-q', '-m', 'settings');
    const tree = path.join(root, 'tree');
    git(dir, 'worktree', 'add', '-q', '-b', 'side', tree);
    pluginRecord(home, [projectEntry(tree)]);
    const line = pluginLine(context(run(tree, home)));
    assert.ok(line && line.includes(`main checkout, ${dir},`), line);
    pluginRecord(home, [projectEntry(dir)]);
    assert.equal(context(run(tree, home)), 'Branch side, 0 uncommitted files.');
  });
});

test('no_plugin_note_where_settings_do_not_enable_the_plugin', () => {
  withRepo(({ dir, home }) => {
    claudeSettings(dir, SWITCHES_OFF, ENABLED);
    assert.ok(pluginLine(context(run(dir, home))));
    claudeSettings(dir, SWITCHES_OFF, { enabledPlugins: { [MATT]: false } });
    assert.equal(context(run(dir, home)), 'Branch work, 1 uncommitted files.');
  });
});

test('the_plugins_record_is_read_from_CLAUDE_CONFIG_DIR_when_it_is_set', () => {
  // Why: a session with CLAUDE_CONFIG_DIR set (a scratch session) keeps its plugins record there, not under ~/.claude.
  withRepo(({ root, dir, home }) => {
    claudeSettings(dir, SWITCHES_OFF, ENABLED);
    pluginRecord(home, [projectEntry(path.join(root, 'other'))]);
    const config = path.join(root, 'config');
    mkdirSync(path.join(config, 'plugins'), { recursive: true });
    const record = { version: 2, plugins: { [MATT]: [projectEntry(dir)] } };
    writeFileSync(path.join(config, 'plugins', 'installed_plugins.json'), JSON.stringify(record));
    assert.equal(context(run(dir, home, { CLAUDE_CONFIG_DIR: config })), 'Branch work, 1 uncommitted files.');
    // A blank value counts as unset: the home record decides.
    assert.ok(pluginLine(context(run(dir, home, { CLAUDE_CONFIG_DIR: ' ' }))));
  });
});

test('the_optional_checks_are_skipped_once_the_budget_is_spent_and_the_branch_line_still_comes', () => {
  // Why: the hook has 5 s, and a note cut off by the timeout loses the branch line too; past the threshold the gate,
  // identity and plugin checks give way.
  withRepo(({ dir, home }) => {
    claudeSettings(dir, SWITCHES_OFF, { ...WIRED, ...ENABLED });
    git(dir, 'config', '--unset', 'user.name');
    const full = context(run(dir, home)).split('\n');
    assert.equal(full.length, 4, full.join('\n')); // the branch line, the gate, the identity and the plugin
    assert.equal(context(run(dir, home, { SESSION_NOTE_OPTIONAL_MS: '0' })), 'Branch work, 1 uncommitted files.');
  });
});

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, mkdirSync, writeFileSync, rmSync, realpathSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const hook = path.join(path.dirname(fileURLToPath(import.meta.url)), 'session-start.mjs');

function git(cwd, ...args) {
  const r = spawnSync('git', ['-c', 'user.name=t', '-c', 'user.email=t@t', '-C', cwd, ...args], {
    encoding: 'utf8',
  });
  assert.equal(r.status, 0, r.stderr);
  return r.stdout;
}

function makeRepo() {
  const dir = realpathSync.native(mkdtempSync(path.join(tmpdir(), 'ss-hook-')));
  git(dir, 'init', '-q', '-b', 'work');
  writeFileSync(path.join(dir, 'a.txt'), 'a\n');
  writeFileSync(path.join(dir, '.gitignore'), '.superpowers/\n');
  git(dir, 'add', '.');
  git(dir, 'commit', '-q', '-m', 'init');
  return dir;
}

function ledger(dir, name, body) {
  const d = path.join(dir, '.superpowers', 'sdd', name);
  mkdirSync(d, { recursive: true });
  writeFileSync(path.join(d, 'progress.md'), body);
}

function run(cwd) {
  const r = spawnSync(process.execPath, [hook], {
    input: JSON.stringify({ cwd, hook_event_name: 'SessionStart' }),
    encoding: 'utf8',
  });
  assert.equal(r.status, 0);
  return r.stdout;
}

function context(stdout) {
  const o = JSON.parse(stdout);
  assert.equal(o.hookSpecificOutput.hookEventName, 'SessionStart');
  return o.hookSpecificOutput.additionalContext;
}

test('prints_branch_and_ledger_tail', () => {
  const dir = makeRepo();
  try {
    writeFileSync(path.join(dir, 'b.txt'), 'b\n');
    ledger(
      dir,
      'plan-x',
      '# SDD ledger — plan: docs/superpowers/plans/2026-10-23-plan-x.md\nTask 1: complete (abc)\nnotes\nTask 2: complete (def123)\nruling: something\n',
    );
    const ctx = context(run(dir));
    assert.match(ctx, /^Branch work, 1 uncommitted files\./);
    assert.match(ctx, /Ledger \.superpowers\/sdd\/plan-x\/progress\.md: plan 2026-10-23-plan-x\.md;/);
    assert.match(ctx, /last: Task 2: complete \(def123\)/);
    assert.match(ctx, /next: Task 3\./);
    assert.doesNotMatch(ctx, /ruling: something/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('next_is_the_first_task_without_a_complete_line', () => {
  const dir = makeRepo();
  try {
    const head = '# SDD ledger — plan: docs/superpowers/plans/p.md\n';
    ledger(dir, 'gap', `${head}Task 1: complete (a)\nTask 3: complete (c)\nTask 4: complete (d)\n`);
    ledger(dir, 'shuffled', `${head}Task 1: complete (a)\nTask 3: complete (c)\nTask 4: complete (d)\nTask 2: complete (b)\n`);
    const ctx = context(run(dir));
    assert.match(ctx, /sdd\/gap\/progress\.md: plan p\.md; done: Tasks 1, 3, 4; last: Task 4: complete \(d\); next: Task 2\./);
    assert.match(ctx, /sdd\/shuffled\/progress\.md: plan p\.md; done: Tasks 1, 2, 3, 4; last: Task 2: complete \(b\); next: Task 5\./);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('silent_without_ledger_beyond_branch', () => {
  const dir = makeRepo();
  try {
    const ctx = context(run(dir));
    assert.equal(ctx.split('\n').length, 1);
    assert.equal(ctx, 'Branch work, 0 uncommitted files.');
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('worktree_shows_only_its_own_ledgers', () => {
  const dir = makeRepo();
  try {
    const wt = path.join(dir, '.claude', 'worktrees', 'wt');
    git(dir, 'worktree', 'add', '-q', '-b', 'wt', wt);
    ledger(dir, 'main-plan', '# SDD ledger — plan: plans/main-plan.md\n');
    const other = path.join(dir, '.claude', 'worktrees', 'other');
    git(dir, 'worktree', 'add', '-q', '-b', 'other', other);
    ledger(wt, 'wt-plan', '# SDD ledger — plan: plans/wt-plan.md\n');
    ledger(other, 'other-plan', '# SDD ledger — plan: plans/other-plan.md\n');
    const fromMain = context(run(dir));
    assert.match(fromMain, /plan main-plan\.md/);
    assert.match(fromMain, /plan wt-plan\.md/);
    assert.match(fromMain, /plan other-plan\.md/);
    const fromWt = context(run(wt));
    assert.match(fromWt, /^Branch wt,/);
    assert.match(fromWt, /plan wt-plan\.md/);
    assert.doesNotMatch(fromWt, /main-plan|other-plan/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('caps_at_15_lines', () => {
  const dir = makeRepo();
  try {
    for (let i = 0; i < 20; i++) {
      ledger(dir, `p${String(i).padStart(2, '0')}`, `# SDD ledger — plan: plans/p${i}.md\nTask 1: complete (x)\n`);
    }
    const ctx = context(run(dir));
    assert.equal(ctx.split('\n').length, 15);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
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

function claudeSettings(dir, local) {
  mkdirSync(path.join(dir, '.claude'), { recursive: true });
  writeFileSync(path.join(dir, '.claude', 'settings.json'), '{}\n');
  if (local !== undefined) writeFileSync(path.join(dir, '.claude', 'settings.local.json'), local);
}

test('warns_when_local_settings_lack_both_switches', () => {
  const dir = makeRepo();
  try {
    claudeSettings(dir);
    const ctx = context(run(dir));
    assert.match(
      ctx,
      /\.claude\/settings\.local\.json lacks "syncClaudeAiSkills": false and "syncClaudeAiPlugins": false, so claude\.ai's synced skills or plugins load here \(CLAUDE\.md, Worktrees\)\./,
    );
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('warns_about_only_the_missing_switch', () => {
  const dir = makeRepo();
  try {
    claudeSettings(dir, '\uFEFF{ "outputStyle": "default", "syncClaudeAiSkills": false, "syncClaudeAiPlugins": true }\n');
    const ctx = context(run(dir));
    assert.match(ctx, /lacks "syncClaudeAiPlugins": false, so/);
    assert.doesNotMatch(ctx, /"syncClaudeAiSkills": false/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('quiet_when_both_switches_are_off', () => {
  const dir = makeRepo();
  try {
    claudeSettings(dir, '{ "syncClaudeAiSkills": false, "syncClaudeAiPlugins": false }\n');
    const ctx = context(run(dir));
    assert.doesNotMatch(ctx, /settings\.local\.json/);
    assert.equal(ctx.split('\n').length, 1);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('warns_when_local_settings_are_not_json', () => {
  const dir = makeRepo();
  try {
    claudeSettings(dir, '{ not json');
    const ctx = context(run(dir));
    assert.match(ctx, /lacks "syncClaudeAiSkills": false and "syncClaudeAiPlugins": false/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('names_a_detached_head', () => {
  const dir = makeRepo();
  try {
    git(dir, 'checkout', '-q', '--detach');
    const ctx = context(run(dir));
    assert.match(ctx, /^Detached HEAD at [0-9a-f]{7,}, not on a branch, 0 uncommitted files\./);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('says_unknown_when_git_cannot_run', () => {
  const dir = makeRepo();
  try {
    // No PATH, so the hook's `git` calls fail as a timeout would: the note says unknown, never "0 uncommitted files".
    const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => k.toLowerCase() !== 'path'));
    const r = spawnSync(process.execPath, [hook], {
      input: JSON.stringify({ cwd: dir, hook_event_name: 'SessionStart' }),
      encoding: 'utf8',
      env: { ...env, PATH: '' },
    });
    assert.equal(r.status, 0);
    assert.equal(context(r.stdout), 'Branch unknown, uncommitted files unknown.');
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('a_quoted_task_line_is_not_a_finished_task', () => {
  const dir = makeRepo();
  try {
    ledger(
      dir,
      'quoted',
      '# SDD ledger — plan: docs/p.md\nTask 1: complete (commits a..b, tests: x → ok)\nRuling: keep Task 2: complete as recorded before the rebase\nSubtask 3: complete\n',
    );
    const ctx = context(run(dir));
    assert.match(ctx, /plan p\.md; done: Tasks 1; last: Task 1: complete \(commits a\.\.b, tests: x → ok\); next: Task 2\./);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('the_checkouts_own_ledger_survives_the_line_cap', () => {
  const dir = makeRepo();
  try {
    for (let i = 0; i < 16; i++) ledger(path.join(dir, '.claude', 'worktrees', `w${String(i).padStart(2, '0')}`), 'p', '# SDD ledger — plan: p.md\n');
    ledger(dir, 'mine', '# SDD ledger — plan: docs/mine.md\nTask 1: complete (m)\n');
    const ctx = context(run(dir));
    assert.equal(ctx.split('\n').length, 15);
    assert.match(ctx.split('\n')[1], /^Ledger \.superpowers\/sdd\/mine\/progress\.md: plan mine\.md;/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('a_finished_plan_has_no_next_task', () => {
  const dir = makeRepo();
  try {
    mkdirSync(path.join(dir, 'docs'), { recursive: true });
    writeFileSync(path.join(dir, 'docs', 'done.md'), '# Plan\n\n### Task 1: a\n\n### Task 2: b\n');
    writeFileSync(path.join(dir, 'docs', 'half.md'), '# Plan\n\n### Task 1: a\n\n### Task 2: b\n\n### Task 3: c\n');
    ledger(dir, 'done', '# SDD ledger — plan: docs/done.md\nTask 1: complete (a)\nTask 2: complete (b)\n');
    ledger(dir, 'half', '# SDD ledger — plan: docs/half.md\nTask 1: complete (a)\nTask 2: complete (b)\n');
    const ctx = context(run(dir));
    assert.match(ctx, /plan done\.md; done: Tasks 1, 2; last: Task 2: complete \(b\); all 2 tasks complete; next: the final review\./);
    assert.match(ctx, /plan half\.md; done: Tasks 1, 2; last: Task 2: complete \(b\); next: Task 3\./);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('a_plan_path_with_spaces_keeps_its_file_name', () => {
  const dir = makeRepo();
  try {
    ledger(dir, 'spaced', '# SDD ledger — plan: C:/Users/Home Office/x/2026-11-28-plan.md\nTask 1: complete (c)\n');
    const ctx = context(run(dir));
    assert.match(ctx, /plan 2026-11-28-plan\.md;/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

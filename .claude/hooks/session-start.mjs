// SessionStart hook: tells a resuming session which branch it is on, how many files are uncommitted, and whether the
// local settings lack the two switches below. Plain Node, no dependencies. Fails open: any error exits 0 with no output.
import { readFileSync, existsSync, realpathSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import path from 'node:path';

// The hook's own budget is 5 s, and up to three git calls run one after another: 400 + 400 + 2000 ms at most.
// A call that fails or times out returns null, and the note then says "unknown" rather than guessing.
// windowsHide: no console window flashes up or takes focus on Windows.
function git(cwd, args, timeout = 400) {
  const r = spawnSync('git', ['-C', cwd, ...args], { encoding: 'utf8', timeout, windowsHide: true });
  if (r.error || r.status !== 0) return null;
  return r.stdout;
}

function findCheckout(start) {
  let dir = start;
  for (;;) {
    if (existsSync(path.join(dir, '.git'))) return dir;
    const up = path.dirname(dir);
    if (up === dir) return null;
    dir = up;
  }
}

// The two switches that hide claude.ai's synced skills and plugins are read only from the untracked
// .claude/settings.local.json, so a new clone or worktree can lack them without a sign (CLAUDE.md, Worktrees).
// Checked only where the checkout has Claude Code project settings.
const LOCAL_SWITCHES = ['syncClaudeAiSkills', 'syncClaudeAiPlugins'];

function localSettingsWarning(root) {
  if (!existsSync(path.join(root, '.claude', 'settings.json'))) return null;
  let local = null;
  try {
    local = JSON.parse(readFileSync(path.join(root, '.claude', 'settings.local.json'), 'utf8').replace(/^\uFEFF/, ''));
  } catch {
    local = null;
  }
  const missing = LOCAL_SWITCHES.filter((k) => !(local && typeof local === 'object' && local[k] === false));
  if (missing.length === 0) return null;
  const keys = missing.map((k) => `"${k}": false`).join(' and ');
  return `.claude/settings.local.json lacks ${keys}, so claude.ai's synced skills or plugins load here (CLAUDE.md, Worktrees).`;
}

function main() {
  const raw = readFileSync(0, 'utf8');
  const input = JSON.parse(raw);
  if (!input || typeof input.cwd !== 'string' || input.cwd === '') return;
  const cwd = realpathSync.native(input.cwd);
  const root = findCheckout(cwd);
  if (!root) return;

  // A detached HEAD (a PR review leaves one) is named as such, so a resumed session doesn't commit on it unknowingly.
  const current = git(cwd, ['branch', '--show-current']);
  let where;
  if (current === null) where = 'Branch unknown';
  else if (current.trim() !== '') where = `Branch ${current.trim()}`;
  else {
    const sha = (git(cwd, ['rev-parse', '--short', 'HEAD']) ?? '').trim();
    where = sha ? `Detached HEAD at ${sha}, not on a branch` : 'Detached HEAD, not on a branch';
  }
  const status = git(cwd, ['status', '--porcelain'], 2000);
  const changes =
    status === null ? 'uncommitted files unknown' : `${status.split(/\r?\n/).filter((l) => l.trim() !== '').length} uncommitted files`;
  const out = [`${where}, ${changes}.`];
  const warning = localSettingsWarning(root);
  if (warning) out.push(warning);

  process.stdout.write(
    JSON.stringify({
      hookSpecificOutput: { hookEventName: 'SessionStart', additionalContext: out.join('\n') },
    }),
  );
}

try {
  main();
} catch {
  // fail open: no output
}
process.exit(0);

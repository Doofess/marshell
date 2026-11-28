// SessionStart hook: tells a resuming session which branch it is on and which
// plan ledger is active. Plain Node, no dependencies. Fails open: any error
// exits 0 with no output. Output is capped at 15 lines and never includes more
// than the first and last relevant line of a ledger.
import { readFileSync, readdirSync, existsSync, realpathSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import path from 'node:path';

const MAX_LINES = 15;
const MAX_LAST = 160;

// The hook's own budget is 5 s, and up to four git calls run one after another: 400 + 400 + 2000 + 400 ms at most.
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

function subdirs(dir) {
  try {
    return readdirSync(dir, { withFileTypes: true })
      .filter((e) => e.isDirectory())
      .map((e) => path.join(dir, e.name));
  } catch {
    return [];
  }
}

// Every .superpowers/sdd/*/progress.md directly under a checkout root.
function ledgersIn(root) {
  return subdirs(path.join(root, '.superpowers', 'sdd'))
    .map((d) => path.join(d, 'progress.md'))
    .filter((f) => existsSync(f));
}

function describe(file, base) {
  const text = readFileSync(file, 'utf8');
  const lines = text.split(/\r?\n/);
  const first = (lines[0] ?? '').trim();
  // The first line reads `# SDD ledger — plan: <plan path>`; the path can hold spaces.
  const planPath = (/\bplan:\s*(.+)$/i.exec(first)?.[1] ?? '').trim();
  const plan = planPath ? planPath.split(/[\\/]/).pop() : 'unknown';
  // Tasks can finish out of order, so the next one is the first without a complete line, and `last` is the latest line.
  // task-done writes `Task <n>: complete (...)` at the start of a line; a ruling or note that quotes one doesn't count.
  let last = null;
  const done = new Set();
  for (const line of lines) {
    const m = /^Task (\d+): complete\b/.exec(line.trim());
    if (m) {
      last = line.trim();
      done.add(Number(m[1]));
    }
  }
  let next = 1;
  while (done.has(next)) next++;
  const rel = path.relative(base, file).split(path.sep).join('/');
  const tail = last === null ? 'none' : last.slice(0, MAX_LAST);
  const finished = done.size === 0 ? '' : ` done: Tasks ${[...done].sort((a, b) => a - b).join(', ')};`;
  // When the plan can be read, a ledger past its last `### Task N` heading has no next task.
  const total = planTaskCount(file, planPath);
  const after = total !== null && next > total ? ` all ${total} tasks complete; next: the final review.` : ` next: Task ${next}.`;
  return `Ledger ${rel}: plan ${plan};${finished} last: ${tail};${after}`;
}

// The ledger sits at <checkout>/.superpowers/sdd/<plan>/progress.md, and its plan path is relative to that checkout
// (or absolute). Returns the highest `### Task N` number in the plan, or null when the plan can't be read.
function planTaskCount(ledgerFile, planPath) {
  if (!planPath) return null;
  try {
    const checkout = path.resolve(path.dirname(ledgerFile), '..', '..', '..');
    const text = readFileSync(path.resolve(checkout, planPath), 'utf8');
    const numbers = [...text.matchAll(/^#{2,4}\s+Task\s+(\d+)\b/gm)].map((m) => Number(m[1]));
    return numbers.length ? Math.max(...numbers) : null;
  } catch {
    return null;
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

  // The main checkout is the parent of the common git dir.
  let main = null;
  const common = git(cwd, ['rev-parse', '--git-common-dir']);
  if (common) {
    const dir = realpathSync.native(path.resolve(cwd, common.trim()));
    if (path.basename(dir) === '.git') main = path.dirname(dir);
  }

  const files = [];
  const seen = new Set();
  // The checkout's own ledgers come first, so the line cap can only cut the worktrees' ones.
  const add = (list, base) => {
    const group = [];
    for (const f of list) {
      const key = realpathSync.native(f);
      if (seen.has(key)) continue;
      seen.add(key);
      group.push({ f, base });
    }
    group.sort((a, b) => a.f.localeCompare(b.f));
    files.push(...group);
  };
  add(ledgersIn(root), root);
  // Only a session in the main checkout lists the worktrees' ledgers; a worktree sees its own.
  if (main && realpathSync.native(main) === realpathSync.native(root)) {
    add(subdirs(path.join(main, '.claude', 'worktrees')).flatMap((wt) => ledgersIn(wt)), main);
  }
  for (const { f, base } of files) {
    if (out.length >= MAX_LINES) break;
    try {
      out.push(describe(f, base));
    } catch {
      // skip an unreadable ledger
    }
  }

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

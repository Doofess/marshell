// SessionStart hook: tells a resuming session which branch it is on and how many files are uncommitted, and warns about
// what this clone lacks: a runnable pre-merge gate, a commit identity, the local switches below, Matt's plugin install.
// Plain Node, no dependencies. Fails open: any error exits 0 with no output.
import { readFileSync, existsSync, realpathSync, statSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import os from 'node:os';
import path from 'node:path';
import { performance } from 'node:perf_hooks';
import { findGitRoot, key } from './lib.mjs';

// The hook's own budget is 5 s, and a hook cut off by it loses the whole note. The branch and status lines come first,
// from up to three git calls (400 + 400 + 2000 ms). The optional checks (the gate's cause, the identity, the plugin)
// start only while less than OPTIONAL_MS has passed since the process started, node's start-up included, and each of
// their child calls gets at most what is left of it, so the note is written about 3 s in, plus one child's kill.
// SESSION_NOTE_OPTIONAL_MS lowers the threshold, for the tests; it can't raise it.
const OPTIONAL_MS = (() => {
  const v = Number(process.env.SESSION_NOTE_OPTIONAL_MS?.trim() || NaN);
  return Number.isFinite(v) && v >= 0 ? Math.min(v, 3000) : 3000;
})();
const left = () => OPTIONAL_MS - performance.now();
/** A child call's timeout: its own, cut to what is left of the optional checks' time. */
const within = (ms) => Math.max(1, Math.min(ms, Math.floor(left())));

// A call that fails or times out returns null, and the note then says "unknown" or says nothing rather than guessing.
// windowsHide: no console window flashes up or takes focus on Windows.
// `ok` lists the exit statuses that count as an answer (git config's 1 is "no such key").
function git(cwd, args, timeout = 400, ok = [0]) {
  const r = spawnSync('git', ['-C', cwd, ...args], { encoding: 'utf8', timeout, windowsHide: true });
  if (r.error || !ok.includes(r.status)) return null;
  return r.stdout;
}

/** A JSON file's value; undefined when it is missing, null when it can't be read or parsed. */
function readJson(file) {
  if (!existsSync(file)) return undefined;
  try {
    return JSON.parse(readFileSync(file, 'utf8').replace(/^﻿/, ''));
  } catch {
    return null;
  }
}

// The two switches that hide claude.ai's synced skills and plugins are read only from the untracked
// .claude/settings.local.json, so a new clone or worktree can lack them without a sign (CLAUDE.md, Worktrees).
// Checked only where the checkout has Claude Code project settings.
const LOCAL_SWITCHES = ['syncClaudeAiSkills', 'syncClaudeAiPlugins'];

function localSettingsWarning(root) {
  const local = readJson(path.join(root, '.claude', 'settings.local.json'));
  const missing = LOCAL_SWITCHES.filter((k) => !(local && typeof local === 'object' && local[k] === false));
  if (missing.length === 0) return null;
  const keys = missing.map((k) => `"${k}": false`).join(' and ');
  return `.claude/settings.local.json lacks ${keys}, so claude.ai's synced skills or plugins load here (CLAUDE.md, Worktrees).`;
}

// The pre-merge gate's project hook runs `python -I -S ~/.claude/skills/pre-merge-review/gate.py check` with
// onFailure: block, so without python or the global gate script every shell call is refused (#267). The note names
// the cause, so the lead can tell the owner. Checked only where the project settings wire the gate.
const GATE_SCRIPT = ['.claude', 'skills', 'pre-merge-review', 'gate.py'];

function gateWarning(settings) {
  if (!JSON.stringify(settings?.hooks ?? {}).includes('pre-merge-review/gate.py')) return null;
  const causes = [];
  // A timeout says nothing: python may only be slow to start.
  const py = spawnSync('python', ['-I', '-S', '-c', ''], { stdio: 'ignore', timeout: within(1000), windowsHide: true });
  if (py.error && py.error.code !== 'ETIMEDOUT') causes.push(`python doesn't start (${py.error.code ?? py.error.message})`);
  else if (!py.error && py.status !== 0) causes.push(`python exits ${py.status}`);
  // The hook's shell expands ~ from HOME, as this hook's own command line ran in it.
  const script = path.join(process.env.HOME || os.homedir(), ...GATE_SCRIPT);
  if (!existsSync(script)) causes.push(`${script} is missing`);
  if (causes.length === 0) return null;
  return `The pre-merge gate can't run: ${causes.join('; ')}. Its hook fails closed, so every shell call is refused until the global setup is repaired; tell the owner.`;
}

// A fresh clone has no commit identity unless one is set by hand, and every agent commit then fails (#267). Read
// through git, so the global and system config count; a failed read says nothing.
function identityWarning(cwd) {
  // Exit 1 is git config's "no such key"; anything else is a failed read.
  const out = git(cwd, ['config', '--get-regexp', '^user\\.(name|email)$'], within(400), [0, 1]);
  if (out === null) return null;
  const value = {};
  for (const line of out.split(/\r?\n/)) {
    const m = line.match(/^user\.(name|email)(?: (.*))?$/i);
    if (m) value[m[1].toLowerCase()] = (m[2] ?? '').trim(); // the last value wins, as it does for git commit
  }
  const missing = ['name', 'email'].filter((k) => !value[k]);
  if (missing.length === 0) return null;
  const keys = missing.length === 2 ? 'user.name and user.email resolve' : `user.${missing[0]} resolves`;
  return `This clone has no commit identity: git config ${keys} empty, so every commit here fails. Set it with \`git config\` in this clone.`;
}

// Settings enable Matt's plugin at project scope, but Claude Code installs it once per clone, so a new clone's
// builders and writers lose their preloaded skills with no sign (#267). One file read: the installed-plugins record.
const MATT = 'mattpocock-skills@claude-plugins-official';

/** The main checkout of the clone `root` belongs to, read from its .git without running git; null when unknown. */
function mainCheckout(root) {
  const dotGit = path.join(root, '.git');
  try {
    if (statSync(dotGit).isDirectory()) return root;
    const m = readFileSync(dotGit, 'utf8').match(/^gitdir:\s*(.+?)\s*$/m);
    if (!m) return null;
    const gitdir = path.resolve(root, m[1]);
    const common = existsSync(path.join(gitdir, 'commondir'))
      ? path.resolve(gitdir, readFileSync(path.join(gitdir, 'commondir'), 'utf8').trim())
      : gitdir;
    return path.basename(common).toLowerCase() === '.git' ? path.dirname(common) : null;
  } catch {
    return null;
  }
}

// The record can spell the folder with either case or slash (Claude Code's plugin docs). lib's `key` folds both;
// resolving first also drops a trailing separator, which `key` alone keeps.
const pathKey = (p) => key(path.resolve(p));

function pluginWarning(root, settings) {
  if (settings?.enabledPlugins?.[MATT] !== true) return null;
  const main = mainCheckout(root);
  if (!main) return null;
  // CLAUDE_CONFIG_DIR moves Claude Code's config folder, the plugins record with it; blank counts as unset.
  const config = process.env.CLAUDE_CONFIG_DIR?.trim() || path.join(os.homedir(), '.claude');
  const record = readJson(path.join(config, 'plugins', 'installed_plugins.json'));
  const entries = record?.plugins?.[MATT];
  const installed =
    Array.isArray(entries) &&
    entries.some((e) => e?.scope === 'project' && typeof e.projectPath === 'string' && pathKey(e.projectPath) === pathKey(main));
  if (installed) return null;
  return `Matt's plugin (${MATT}) has no project-scope install for this clone's main checkout, ${main}, so its skills, the builders' and writers' preloaded ones among them, don't load. docs/DEVELOPING.md's setup steps install it once per clone (step 7), then start a new session.`;
}

function main() {
  const raw = readFileSync(0, 'utf8');
  const input = JSON.parse(raw);
  if (!input || typeof input.cwd !== 'string' || input.cwd === '') return;
  const cwd = realpathSync.native(input.cwd);
  const root = findGitRoot(cwd);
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

  const settings = readJson(path.join(root, '.claude', 'settings.json'));
  const warnings = [];
  const optional = (check) => {
    if (left() > 0) warnings.push(check());
  };
  optional(() => gateWarning(settings));
  optional(() => identityWarning(cwd));
  if (settings !== undefined) {
    warnings.push(localSettingsWarning(root));
    optional(() => pluginWarning(root, settings));
  }
  for (const warning of warnings) if (warning) out.push(warning);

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

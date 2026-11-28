# Vendored: Superpowers 7.0.2

- Upstream: https://github.com/obra/superpowers
- Tag and commit: `v7.0.2`, `22f0b463e7a5e579904dd6211a520321035526f7`, released 2026-11-03.
- Licence: MIT, in `LICENSE`.
- Vendored: 2026-11-28, for Marshell only. It loads as `superpowers@skills-dir`, and `.claude/settings.json` turns it on.

## What was copied

`git archive` of these paths at the commit, unchanged:

- `.claude-plugin/plugin.json`;
- `hooks/hooks.json`, `hooks/run-hook.cmd` and `hooks/session-start`. The SessionStart hook loads `using-superpowers`;
- `skills/`, all 15 skills;
- `LICENSE`.

The rest of the upstream repo is not copied: the Cursor, Codex and other harness files, docs, tests and the README.

Twelve scripts are executable upstream (100755), and this repo keeps that bit:

- `hooks/run-hook.cmd` and `hooks/session-start`;
- the brainstorming server scripts;
- the executing-plans and subagent-driven-development scripts;
- `find-polluter.sh` and `render-graphs.js`.

## Network and telemetry

- **The brand logo:** the brainstorming visual companion (`skills/brainstorming/scripts/server.cjs`) embeds a logo from `https://primeradiant.com/…`, which upstream counts as telemetry. It doesn't when `SUPERPOWERS_DISABLE_TELEMETRY`, `DISABLE_TELEMETRY` or `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC` is set. `.claude/settings.json` sets `SUPERPOWERS_DISABLE_TELEMETRY=1` (SCOPE.md: no telemetry). Check that this still holds after a refresh.
- **The other scripts** work on local files and git only.
- **Upstream issues:** `skills/diagnosing-superpowers` packages session transcripts and can file an issue at obra/superpowers once the user approves the exact text. `CLAUDE.md` says not to run it in Marshell.

## Refresh

1. Read the upstream release notes for the new tag.
2. Shallow-clone the tag into a new, empty scratch folder outside the repo.
3. Run `git -c core.autocrlf=false -c core.eol=lf archive --format=tar <commit> .claude-plugin/plugin.json hooks/hooks.json hooks/run-hook.cmd hooks/session-start skills LICENSE` there, and extract it over this folder. Without the two `-c` options, Windows' `core.autocrlf` writes CRLF into the archive, and bash scripts break.
   - Compare each file's `git hash-object --no-filters` with upstream's `git ls-tree -r <commit>`.
   - Set `git update-index --chmod=+x` on every file that is 100755 upstream.
4. Look for upstream files that were removed, and delete them here by literal path.
5. Review the whole diff, especially the hook and any script, and update the tag, commit and date above.
6. Ship it as its own PR.

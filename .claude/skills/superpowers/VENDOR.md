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

## Refresh

1. Read the upstream release notes for the new tag.
2. Shallow-clone the tag into a new, empty scratch folder outside the repo.
3. Run `git archive --format=tar <commit> .claude-plugin/plugin.json hooks/hooks.json hooks/run-hook.cmd hooks/session-start skills LICENSE` there, and extract it over this folder.
4. Look for upstream files that were removed, and delete them here by literal path.
5. Review the whole diff, especially the hook and any script, and update the tag, commit and date above.
6. Ship it as its own PR.

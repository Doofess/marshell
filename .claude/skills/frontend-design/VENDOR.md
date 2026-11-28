# Vendored: frontend-design 1.1.1

- Upstream: https://github.com/anthropics/claude-plugins-official, `plugins/frontend-design/skills/frontend-design/`.
- Commit: `0fbfda5a91f4adc311daca25acc99132f40f0b6e` (main on 2026-11-28). The plugin folder last changed in `30202c7`, on 2026-10-26.
- Licence: Apache-2.0, in `LICENSE.txt`.
- Vendored: 2026-11-28, for Marshell only, as a plain project skill (`frontend-design`).

## What was copied

These two files, unchanged. Their git blob hashes match upstream:

- `SKILL.md`, blob `a5333457c414d20d625f307df945842c0952ecc3`;
- `LICENSE.txt`, blob `f433b1a53f5b830a205fd2df78e2b34974656c7b`.

In Marshell, `docs/PLAN.md`'s visual system and `.claude/rules/ui.md` win wherever this skill disagrees (`CLAUDE.md`, Tools).

## Refresh

1. Find the newest commit that touches `plugins/frontend-design` upstream.
2. Fetch the two files at that commit, for example `gh api -H 'Accept: application/vnd.github.raw' "repos/anthropics/claude-plugins-official/contents/plugins/frontend-design/skills/frontend-design/SKILL.md?ref=<commit>"`.
3. Check that their blob hashes match the upstream listing.
4. Review the diff, update the commit and hashes above, and ship it as its own PR.

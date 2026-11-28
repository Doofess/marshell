# Vendored: typescript-native-lsp 2.2.0

- Upstream: https://github.com/rubberduck-studio/typescript-native-lsp
- Version and commit: `v2.2.0`, released 2026-11-27.
  - The tag `v2.2.0` is `8af7fa49da02cdfa7143138d1b00ec2e6c5f6c3b`.
  - The files were copied at `0655ebf3ffec64a4110c9d0044df15fe34c0d168`, one docs-only commit later on main ("docs: shorten the README and move the detail into docs/").
  - The vendored paths are identical at both.
- Licence: MIT, in `LICENSE`.
- Vendored: 2026-11-28, for Marshell only. It loads as `typescript-native-lsp@skills-dir`, and `.claude/settings.json` turns it on.

It runs TypeScript 7's own language server (`tsc --lsp --stdio`) from the checkout's `node_modules`. Its diagnostics bridge asks for each edited file's errors and passes them to Claude Code, because TypeScript 7 doesn't push them.

## What was copied

`git archive` of these paths at the commit, unchanged:

- `.claude-plugin/plugin.json`;
- `.lsp.json`;
- `scripts/`, nine files;
- `LICENSE`.

The scripts' only non-Node import, `vscode-languageserver-protocol`, is type-only. Node's type stripping erases it, so the plugin needs no `node_modules` of its own. Node versions:

- the launcher checks for Node 22.18 or newer, the first with type stripping;
- upstream's `package.json` asks for 22.22;
- this PC runs 26.8.1.

## Known limits

- **Content mappers are on** (the plugin's `content_mappers` option defaults to true). A project setting can't turn it off, because plugin options live in user or managed settings. It's inert with TypeScript 7.0.2, and Marshell's `tsconfig.json` declares no content mappers. From TypeScript 7.1, a `contentMappers` entry in a tsconfig would make the server run the command it names in every session, so review any tsconfig change that adds one.
- **Idle shutdown:** the server stops after 10 minutes without requests, and starts again on the next one.

The upstream marketplace file, tests, docs, CI and npm files are not copied.

## Checked on 2026-11-28

A headless probe from the worktree ran with `--plugin-dir` and the plugin's debug log on:

- The server resolved TypeScript 7.0.2 from the checkout's `node_modules`.
- It published 0 problems for a new file with a relative import.
- After an Edit added one deliberate type error, it published exactly 1.
- A headless run never delivers diagnostics to the model, because they're queued for the next turn. An interactive session shows them.

## Refresh

1. Read the upstream changelog for the new tag.
2. Shallow-clone the tag into a new, empty scratch folder outside the repo, and record the tag's commit and the commit you copy from.
3. Run `git -c core.autocrlf=false -c core.eol=lf archive --format=tar <commit> .claude-plugin/plugin.json .lsp.json scripts LICENSE` there, and extract it over this folder. Without the two `-c` options, Windows' `core.autocrlf` writes CRLF into the archive.
4. Look for upstream files that were removed, and delete them here by literal path.
5. Check that the scripts still import nothing at run time beyond Node's own modules.
6. Run the probe again: `node scripts/launch.mjs --resolve` from the checkout root, then one Edit that adds a type error.
7. Update the tag, commit and date above, and ship it as its own PR.

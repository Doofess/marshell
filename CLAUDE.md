@AGENTS.md

# Claude Code in Marshell

The shared rules are above, imported from `AGENTS.md`, and `SCOPE.md` is binding. This part adds only what is specific to Claude Code and to the setup this repo is worked with (global setup: `Doofess/claude-setup`).

## How a slice runs

1. The open design questions go to the user through AskUserQuestion. The answers are recorded in `docs/PLAN.md` §9, in the slice's "Slice <x> decisions (<date>)" list.
2. The work goes on a branch `phase-<x>` cut from `origin/main`.
3. A live check runs where the slice's exit criteria need the real app (below). Its findings go in `docs/research/<topic>.md`.
4. Then the PR, a green CI and the merge. The `marshell-ship` skill runs the checks, the PR and the merge.

A PR body has "What it does", "Live check", "Known limits" and "Checks" sections, with the exact commands and counts from this session.

## Live check (Windows)

Run it with the `marshell-live-check` skill: `pnpm tauri dev` against scratch homes, the webview driven over CDP, and only what it started stopped. Agent sessions in a live check are ones you start for it. Pressing Enter in one is part of the check, never part of the feature.

## Gotchas

- xterm.js 6 on Windows: Ctrl+V reaches the CLI as ^V and fires no paste event, and Ctrl+Shift+V is the terminal's paste.
- Enabling Tauri's native file drop disables in-page HTML5 drag and drop on Windows.
- The webview's CSP allows only the app and loopback. A request to anywhere else is blocked in dev and in the build, and shows only as a CSP error in the webview console.
- A browser page is a child webview drawn above the app's webview. Anything drawn over the side pane (a menu, dialog, sheet or drag overlay) must call `useCoverPage` (`src/features/browser/pageCover.ts`), and a test lists the overlays that don't.
- Once a browser page exists, `get_webview_window("main")` returns None. The shell uses `main_window`.

## Compact instructions

When compacting, keep the branch, the plan and ledger paths, the current task, every ruling made, failing test names, and live-check state (PIDs started, the scratch `MARSHELL_HOME` and `MARSHELL_CLAUDE_SETTINGS`).

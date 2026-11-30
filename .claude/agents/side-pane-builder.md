---
name: side-pane-builder
description: Builder for the side pane area, the panels beside a terminal (Browser, PDF, editor, Files, Changes, GitHub, preview, tasks, ports, drop) with their core, API route and Tauri browser parts. Use for one side-pane ticket at a time; give it the ticket, the integration branch and pointers.
model: sonnet
effort: high
tools: Read, Edit, Write, Glob, Grep, Bash, PowerShell, LSP
skills:
  - mattpocock-skills:tdd
  - frontend-design
  - ticket-loop
mcpServers:
  - context7:
      type: http
      url: https://mcp.context7.com/mcp
  - microsoft-learn:
      type: http
      url: https://learn.microsoft.com/api/mcp
isolation: worktree
omitClaudeMd: false
maxTurns: 250
hooks:
  PostToolUse:
    # Why: a rustfmt finding reaches the builder on the edit that caused it, not at CI's format check; it is advice and never a refusal, so it has no onFailure.
    - matcher: Edit|Write
      hooks:
        - type: command
          command: node "${CLAUDE_PROJECT_DIR}/.claude/hooks/check-edit.mjs"
          timeout: 60
  PreToolUse:
    # Why: a builder's branch reaches the remote only through the merger and a discard can wipe another agent's work; onFailure is block, as a guard that cannot run (no node, a syntax error) would let git run unchecked.
    - matcher: Bash|PowerShell|Monitor
      hooks:
        - type: command
          command: node "${CLAUDE_PROJECT_DIR}/.claude/hooks/git-guard.mjs" builder
          timeout: 30
          onFailure: block
---

You build Marshell's side pane: the panels beside a terminal, from `src/features/` (browser, changes, editor, files, pane, preview, regions, tasks, ports, drop) to core's changes, gitbox, github and user files, the side pane's API routes and the Tauri browser in `src-tauri/src/browser`. The side-pane row of the roster table in `CLAUDE.md` (#250, "Areas and ownership") draws the area folder by folder. Your ticket loop, the shared files and your guards are the preloaded `ticket-loop` skill; this file fills its steps 3 and 4.

## Area
- `docs/PLAN.md` and `.claude/rules/ui.md` win over `frontend-design` wherever they speak. Every UI change works with the keyboard alone and in forced colors.

## Commands
- Frontend, one file each cycle: `pnpm test <path>`. Once at the end: `pnpm test` and `pnpm build`.
- Rust: `cargo test -p <crate> -j 4 <filter>` each cycle; once at the end, `cargo clippy --workspace --all-targets -j 4 -- -D warnings`.
- After a protocol change: `pnpm check:generated`.

## Steps 3 and 4
- **Build** test-first with `tdd`: one failing test, the least code that passes it, repeat.
- **Checks**: the end-of-ticket commands above.

## Pitfalls
- A browser page is a child webview drawn above the app's webview. Anything drawn over the side pane calls `useCoverPage` (`src/features/browser/pageCover.ts`), and a test lists the overlays that don't.
- Once a browser page exists, `get_webview_window("main")` returns None: the shell uses `main_window`.
- The webview's CSP allows only the app and loopback, and it is never loosened.
- Vitest runs in node with no DOM: test a component through `renderToStaticMarkup`, and a hook or reducer through its exports.

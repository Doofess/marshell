# StackADE: instructions for coding agents

These instructions are shared by every coding agent working in this repo. Codex CLI and other harnesses read this file directly; Claude Code reads it through `CLAUDE.md`, which adds only Claude Code specifics. What an agent may and may not touch is in `SCOPE.md`, which is binding: read it before your first change.

StackADE is a Windows-first desktop terminal session manager for AI harnesses, built with Tauri 2, Rust, React, TypeScript, and xterm.js. The product is deliberately multi-harness: the supported harnesses (Claude Code, Codex CLI, Antigravity), the recognised ones, and ordinary terminal programs are all in scope.

The project was called Marshell until 2026-12-28 (#722): dated notes and plans, ADR file names and recorded fixtures keep that name.

## Read before changing code

- The spec issue of the slice you work on, on GitHub: its decisions and acceptance criteria, with its tickets as sub-issues (`docs/agents/issue-tracker.md` says how to read one). What comes next, and what blocks it, is the road map, pinned issue #236.
- `docs/PLAN.md` is the detailed product, UX, architecture, and implementation plan. Its UX and accessibility decisions are binding. §9's per-slice decision lists are the history of slices already built.
- `GLOSSARY.md` holds the project's words, and `docs/adr/` its hard-to-reverse choices. Use the glossary's words, and read the ADRs that touch the area you work in.
- `docs/BRIEF.md` records the original brief and amendments. Prefer the amendments and the detailed plan where older text conflicts.
- `docs/superpowers/plans/` is history: one plan per slice built before the spec issues, each saying what was built and why.
- `docs/research/` and `docs/spikes/` contain evidence and platform constraints; check relevant material before changing adapter behavior or infrastructure.
- For Codex CLI adapter, hook, or instruction-file work, read `docs/research/codex-cli.md` first; it records verified behavior, source links, known fixture mismatches, and open verification items.
- `docs/IDEAS.md` is a scratchpad, not a commitment.

The codebase is still being built. Treat the source as authoritative for what exists today; do not assume every planned feature is implemented.

## Project map

- `src/`: React and TypeScript frontend; shared UI primitives live in `src/components/`, product areas in `src/features/`, and design tokens in `src/styles/`.
- `src/generated/`: TypeScript types generated from `crates/protocol` by ts-rs. Never edit them by hand; `cargo test -p stackade-protocol` regenerates them, and the result is committed.
- `crates/protocol/` (`stackade-protocol`): shared Rust protocol types and brand constants.
- `crates/core/` (`stackade-core`): Rust core, local API, sessions, and terminal handling.
- `src-tauri/` (`stackade-app`): thin Tauri application shell.
- `scripts/`: check, fetch, and review scripts run through `package.json`; `scripts/release/` holds what the release workflow runs.
- `spikes/`: spike code in its own Cargo workspace, not part of the build.
- `docs/`: product plans, research, accessibility checks, and spikes.

## Commands

Use pnpm for the frontend and Cargo for Rust; both versions are pinned (`packageManager` in `package.json`, `rust-toolchain.toml`).

- `pnpm install`, then on Windows `pnpm fetch:conpty` once for the bundled ConPTY.
- `pnpm tauri dev`: run the desktop app.
- `pnpm test`: frontend tests (Vitest in a node environment with no DOM; components are tested through `renderToStaticMarkup`). One file: `pnpm test <path>`.
- `pnpm build`: TypeScript check and Vite production build.
- `cargo test --workspace -j 4`: Rust tests. One crate: `cargo test -p stackade-core -j 4`.
- Every cargo command but `cargo fmt`, every pnpm script that builds Rust, and a `pnpm test` that names no test file wait on one machine-wide lock, in the order they came, and cargo runs at `-j 4`: rustc ran out of memory above `-j 4`, a shared target folder breaks tests, and two full suites at once hit Vitest timeouts. A `cargo test` builds, prints "built, waiting to run the tests", then runs them, so its first `Finished` is no pass. A build and a test run may go side by side when the PC has room; a run that did ends with a "Ran beside" line, and when it failed, run it once more with `STACKADE_CARGO_ALONE=1` in its environment (one step, with no "built" line) before acting on the failure. A project hook in `.claude/settings.json` routes each one through the lock. A harness that doesn't apply that hook's rewrite runs the wrapper itself: `node .claude/hooks/cargo-lock.mjs cargo <args>`, or `node .claude/hooks/cargo-lock.mjs pnpm <script>`.
- `pnpm check:generated`: fails when `src/generated/` is stale or uses `bigint`.
- `cargo fmt --all` and `cargo clippy --workspace --all-targets -- -D warnings`.

CI runs what `.github/workflows/ci.yml` runs, on Windows only for now: that file is the list.

A tag `v0.1.0-alpha.N` starts the release workflow (`.github/workflows/release.yml`), which builds the installer, smoke-tests it and publishes an alpha. A pull request that touches the installer or `scripts/release/` gets the same build and smoke test as a dry run. `docs/RELEASING.md` has the steps; don't push a tag unless the task is a release.

## Verifying a change

- Before calling a change done, run the checks that cover it and report the command and what it printed: the crate's `cargo test` for Rust, `pnpm test <file>` for the frontend, `pnpm check:generated` after a protocol change.
- Before a pull request, run what CI runs. Run `cargo fmt --all` before every Rust commit.
- Don't start `pnpm tauri dev`, a release build, or the accessibility matrix unless the task calls for it (a live check or a release).
- A live check gives StackADE and every harness it starts a scratch home, so it never touches the real ones: `STACKADE_HOME`, `STACKADE_DEFAULT_FOLDER`, `STACKADE_DOWNLOADS`, `STACKADE_CLAUDE_SETTINGS`, `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `COPILOT_HOME`, `QWEN_HOME`, and `USERPROFILE` for Antigravity's `~/.gemini`, plus `STACKADE_LIVE_CHECK=1`, without which a dev build ignores them and writes no config. Stop only what it started, by PID.
- It sets `MARSHELL_HOME`, `MARSHELL_DEFAULT_FOLDER`, `MARSHELL_DOWNLOADS`, `MARSHELL_CLAUDE_SETTINGS` and `MARSHELL_LIVE_CHECK=1` to the same values too: worktrees cut before the rename (#722) still start the old app, and these go when those worktrees are gone.

## Working rules

- Preserve the multi-harness architecture. Keep vendor-specific behavior inside adapters or clearly scoped vendor modules; generic terminal sessions must remain useful without a harness.
- Support every supported harness equally; Claude Code gets no special treatment. Recognised harnesses get only detection, mark, colour, name, basic info, the launcher and the stopped notification, all equally. A feature built for one supported harness is built for the others too, as far as each allows. Where one can't support something (it has no command, file or setting for it), the UI says so rather than leaving it out silently, and the slice's decisions record why.
- Keep one harness's conventions out of the others: Codex hook trust and `AGENTS.md` generation stay in Codex code, Claude Code's settings hooks stay in Claude Code code.
- Keep UI decisions consistent with `docs/PLAN.md`: keyboard-first, accessible, no guessed status values, and respect the documented layout and visual rules. Every UI change works with the keyboard alone and in forced colors; screen-reader hand checks happen at release sign-off (`docs/a11y/`).
- Treat configuration and instruction-file writes as safety-critical. Follow the planned config service, preview, backup, atomic-write, managed-file, and undo rules. Never silently edit a user's harness configuration.
- Instruction files: a rule every agent needs goes in this file; `CLAUDE.md` holds only what is specific to Claude Code. Do not rename, move, or delete either one.
- Avoid unrelated cleanup. Inspect `git status` before editing and do not overwrite or revert pre-existing user changes.
- Where your task is silent, existing behaviour stays. A removal or change of behaviour it doesn't name goes in your report as a question; meanwhile keep the behaviour, finish the rest, and name any criterion that keeping it blocks.
- Follow nearby code style and make focused changes. New dependencies follow the policy in `SCOPE.md`.
- Commit messages read `type(scope): what changed, as a sentence`, as in `git log`.
- Every branch is worked in its own git worktree, and the main checkout stays on `main`. Another agent's or another slice's worktree is never yours to touch. (Where each harness keeps its worktrees is in that harness's own file; Claude Code's is in `CLAUDE.md`.)
- A review grades by what a person using StackADE gets if the branch ships:
  - first: data loss, a security hole, a crash, and a write to a real user config;
  - next: a broken keyboard or forced-colors path, an unmet plan decision, and behaviour the branch removes or changes that its ticket, spec or fix doesn't name;
  - style is skipped.
- A real review finding is fixed with a test that fails without the fix. A finding that isn't real is answered with the line of code that makes it wrong or harmless.

## Gotchas

- The code calls a tab a session in places (`SessionInfo`, `/v1/sessions`), on purpose, and new code says tab, as `tab_id` does: `docs/adr/0002-code-keeps-session-and-tab-names.md` and `docs/adr/0006-marshell-is-a-terminal-and-its-items-are-tabs.md`.
- On Windows and Linux, Ctrl+V is the terminal's paste and Ctrl+Shift+V does nothing there. xterm.js 6 alone would send Ctrl+V to the CLI as ^V and fire no paste event, so `takePasteKey` (`src/features/terminal/terminalKeys.ts`) keeps the key from it and lets the browser's own paste run.
- Enabling Tauri's native file drop disables in-page HTML5 drag and drop on Windows.
- The webview's CSP allows only the app and loopback. A request to anywhere else is blocked in dev and in the build, and shows only as a CSP error in the webview console.
- A browser page is a child webview drawn above the app's webview. Anything drawn over the side pane (a menu, dialog, sheet or drag overlay) must call `useCoverPage` (`src/features/browser/pageCover.ts`), and a test lists the overlays that don't.
- Once a browser page exists, `get_webview_window("main")` returns None. The shell uses `main_window`.

## Tool files other agents load

- **`.mcp.json`:** Copilot CLI (in a trusted folder) and Qwen Code (after approval) read it. Claude Code's settings disable all of its servers (`disabledMcpjsonServers`), and Claude Code's agents bring their own in their agent files.
  - **`webview`** attaches to the dev app's webview over CDP (port 9333), for live checks only. Never call its `select_page` (it can bring the window to the front), `new_page` or `close_page`. It starts through `cmd /c npx`, so for now the entry works on Windows only.
  - **`microsoft-learn` and `context7`** are documentation servers. A query names a library or an API and a topic, never project details, paths or code.
- **`.claude/settings.json` hooks:** by `docs/research/2026-11-06-copilot-cli.md`, Copilot CLI loads them too. One of them refuses `gh pr merge` until a pre-merge review of the PR's head commit is recorded with Claude Code's `pre-merge-review` skill. An agent that can't record one leaves the merge to the user. A gate that can't run refuses every shell call, in Copilot CLI too: no python, no `~/.claude/skills/pre-merge-review/gate.py`, or a shell that doesn't expand `~` (Windows PowerShell 5.1 when PowerShell 7 is missing).

## Platform context

Windows 11 is the platform currently tested by the project. Linux and macOS are planned targets but are not yet verified; preserve cross-platform design where practical and clearly identify platform-specific changes.

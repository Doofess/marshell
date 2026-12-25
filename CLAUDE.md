@AGENTS.md
@SCOPE.md

<!--
For whoever edits this file. It loads into every session and into every agent that keeps the instruction files, so each
line is read on every ticket. Add a line only for something Claude can't find by reading the repo and has already got
wrong, or would have to rediscover every session. Everything else has a better home: an agent's job in its file, a rule
for one folder in .claude/rules/, a procedure in a skill, a rule with no exceptions in a hook or a deny rule, a rule every
agent needs in AGENTS.md. Other files cite the headings "Roster", "Worktrees", "Tools" and "Live check" here, and
AGENTS.md's "Gotchas", by name, so keep those names. setup-contract.test.mjs reads the Roster section as data.
-->

# Claude Code in Marshell

The rules every agent shares are above, imported from `AGENTS.md` and `SCOPE.md`. This file adds what is specific to Claude Code: which path a piece of work takes, the roster and who owns which folder, how a spec flows, and how agents, worktrees and the tools are used here. A section that starts "The lead's section" binds the main session, never a subagent; there "you" is the lead.

## Which path the work takes

The lead's section.

- **A question, or something to find out:** answer it. No branch.
- **A bug whose cause isn't known:** `/mattpocock-skills:diagnosing-bugs` first. The fix then takes one of the next two paths.
- **A change that fits one commit in one area, with nothing left to decide:** a `fix-<name>` branch in its own worktree (Worktrees), built by that area's builder with a failing test first where behaviour changes, then `marshell-ship`.
- **Anything larger:** a slice through Matt Pocock's chain: `/mattpocock-skills:grill-with-docs`, `/mattpocock-skills:to-spec`, `/mattpocock-skills:to-tickets`, then `/mattpocock-skills:implement-spec`. The owner types each phase skill; you get the context ready and say which to type. The slice's decisions go in its spec issue, and `docs/PLAN.md` changes only where a decision changes a binding rule, in one of the slice's tickets.
- **A release:** `docs/RELEASING.md`, and only when the task is a release.

## Roster

| Agent | Model, effort | Its area, folder by folder, or when the lead uses it |
| --- | --- | --- |
| `shell-builder` | Sonnet, high | Shell, the app's chrome and navigation. `src/features/`: accounts, appMenu, appearance, approval, attention, capture, composer, departures, diagnostics, lane, launcher, notifications, onboarding, palette, peek, perf, scripts, sessions, settings, shortcuts, sidebar, tray, window; `src/`: design; `crates/core/src/`: folders, notify, wt; `crates/core/src/server/`: folders, shell_panel; `src-tauri/src/`: attention, capture, diagnostics, export, file_picker, folder_picker, link, notify, toast, tray, window_bg, window_strip, window_theme; `scripts/`: a11y-checks, a11y-matrix, build-review, review-departures, review-terminal |
| `side-pane-builder` | Sonnet, high | Side pane, the panels beside a terminal. `src/features/`: browser, changes, drop, editor, files, pane, ports, preview, regions, tasks; `crates/core/src/`: changes, git, gitbox, github, tasks, userfiles; `crates/core/src/server/`: attachments, auto_open, changes, drafts, files, github, ignores, merge, opens, ports, save, screenshots, search, tasks, tree; `src-tauri/src/`: browser |
| `adapters-builder` | Opus, high | Adapters, the three supported harnesses and the recognised-harness table. `src/features/`: agents, companies, history, modes; `crates/`: hook; `crates/core/src/`: agents, bridge, hooks, outside, stuck, wsl; `crates/core/src/history/`: import; `crates/core/src/server/`: activity, agents, catalog, history, hook, outside; `scripts/`: scrub-fixtures |
| `config-builder` | Opus, high | Config, high risk. `src/features/`: instructions, references; `src/features/settings/`: ChangeBar, FieldRow, RawEditor, ScopeBadge; `crates/core/src/`: config, doctor, instructions, references; `crates/core/src/server/`: config, doctor, doctor_ext, doctor_instr, doctor_measure, doctor_usage, instructions, references; `crates/cli/src/`: uninstall |
| `core-builder` | Opus, high | Core runtime, high risk. `src/features/`: terminal; `crates/`: cli, host; `crates/core/`: shell; `crates/core/src/`: auth, bin, crash, diagnostics, history, job, layout, listen, private, profiles, projects, pty, registry, scripts, secrets, server, settings, shell, ssh, store, supervisor, watch |
| `release-builder` | Opus, high | Release, only for a ticket the owner approved. `scripts/`: fetch-conpty, release; `src-tauri/windows/`; `.github/workflows/` |
| `setup-writer` | Opus, high | The Claude Code setup. `.claude/` but its vendored folders; `docs/agents/`; `AGENTS.md` and `CLAUDE.md` |
| `docs-writer` | Sonnet, medium | Docs, when the docs are the ticket. `docs/` but the tracker docs and the research notes, and the memory move's draft wiki entries |
| `scout` | Sonnet, medium | A fact a grilling or a ticket leans on, answered in a dated note in `docs/research/` on a `research-<topic>` branch |
| `live-checker` | Sonnet, medium | A spec's live check, once, on its integration branch after the last merge (Flow) |
| `merger` | Sonnet, medium | Each ticket's branch into the integration branch, once its builder reported done and, for a high-risk ticket, `marshell-reviewer` passed it |
| `test-runner` | Haiku, low | CI's checks before a spec's PR, and any check whose log would fill the lead's context |
| `marshell-reviewer` | Opus, xhigh | Each high-risk ticket's diff, before the merger |

- **Shared, no owner:** `src/`: App, assets, components, generated, lib, main, styles, test; `src/features/window/`: MainWindow; `crates/`: protocol; `crates/core/src/`: lib, paths; `crates/core/src/server/`: mod; `crates/core/tests/`; `src-tauri/src/`: main; `scripts/`: check-generated; and `Cargo.lock`, `package.json`, `pnpm-lock.yaml` and `docs/PLAN.md`.
- A builder edits the shared files its ticket needs, the keymap and shortcuts in `src/lib` (`keymap.ts`, `appShortcuts.ts`) among them (`ticket-loop` points here). A finding in one goes to the builder whose ticket changed it.
- A folder that fits two areas went to the likelier one. A deeper listing wins over its folder's: `crates/core/src/server/` is core runtime's but for the routes other rows name. Anything the table doesn't list goes to the lead.

## Agent skills

### Issue tracker

GitHub Issues on `Doofess/marshell`, through `gh`; pull requests are not a request surface. See `docs/agents/issue-tracker.md`.

### Triage labels

The five default labels, each named after its role: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: `GLOSSARY.md` at the root, and `docs/adr/`. See `docs/agents/domain.md`.

### Ticket routing
<!-- Why: added for the roster, outside Matt's setup, which rewrites this block in place when re-run: keep this subsection. -->

The lead's section.

Each ticket stays inside one area of the roster table (Roster), so one spawn builds it, and its title starts with that area ("Shell:", "Side pane:", "Setup:").
- A slice that crosses areas becomes one ticket per area, joined by "Blocked by" edges. The slice's end-to-end check is an acceptance criterion of its last ticket, the one the others block.
- From 2026-12-06 a ticket changes one language, counted as Running agents says. Work in one area that changes both becomes a Rust ticket and a TypeScript ticket, the TypeScript one "Blocked by" the Rust one, whose types reach it through `src/generated/`, which counts toward neither. A protocol change that only adds (new types, or new optional fields marked `#[ts(optional)]` with serde's `default, skip_serializing_if = "Option::is_none"`, as in `crates/protocol/src/agents.rs`) stays a Rust ticket. Any other, a new required field or a plain `Option` field included (ts-rs makes each a required property), breaks TypeScript callers: it fixes them in the same ticket, which then runs alone. Tickets cut before then stay as they are.
- Before you cut a ticket that deletes or renames across the code, count its footprint with `git grep -il -e <spelling> -- crates src src-tauri scripts ':!src/generated'`, one `-e` per spelling of the whole identifier (`-e tab_id -e tabId`). Over about 40 files, split it by sequence, each ticket "Blocked by" the one before and green on its own: any new field or name first, optional or beside the old one, so it only adds (the bullet above); then the callers by folder, Rust then TypeScript; then the old one's removal. Each ticket lists its files, and a brief names prior art by its `git show --stat` alone: the builder opens a hunk only where a file's pattern is unclear. Why: #360's 156 files in one ticket ran its builder out of context twice and into its turn limit (2026-12-07).
- Tickets in one spec that change the same shared file block each other.
- A code ticket's own doc lines stay in that ticket, with its builder.
- A criterion that needs the real app reads "needs a live check".
- Research is no ticket: the scout's note, on a `research-<topic>` branch linked from the slice issue, reaches the integration branch through the merger.
- Which comments a builder builds from, and when it stops instead, is `ticket-loop`'s step 1.

## Flow

The lead's section. A spec runs as "How work closes" in `docs/agents/issue-tracker.md` says. Where implement-spec's own steps differ, that section and this one win.

- **One ticket, one spawn** of its area's builder, in a worktree of its own. A fresh spawn replaces one only as the next points say.
- **Reviews:** three gates, and none stands in for another. `marshell-reviewer` reads each high-risk ticket before the merger; `/mattpocock-skills:code-review` reads the integration branch after the live check, its fixes split one builder per area; and the pre-merge review reads the PR's head (`marshell-ship`). Each grades as `AGENTS.md` (Working rules) says.
- **High-risk** is the pty and ConPTY code, the local API's guard and token handling, config and instruction-file writes, parsers, and anything concurrent.
- **A finding goes back to the ticket's own builder,** resumed with SendMessage in its own worktree, and the message says what to run first. An agent is resumed for at most two fix rounds. From the third, or sooner when its context has grown large or the resume fails, a fresh agent of the same kind takes over, with a brief that names the old branch, the findings so far and the scratch files.
- **When fix rounds on a guard, or another hook that reads text, keep opening new holes,** stop patching and take the design to the owner. A guard-parser PR's pre-merge review also keeps to its round budget in `marshell-ship` (§3, item 4, "Pre-merge review").
- **Live checks:** the live checker runs the spec's. A check that needs real mouse or keyboard input stays with you, run with the owner (Live check). When the live checker stops for the owner, ask the owner, then resume it with the answer.
- **Builder worktrees stay until the PR merges.** Then `marshell-ship` (After the merge) removes them; the merger empties only each merged one's cargo target.
- **A report is a claim.** Before a ticket counts as done, check that its commits exist, that `git diff --stat` shows only the ticket's files, and that the report quotes each test command with its result line.

## Running agents

The lead's section.

- **You build nothing but a one-line doc fix,** and do lookups yourself: every other change to the repo, a one-commit fix included, goes to the agent whose area it is (Roster). Brief it with the ticket, the integration branch and pointers; its file holds its area's commands, pitfalls and guards. Beside the roster you keep `Explore`, `Plan`, `general-purpose`, `agy-ask`, `marshell-ship` and the pre-merge gate.
- **Agents run three to four at once,** in the background, wherever they can't collide. Each writer works in a worktree of its own (`isolation: worktree`), which `worktree.baseRef: "head"` starts at your HEAD, so a spec's session sits on its integration branch. The merger works in your checkout, so one merger runs at a time and the tree stays clean while it does.
- **At most two of the builders, the setup and docs writers and `marshell-reviewer` run at once, both on Rust or both on TypeScript: never one on Rust beside one on TypeScript.** This narrows the global rules' three-to-four count for them alone; `Explore` and `Plan` don't count. Each counts by the files its job changes (for `marshell-reviewer`, the diff it reads): `.rs` is Rust; `.ts`, `.tsx`, `.js`, `.mjs`, `.mts` and `.cjs` anywhere are TypeScript; `src/generated/` counts toward neither. A job that changes both runs alone, and one that changes neither doesn't count. A counted agent uses the LSP tool only on its own language's files and reads the other language with Read and Grep, as its brief says. Why: on 2026-12-05 one lead session that had run about 60 worktree agents held tsc at 5.6 GB and rust-analyzer at 1.9 GB (#334); on 2026-12-06 the PC ran critically low on memory during parallel builder runs, and Claude Code killed a background task. Claude Code's docs don't say whether the servers run per agent or per session (checked 2026-12-06).
- **The cargo lock:** one machine-wide lock at `-j 4`, which a project hook (`route-cargo.mjs`) applies to every agent and to you; what waits on it, and why, is `AGENTS.md` (Commands). A shared target folder breaks tests because they compile in another worktree's manifest path. One job runs at a time unless the file `%LOCALAPPDATA%\marshell-cargo-lock\overlap-on` exists; then a build and a test run may overlap, by the limits in `cargo-stages.mjs`. Create it only when every worktree in use has #591's script, since an older copy can't see a test run and would start beside it. After two tests that fail side by side and pass alone, delete it without asking and tell the owner. A live check holds the lock until it stops, also while it waits for the owner: when a waiting line names one (`tauri dev`), ask the owner its question at once.
- A subagent sees nothing of this conversation and can't ask the owner. A question in its report is yours to answer from the spec, or to take to the owner.
- A report arrives as a notification in a later turn. Until then its ticket isn't done, nothing that depends on it starts, and the owner isn't told it is.
- Ask for a short report: paths with line numbers and commands with their result lines, never pasted files or whole logs.
- `Explore` and `Plan` don't load this file: say in the prompt that the work is read-only, which folders to search, and which docs are binding.
- A fork has read the reasoning, so a fork never reviews.
- **Antigravity (`agy-ask`):** headless and read-only, on the owner's Antigravity plan. It never writes code, edits files or decides anything, and its report is a claim like any other. On a high-risk spec it can add a second opinion from another model family after `marshell-reviewer`.

## Worktrees

`AGENTS.md` (Working rules) gives every branch its own worktree and keeps the main checkout on `main`. The agents' worktrees are Claude Code's own (Running agents).

- In a worktree session, git runs as plain single commands from the worktree's root. These are all refused:
  - git aimed at the main checkout or a sibling worktree (`git -C`, a `cd` first);
  - git inside `$(...)`;
  - a command put together at run time.

  Anything that needs more goes in a script file in the scratchpad, run with `bash <file>`.
- Stay at the worktree's root. A `cd` into a subfolder moves the session's working directory, and the plugins load from it.

### The lead's worktrees

The lead's section. For a spec's integration branch or a `fix-<name>` branch:

1. From the main checkout, after `git fetch origin`: `git worktree add .claude/worktrees/<name> -b <branch> origin/main`. Claude Code's cleanup leaves a worktree made this way alone.
2. Copy `.claude/settings.local.json` into it, then run `pnpm install` and `pnpm fetch:conpty` there.
   - `.worktreeinclude` copies that file only for worktrees Claude Code creates.
   - The file must hold `"syncClaudeAiSkills": false` and `"syncClaudeAiPlugins": false`, which hide claude.ai's synced skills and plugins. Only that untracked file can set them, and the SessionStart note warns when they're missing.
3. The spec runs in a new `claude` session started inside the worktree, so the hooks, the language servers, the plugins and the settings are the worktree's own. Ask the owner to start it, and stop there.
   - After EnterWorktree from the main checkout, hooks and language servers keep reading the main checkout's files.
   - A one-commit fix may enter its worktree that way all the same. Then `cargo` and `pnpm build` decide, never a language server.

## Tools

- **Under `.claude/skills/`:** frontend-design and typescript-native-lsp, vendored and pinned; rust-analyzer's language-server manifest, the repo's own; and the project skills `marshell-ship`, `marshell-live-check`, `agy-ask` and `ticket-loop` (the builders' and writers' preloaded loop). Each vendored folder's `VENDOR.md` has its commit and its refresh steps. Vendored files aren't edited, and a refresh is its own PR.
- **Language servers:** use them for definitions, references and types before grepping. When a server and the build disagree, `cargo` and `pnpm build` decide.
- **frontend-design:** `docs/PLAN.md` and `.claude/rules/ui.md` win over it wherever they speak.
- **`/code-review`** means Claude Code's built-in review. Matt Pocock's is always named in full, `/mattpocock-skills:code-review`.
- **Project MCP servers come only through agents.** The lead loads no project MCP server: `.claude/settings.json` lists every `.mcp.json` server in `disabledMcpjsonServers`, which rejects it in every permission mode, bypass included. Claude Code's own `claude-artifacts` server stays on for the lead. `.mcp.json` stays for the other harnesses, and a server added there goes on that list too. `webview` is in the live checker's file alone; `context7` and `microsoft-learn` are in the builders', the setup writer's and the scout's. An agent file defines each server inline, since a bare name resolves through `.mcp.json` and is rejected with it.
- **No dynamic workflow** (the Workflow tool, `/batch`, `ultracode`) and no agent team unless the owner asks for one in this session. `/setup-review` is the owner's to type.
- **Cargo:** `CARGO_BUILD_JOBS=4` is set for every session and agent, under the cargo lock (Running agents). Run cargo and pnpm checks in the foreground, one command per call.
- **Editing:** change files with Edit and Write. A Python or shell heredoc that rewrites a file fails often here, and it goes around the file guard.
- **The guards:** a hook's refusal is the rule, and it says why. Don't reach the same end another way.
- **The pre-merge gate** (from the global setup, `Doofess/claude-setup`): a hook refuses `gh pr merge` until the `pre-merge-review` skill has recorded a review of the PR's head commit. `marshell-ship` checks that the gate is live, then goes through it. Never merge another way.

## Live check (Windows)

The live checker runs it with the `marshell-live-check` skill, once per spec (Flow):

- its `live-check.ps1 start` runs `pnpm tauri dev` against scratch homes; never run a bare `pnpm tauri dev`;
- the webview is driven through the `webview` MCP server over CDP;
- only what it started is stopped.

A check that needs real mouse or keyboard input (the tray, a native menu, a notification, the window frame) stays with the lead and runs with the owner, because it shares the desktop the owner is working on. When the live checker needs the owner, it stops and reports to the lead. Agent sessions in a live check are ones the check starts for it. Pressing Enter in one is part of the check, never part of the feature.

## Sessions

The lead's section.

- One spec per session, and a new session for the next one. The spec, its tickets and `git log` are the memory. After a compaction or a resume, read the SessionStart note and the spec's open tickets before anything else, and trust them over recollection.
- When the next piece of work needs nothing from this conversation, say so. After a spec, or a run of many worktree agents, it starts in a new `claude` session, not only after `/clear`, in case the language servers belong to the session (the owner's ruling of 2026-12-06, #334); otherwise the owner can `/clear`.
- Project history (rulings, leftovers, lessons) goes in the wiki, under the global rules' Memory section. Auto memory keeps only the owner's preferences and corrections, and a fact about the code goes in the repo, where every agent reads it.

## Compact instructions

The lead's section.

When compacting, keep:

- the worktree's path and its branch;
- the spec's and the tickets' numbers, and the frontier;
- each builder's branch and head;
- every ruling made;
- failing test names;
- the review round and the head it covered;
- live-check state: PIDs started, the scratch `MARSHELL_HOME` and `MARSHELL_CLAUDE_SETTINGS`.

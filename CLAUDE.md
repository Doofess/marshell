@AGENTS.md
@SCOPE.md

<!--
For whoever edits this file. It loads into every session and into every worker and reviewer, so each line is read on
every task. Add a line only for something Claude can't find by reading the repo and has already got wrong, or would
have to rediscover every session. Everything else has a better home: a rule for one folder in .claude/rules/, a
procedure in a skill, a rule with no exceptions in a hook or a deny rule, a rule every agent needs in AGENTS.md.
.claude/rules/*.md cite this file's "Live check" heading and AGENTS.md's "Gotchas" heading by name, so keep those names.
-->

# Claude Code in Marshell

The rules every agent shares are above, imported from `AGENTS.md` and `SCOPE.md`. This file adds only what is specific to Claude Code and to the tool set this repo is worked with: which path a piece of work takes, how a slice runs, and how worktrees, subagents, reviews and the tools are used here.

## Which path the work takes

- **A question, or something to find out:** answer it. No branch.
- **A bug whose cause isn't known:** `superpowers:systematic-debugging` first. The fix then takes one of the next two paths.
- **A change that fits one commit in one area, with nothing left to decide:** a branch named for it (`fix-<name>`), a failing test first where behaviour changes, then `marshell-ship`. No plan file and no ledger.
- **More than one task, or a product or UX question still open:** a slice, below. Work that isn't a numbered phase runs the same steps, with the branch and the plan named for it.
- **A release:** `docs/RELEASING.md`, and only when the task is a release.

## How a slice runs

Superpowers' skills carry the method. Where a skill's default differs from a step here, the step wins. Every step runs in a session started inside the slice's worktree (see Worktrees).

1. **Decisions.** `superpowers:brainstorming`, with two changes:
   - The open product, UX and scope questions go to the user through AskUserQuestion.
   - The design doc is the slice's "Slice <x> decisions (<date>)" list in `docs/PLAN.md` §9, numbered. No file goes under `docs/superpowers/specs/`.

   A decision that is your own ruling says so, for the user to overturn. The list is committed on the slice's branch, or ahead of the build on a `plan-<x>` branch of its own.

   Don't offer brainstorming's visual companion. Its scripts kill a PID read from a file and `rm -rf` a folder from a variable, out of the guards' sight. Use AskUserQuestion previews for layouts instead.
2. **Plan.** `superpowers:writing-plans` writes `docs/superpowers/plans/<date>-phase-<x>-<name>.md`, and its Spec line names the §9 list. The plan is committed on a branch `phase-<x>`, in the slice's own worktree, before any task.
3. **Plan review.** Before any task runs, two `Plan` agents check the plan side by side:
   - one against the code as it is: every path, signature, command and expected output;
   - the other against the §9 decisions and `docs/PLAN.md`: a decision with no task, and the copy, keyboard and accessibility rules.

   Fold their findings into the plan as a second commit. A finding only the user can settle goes to the user.
4. **Build.** `superpowers:subagent-driven-development`, with `worker` as the implementer.
   - **The exception:** use `superpowers:executing-plans` instead, with no worker, when the plan has one or two tasks or its tasks share more state than a brief can carry.
   - **What the user is asked:** the method is settled here, so writing-plans asks the user only whether the plan is right.
   - **The ledger:** `.superpowers/sdd/<plan basename>/progress.md`, gitignored, inside the worktree.
   - **Rulings:** this replaces the skills' "Rulings, not stalls" wherever the two differ. A ruling settles what the decisions, `docs/PLAN.md`, `docs/research/` and the code already imply. Where they don't say what a person should see or be able to do, the answer is the user's: ask, even mid-plan. SCOPE.md's "Ask the user first" list always stops the run.
5. **Record.** The ledger's rulings that change what a person using Marshell gets go into §9 under "Settled while it was built", each marked as a ruling.
6. **Live check,** where the plan's exit criteria need the real app (below). Its findings go in `docs/research/<date>-<topic>-live-check.md`, and a fix that comes out of it gets its failing test first.
7. **Final review.** `marshell-reviewer` reads the whole branch: give it the review package's path, the plan's path and the plan's Review Focus.
   - Then one fix pass and one scoped re-review.
   - Minors left open go in the PR's Known limits.
   - Anything graver left open goes to the user before the PR.
8. **Ship.** `marshell-ship` runs CI's checks, the PR, the pre-merge review, the merge and the cleanup, in place of finishing-a-development-branch's menu. The ledger is deleted only after the merge.

## Worktrees

`AGENTS.md` (Working rules) gives every branch its own worktree and keeps the main checkout on `main`. In Claude Code:

1. From the main checkout, after `git fetch origin`: `git worktree add .claude/worktrees/<name> -b <branch> origin/main`. Claude Code's cleanup leaves a worktree made this way alone, and the plan's ledger lives inside it.
2. Copy `.claude/settings.local.json` into it, then run `pnpm install` and `pnpm fetch:conpty` there.
   - `.worktreeinclude` copies that file only for worktrees Claude Code creates.
   - The file must hold `"syncClaudeAiSkills": false` and `"syncClaudeAiPlugins": false`, which hide claude.ai's synced skills and plugins. Only that untracked file can set them, and the SessionStart note warns when they're missing.
3. A slice runs in a new `claude` session started inside the worktree, so the hooks, the language servers, the vendored plugins and the settings are the worktree's own. Ask the user to start it, and stop there.
   - After EnterWorktree from the main checkout, hooks and language servers keep reading the main checkout's files.
   - A one-commit fix may enter its worktree that way all the same. Then `cargo` and `pnpm build` decide, never a language server.

- In a worktree session, git runs as plain single commands from the worktree's root. These are all refused:
  - git aimed at the main checkout or a sibling worktree (`git -C`, a `cd` first);
  - git inside `$(...)`;
  - a command put together at run time.

  Anything that needs more goes in a script file in the scratchpad, run with `bash <file>`.
- Stay at the worktree's root. A `cd` into a subfolder moves the session's working directory, and the vendored plugins load from it.
- These steps replace using-git-worktrees' choice of tool and folder.

## Subagents

Delegate for one of three reasons:

- the work is a plan task that a brief can carry whole;
- its output is long and won't be needed again;
- it needs a reader who hasn't seen the reasoning.

A subagent doesn't give a better answer than this session would. Work that needs the user stays here, and so does a quick change: a fresh subagent first has to gather what this session already knows.

| Work | Agent |
| --- | --- |
| A plan task | `worker` (Sonnet). Pass `effort: high` for high-risk code, and `model: opus` from the fix loop's fourth round |
| A wide search, or "where is this used" | `Explore`, or `agy-ask` when the sweep is long |
| Long reads and web research (versions, release notes, API docs) | `agy-ask` |
| The plan review | `Plan`, two side by side |
| A task's review | `general-purpose` with `model: sonnet`, or `model: opus` for high-risk code |
| The whole-branch review | `marshell-reviewer` |
| A side job that needs this conversation | a fork |

High-risk code is the pty and ConPTY code, the local API's guard and token handling, config and instruction-file writes, parsers, and anything concurrent.

Two or three subagents run at once wherever they can't collide, and never more than three, because every report lands in this session's context. One writes at a time and the rest read:

- **Before the plan:** two or three `Explore` agents, one area each: the feature's folder under `src/features/`, its module under `crates/core/src/`, and the decisions and research notes that bind it.
- **The plan review:** the two `Plan` agents of step 3.
- **The build:** the next task's worker starts while the last task's reviewer is still reading, when the pre-flight table shows the two tasks share no file and no interface.
  - Make the review package before that worker starts.
  - A finding against the earlier task is fixed once the running worker has reported. Its re-review package starts at the head recorded just before the fix.
  - No further task starts while a finding is open.
  - Tasks that share a file or an interface wait for the review.
- **Several failures with different causes:** `superpowers:dispatching-parallel-agents`, one read-only agent per failure. The fixes land one at a time.

- `worker`, `marshell-reviewer` and `general-purpose` load this file and its imports. `Explore` and `Plan` don't: say in the prompt that the work is read-only, which folders to search, and which docs are binding.
- A subagent sees nothing of this conversation and can't ask the user. A question in its report is yours to answer from the decisions, or to take to the user.
- A subagent runs in the background, and its report arrives as a notification in a later turn. Until then its task isn't ticked, nothing that depends on it starts, and the user isn't told it is done.
- A report is a claim. Before a task's ledger line, check it against git:
  - the commits exist;
  - `git diff --stat` shows only the files the brief names;
  - the report quotes the test command with its result line.

  The task's reviewer reads the diff. Read it yourself as well for high-risk code.
- One worker at a time, in the slice's worktree: two writers in one checkout collide.
  - Don't give a worker a worktree of its own (`isolation: worktree`) to get around that.
  - Such a worktree is cut from `origin/main` without the slice's commits.
  - It also runs a second cargo build beside the first, on a PC where more than four jobs run rustc out of memory.
- Ask for a short report: paths with line numbers and commands with their result lines, never pasted files or whole logs.
- A fork has read the reasoning, so a fork never reviews.
- **Antigravity (`agy-ask`):** headless and read-only. It runs on the user's Antigravity plan, which has room to spare. It never writes code, edits files or decides anything, and its report is a claim like any other.
- No dynamic workflow (the Workflow tool, `/batch`, `ultracode`) and no agent team unless the user asks for one in this session.

## Reviews

A slice passes three gates, and none stands in for another:

- each task's review (step 4);
- `marshell-reviewer` on the whole branch (step 7);
- the pre-merge review of the PR's head commit (`marshell-ship`).

- Every reviewer here, `/code-review` included, grades as `AGENTS.md` (Working rules) says. A finding is checked against the code before anything changes, then fixed or answered as that section says.
- On a high-risk slice, from time to time, add a second opinion from another model family: `agy-ask` with the review package, after `marshell-reviewer`. Its findings are triaged like any other.

## Agent skills

### Issue tracker

GitHub Issues on `Doofess/marshell`, through `gh`; pull requests are not a request surface. See `docs/agents/issue-tracker.md`.

### Triage labels

The five default labels, each named after its role: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: `GLOSSARY.md` at the root, and `docs/adr/`. See `docs/agents/domain.md`.

## Tools

- **Under `.claude/skills/`:**
  - superpowers and frontend-design, vendored and pinned;
  - the language-server plugins: rust-analyzer's manifest is the repo's own, and typescript-native-lsp is vendored and pinned.

  Each vendored folder's `VENDOR.md` has its commit and its refresh steps. Vendored files aren't edited, and a refresh is its own PR.
- **Language servers:** use them for definitions, references and types before grepping. When a server and the build disagree, `cargo` and `pnpm build` decide.
- **frontend-design:** `docs/PLAN.md` and `.claude/rules/ui.md` win over it wherever they speak.
- **`superpowers:diagnosing-superpowers`:** denied in `.claude/settings.json`, because it packages session transcripts for a public issue upstream.
- **MCP servers:** `webview` is the dev app's webview, for live checks only. `microsoft-learn` and `context7` are documentation: a query to them names a library or an API and a topic, never project details, paths or code.
- **Cargo:** `CARGO_BUILD_JOBS=4` is set for every session and subagent, because more jobs run rustc out of memory on this PC. Run cargo and pnpm checks in the foreground, one command per call.
- **Editing:** change files with Edit and Write. A Python or shell heredoc that rewrites a file fails often here, and it goes around the file guard.
- **The guards:** a hook's refusal is the rule, and it says why. Don't reach the same end another way.
- **The pre-merge gate** (from the global setup, `Doofess/claude-setup`): a hook refuses `gh pr merge` until the `pre-merge-review` skill has recorded a review of the PR's head commit. `marshell-ship` checks that the gate is live, then goes through it. Never merge another way.

## Live check (Windows)

Run it with the `marshell-live-check` skill:

- its `live-check.ps1 start` runs `pnpm tauri dev` against scratch homes; never run a bare `pnpm tauri dev`;
- the webview is driven through the `webview` MCP server over CDP;
- only what it started is stopped.

It runs in this session, never in a subagent: it shares the desktop the user is working on, and it may have to ask them. Agent sessions in a live check are ones you start for it. Pressing Enter in one is part of the check, never part of the feature.

## Sessions

- One slice per session, and a new session for the next one. The plan, the ledger and `git log` are the memory. After a compaction or a resume, read the SessionStart note and the ledger before anything else, and trust them over recollection.
- When the next piece of work needs nothing from this conversation (a slice has merged, another begins), say so, so the user can `/clear`. Whatever the next session needs and can't find in the plan, the ledger or `docs/PLAN.md` goes in a project note in auto memory first.
- Auto memory is for this PC's session state: what is pending and what comes next. A fact about the project goes in the repo, where every agent and every PC reads it.

## Compact instructions

When compacting, keep:

- the worktree's path and its branch;
- the plan's and the ledger's paths;
- the current task and its BASE commit;
- every ruling made;
- failing test names;
- the review round and the head commit it covered;
- live-check state: PIDs started, the scratch `MARSHELL_HOME` and `MARSHELL_CLAUDE_SETTINGS`.

---
name: marshell-ship
description: Use before opening a pull request in this repo, or marking a spec's draft PR ready.
---

# Ship a Marshell branch

The branch is a spec's integration branch, after its end review, or a one-commit fix branch. Which issues each one closes, and when, is in "How work closes" in `docs/agents/issue-tracker.md`. A failure on the branch goes to the builder who owns the failing file (`CLAUDE.md`'s roster), and the step that found it runs again after their commit.

## 1. Run what CI runs

The test runner runs these in the branch's worktree, in `.github/workflows/ci.yml`'s order, and reports each command with its result line. The PR quotes the counts.

```
pnpm install --frozen-lockfile
pnpm fetch:conpty
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace -j 4
pnpm check:generated
pnpm test
pnpm test:claude
pnpm build
pnpm tauri build --no-bundle
```

- `cargo fmt --all --check` fails: the builder runs `cargo fmt --all` and commits.
- `check:generated` fails: the builder runs `cargo test -p marshell-protocol` and commits `src/generated/`, never edited by hand.
- CI also runs the two S6 throughput tests in release (`s6_raw_conpty_50mb`, `s6_throughput_50mb`). When the branch touches the pty or the pty WebSocket, you name them in the test runner's brief; it runs them only then.
- Any other failure is a bug in the branch. A cause that isn't known goes through `/mattpocock-skills:diagnosing-bugs`.

## 2. Open the pull request

Push the branch. For a spec, implement-spec may already have opened a draft PR: set its body with `gh pr edit <n> --body-file <file>`, then `gh pr ready <n>`. Otherwise open the PR with `gh pr create`. The body has these sections:

```markdown
## What it does

<What the person using Marshell gets, by feature, in a few bullets. Name the spec's decisions it implements.>

Closes #<n>

## Live check

<What the live checker ran in the real app and the result, linking docs/research/<date>-<topic>-live-check.md. Or "None: <why the criteria don't need one>.">

## Known limits

<What's deliberately not done, minors left open from the end review with a link to the leftovers issue, and anything verified only on Windows.>

## Checks

- `cargo fmt --all --check`: clean.
- `cargo clippy --workspace --all-targets -- -D warnings`: clean.
- `cargo test --workspace -j 4`: <N> passed, <N> ignored.
- `pnpm check:generated`: ok.
- `pnpm test`: <N>/<N> passed.
- `pnpm test:claude`: <N>/<N> passed.
- `pnpm build`: ok.
- `pnpm tauri build --no-bundle`: ok.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
```

- **Closing lines:** one `Closes #<n>` line per issue the branch lands: the spec and every ticket, or the fix's own issue.
- **Leftovers:** minors left open get one issue, `gh issue create --label needs-triage`.

Every count comes from the test runner's run on this head. A section with nothing to say says so in one line.

## 3. CI, review and merge

1. **Wait for CI** in the foreground: `gh pr checks <n> --watch --interval 30`, with a 10-minute timeout on the call. When the timeout hits first, run it again until it finishes.
2. **The known flake:** a failure in `a_status_line_update_does_not_cancel_the_held_done` is the known hook timing flake. It gets one rerun (`gh run rerun <run id> --failed`), and the PR summary names it. Any other failure, or a second failure of that test, is a real failure.
3. **Check that the pre-merge gate is live.** Run `echo gh pr merge 999999` with the Bash tool.
   - The gate reads merge text anywhere in a command, so it must refuse the call ("Merge refused: could not read PR 999999 …").
   - If the command runs and prints the text instead, the gate's hook isn't loaded. Stop and tell the user; don't merge.
   - A missing Python or `~/.claude/skills/pre-merge-review/gate.py` refuses every shell call instead, with a hook error, and the SessionStart note names the cause.
4. **Pre-merge review:** follow the `pre-merge-review` skill for the PR's URL: auto-merge off, `/code-review` at `high` on the head commit, triage, fixes, record. New commits mean a new head and a new review.
   - **A guard-parser PR has a round budget:** one whose diff changes `guard-shell.mjs`, `git-guard.mjs`, `git-calls.mjs`, `shell-words.mjs` or `route-cargo.mjs` in `.claude/hooks/`. It fixes only findings it introduces; a hole `main` already has is filed on #265 and marked `not changed`. The first two fix rounds fix all of its own findings. The third fixes only its regressions and Important findings and files the rest on #265, and the review after it only records. This is the owner's standing answer to the skill's third-round question.
5. **Merge:** once CI is green and the review is recorded for the current head, `gh pr merge <n> --merge --match-head-commit <head sha>` (the repo's style). `<head sha>` is the full 40-character `headRefOid` from `gh pr view <n> --json headRefOid`. The gate compares the whole value and refuses a short one.
6. **Fast-forward the main checkout.** The main checkout is the first path that `git worktree list` prints (`C:/dev/Airport` on the desktop).
   - **From a worktree session,** don't run git against it: `CLAUDE.md` (Worktrees) says that is refused. Ask the user to run `git -C <main checkout> pull --ff-only` in a terminal outside Claude Code, and don't suggest `!`.
   - **From a session in the main checkout,** run `git pull --ff-only`.
7. **After the merge.**
   - For a spec, close the slice issue: `gh issue close <n>`.
   - List the builders' worktrees and branches, the shipped branch's worktree and the scratch folders for the user. Remove them only after their OK: literal paths only, `git branch -D` included. A worktree is removed with `git worktree remove <path>`, and with `--force` only when `git status --porcelain` in it lists untracked files alone.
   - Then, with no OK needed and whether or not the removals ran: if `Get-Process | Where-Object Path -like '<main checkout>\target\debug\*'` lists a process, skip the clean and say so. Write `<main checkout>` there with backslashes, since `-like` compares slashes literally. Otherwise run `cargo clean --profile dev --manifest-path <main checkout>/Cargo.toml` with a 10-minute timeout, since it waits on the cargo lock, and quote its "Removed" line, or its error if it fails. Never stop a process for it. It deletes `target/debug` and keeps `target/release`'s installer: cargo never deletes old artifacts, and on 2026-12-04 `target/debug` held 96 GB.

---
name: marshell-ship
description: Use before opening a pull request in this repo.
---

# Ship a Marshell branch

## 1. Run what CI runs

These are the commands from `.github/workflows/ci.yml`, in its order, plus the Claude Code hook tests. Run them in the branch's worktree, in the foreground, one command per call: a background shell can be killed when memory runs low. Send each one's output to a file in the scratchpad and keep its tail; the PR quotes the counts.

```
pnpm install --frozen-lockfile
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace -j 4
pnpm check:generated
pnpm test
pnpm test:claude
pnpm build
pnpm tauri build --no-bundle
```

- `cargo fmt --all --check` fails: run `cargo fmt --all`, commit, and start again.
- `check:generated` fails: run `cargo test -p marshell-protocol` and commit `src/generated/`. Never edit it by hand.
- CI also runs the two S6 throughput tests in release (`s6_raw_conpty_50mb`, `s6_throughput_50mb`). Run them locally only when the branch touches the pty or the pty WebSocket.
- Any other failure is a bug in the branch: use `superpowers:systematic-debugging`, and don't rerun until it passes.

## 2. Open the pull request

Push the branch and open the PR with `gh pr create`. The body has these sections:

```markdown
## What it does

<What the person using Marshell gets, by feature, in a few bullets. Name the slice decisions it implements.>

## Live check

<What ran in the real app and the result, linking docs/research/<note>.md. Or "None: <why the exit criteria don't need one>.">

## Known limits

<What's deliberately not done, deferred minors from the final review, and anything verified only on Windows.>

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

Every count comes from a run in this session. A section with nothing to say says so in one line.

## 3. CI, review and merge

1. **Wait for CI** in the foreground: `gh pr checks <n> --watch --interval 30`, with a 10-minute timeout on the call. When the timeout hits first, run it again until it finishes.
2. **The known flake:** a failure in `a_status_line_update_does_not_cancel_the_held_done` is the known hook timing flake. It gets one rerun (`gh run rerun <run id> --failed`), and the PR summary names it. Any other failure, or a second failure of that test, is a real failure: fix it on the branch.
3. **Check that the pre-merge gate is live.** Run `echo gh pr merge 999999` with the Bash tool.
   - The gate reads merge text anywhere in a command, so it must refuse the call ("Merge refused: could not read PR 999999 …").
   - If the command runs and prints the text instead, the gate isn't live. The cause is a missing Python, a missing `~/.claude/skills/pre-merge-review/gate.py`, or the hook not loaded. Stop and tell the user; don't merge.
4. **Pre-merge review:** follow the `pre-merge-review` skill for the PR's URL: auto-merge off, `/code-review` at `high` on the head commit, triage, fixes, record. New commits mean a new head and a new review.
5. **Merge:** once CI is green and the review is recorded for the current head, `gh pr merge <n> --merge --match-head-commit <head sha>` (the repo's style). `<head sha>` is the full 40-character `headRefOid` from `gh pr view <n> --json headRefOid`. The gate compares the whole value and refuses a short one.
6. **Fast-forward the main checkout.** The main checkout is the first path that `git worktree list` prints (`C:/dev/Airport` on the desktop).
   - **From a worktree session,** don't run git against it: `CLAUDE.md` (Worktrees) says that is refused. Ask the user to run `git -C <main checkout> pull --ff-only` in a terminal outside Claude Code, and don't suggest `!`.
   - **From a session in the main checkout,** run `git pull --ff-only`.
7. **Clean up after the merge.**
   - Delete the plan's ledger folder (`.superpowers/sdd/<plan basename>/`) by its literal path.
   - List the slice's worktrees, branches and scratch folders for the user. Remove them only after their OK: literal paths only, `git branch -D` included.

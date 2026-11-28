---
name: agy-ask
description: Use when read-only side work would fill this session's context or cost Claude tokens (a wide repo search, reading long docs or logs, web research on versions, APIs or release notes), or when a high-risk slice wants a second opinion from another model. Runs Antigravity (agy) headless in read-only plan mode. Never for coding, editing files or making decisions.
---

# Ask Antigravity

agy (Antigravity CLI) runs on the user's own Antigravity plan, which has room to spare, and on a different model family. Hand it read-only side work. It never writes code, edits files or decides anything; the user's decisions and this session's rulings stay here.

## Good uses

- **Sweeps:** a wide search over the repo or a dependency's source, such as "where is X used" or "which files handle Y", returned as paths with line numbers.
- **Long reads:** reading long docs, logs or a big diff, and returning only what matters.
- **Web research:** current versions, release notes, API references, and known issues with links.
- **A second opinion:** a review of a high-risk slice after `marshell-reviewer`, from time to time. High-risk means the pty and ConPTY code, the local API guard, and config or instruction-file writes.

Not for: writing or editing anything, running checks or builds, live checks, choosing between options, and anything on SCOPE.md's "Ask the user first" list.

## Run it

From the worktree's root, in the foreground. Give the Bash call a timeout a little above `--print-timeout`, at most 600000 ms:

```
agy --mode plan --sandbox --print-timeout 540s -p "<brief>" > "<scratchpad>/agy-<topic>.txt" 2>&1
```

- **`--mode plan`** keeps it read-only. On 2026-11-28 a write request in plan mode was refused, and agy drafted a plan in its own data folder instead.
- **`--sandbox`** restricts its terminal.
- **Put the prompt in a file** for a long brief, and pass "Read <path> and do what it asks".
- **Output:** read the output file, not the console. For a review, ask it to write its answer to one named file under the scratchpad and nothing else.

## The brief

agy sees nothing of this conversation. It reads `AGENTS.md` and `.agents/rules/` on its own, but not `CLAUDE.md` or `.claude/`. Say in the brief:

- that the task is read-only;
- the absolute paths to read;
- the question;
- the shape of the answer: paths with line numbers, URLs for web facts, grades for a review, and a word limit.

Leave out tokens, credentials and personal details, and anything it doesn't need.

## After it reports

- **Treat the report as a claim.** Open the cited lines and re-check a version or date before acting on it. Triage a review finding like any other: check it against the code, then fix it with a failing test or answer it with the line that makes it wrong.
- **Versions:** agy can update itself during a run. Note `agy --version` before and after, and tell the user if it changed.
- **Failures:** if it isn't signed in, runs out of quota, or times out, do the work here. Don't retry it in a loop.

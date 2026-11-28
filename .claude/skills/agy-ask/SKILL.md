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
agy --mode plan --sandbox --settings '{"permissions":{"allow":[]}}' --print-timeout 540s -p "<brief>" > "<scratchpad>/agy-<topic>.txt" 2>&1
```

- **What stops a write:** headless mode can't ask for permission, so agy auto-denies every file write and every terminal command. A single denied call ends the run with no answer. On 2026-11-28 a write request was refused that way.
- **What the `--settings` part is for:** it empties the allow list for this run only, and nothing is saved.
  - Without it, a command on the user's agy allow list runs even in plan mode. On 2026-11-28, `agy --help`, which is on that list, ran.
  - With it, that same command was auto-denied, and file reads still worked.
- **Never drop it, `--mode plan` or `--sandbox`, and never pass `--dangerously-skip-permissions`.**
  - The user's agy settings hold `dangerouslySkipPermissions: true`; headless runs didn't apply it on 2026-11-28.
  - `--settings` refuses that key ("unknown setting"), so the empty allow list is the guard.
- **What `--mode plan` and `--sandbox` add:** plan mode keeps it planning rather than acting, and the sandbox restricts its terminal. agy may draft a plan in its own data folder (`~/.gemini/antigravity-cli/`).
- **Only reading, searching and the web:** the brief must say "no file writes and no terminal commands; use only your file-read, search and web tools".
- **The answer:** agy prints it to stdout, and the redirect above captures it. Never ask it to write a file, not even its review.
- **Put the prompt in a file** for a long brief, and pass "Read <path> and do what it asks". Reading a file is allowed.

## The brief

agy sees nothing of this conversation. It reads `AGENTS.md` and `.agents/rules/` on its own, but not `CLAUDE.md` or `.claude/`. Say in the brief:

- that the task is read-only: no file writes and no terminal commands, only its file-read, search and web tools;
- the absolute paths to read;
- the question;
- the shape of the answer, printed as its reply: paths with line numbers, URLs for web facts, grades for a review, and a word limit.

Leave out tokens, credentials and personal details, and anything it doesn't need.

## After it reports

- **Treat the report as a claim.** Open the cited lines and re-check a version or date before acting on it. Triage a review finding like any other: check it against the code, then fix it with a failing test or answer it with the line that makes it wrong.
- **Versions:** agy can update itself during a run. Note `agy --version` before and after, and tell the user if it changed.
- **Failures:**
  - **No output:** the file holds `no output produced — a tool required the "…" permission that headless mode cannot prompt for`. The brief let it try a write or a command: tighten the brief once.
  - **Anything else:** if it isn't signed in, runs out of quota, or times out, do the work here. Don't retry it in a loop.

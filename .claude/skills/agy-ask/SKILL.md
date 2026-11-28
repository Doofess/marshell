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

1. Write the brief with the Write tool to a file in the scratchpad: `<scratchpad>/agy-<topic>-brief.md`.
2. Run the skill's script from the worktree's root, in the foreground, with the Bash call's timeout at 600000 ms. The script's own limit of 500 s (plus slack) stays under that. The output file must be under the temp folder, like the scratchpad: the script refuses any other place, because it writes with plain file calls that the file guard doesn't see.

```
node .claude/skills/agy-ask/run.mjs "<scratchpad>/agy-<topic>-brief.md" "<scratchpad>/agy-<topic>.txt"
```

3. Read the answer from the output file. The script prints one line: agy's exit status, the output file, and agy's version before and after.

- **What the script does:** `run.mjs` starts agy itself, from an argument list, with no shell and no stdin. The arguments are fixed:
  - `--mode plan --sandbox --settings '{"permissions":{"allow":[]}}'`;
  - a print timeout (`--timeout <seconds>`, 30 to 500; default 500);
  - a prompt that only names the brief file.

  So no text of the brief, no flag and no redirect ever passes through Bash. A brief may hold backticks, `$` or anything else.
- **The guard:** guard-shell's S9 refuses every other agy run from the shell, apart from `agy --version`, `--help` and `models`. That covers wrappers, pipes, heredocs and other spellings. To search text for the word "agy", use the Grep tool, not a shell grep.
- **What stops a write:** headless mode can't ask for permission, so agy auto-denies every file write and every terminal command. A denied call can end the run with no answer. On 2026-11-28, a brief asking for a write and a command got neither, and no file appeared.
- **Why the empty allow list:** the user's agy allow list would otherwise run a listed command even in plan mode. On 2026-11-28, `agy --help`, which is on that list, ran without it. With it, the same command was auto-denied, and file reads still worked.
- **What can't be turned off:** the user's agy settings hold `dangerouslySkipPermissions: true`, which headless runs didn't apply on 2026-11-28. `--settings` refuses that key ("unknown setting"), so the empty allow list is the guard. Never pass `--dangerously-skip-permissions`; S9 refuses it anyway.
- **Plan files:** plan mode keeps agy planning rather than acting, and the sandbox restricts its terminal. agy may draft a plan in its own data folder (`~/.gemini/antigravity-cli/`).
- **The answer:** agy prints it, and the script writes it to the output file. Never ask agy to write a file, not even its review.

## The brief

agy sees nothing of this conversation. It reads `AGENTS.md` and `.agents/rules/` on its own, but not `CLAUDE.md` or `.claude/`. Say in the brief:

- that the task is read-only: no file writes and no terminal commands, only its file-read, search and web tools;
- the absolute paths to read;
- the question;
- the shape of the answer, printed as its reply: paths with line numbers, URLs for web facts, grades for a review, and a word limit.

Leave out tokens, credentials and personal details, and anything it doesn't need.

## After it reports

- **Treat the report as a claim.** Open the cited lines and re-check a version or date before acting on it. Triage a review finding like any other: check it against the code, then fix it with a failing test or answer it with the line that makes it wrong.
- **Versions:** agy can update itself during a run. The script prints its version before and after, and says so when it changed: tell the user.
- **Failures:**
  - **No output:** the file holds `no output produced — a tool required the "…" permission that headless mode cannot prompt for`. The brief let it try a write or a command: tighten the brief once.
  - **Anything else:** if it isn't signed in, runs out of quota, or times out, do the work here. Don't retry it in a loop.

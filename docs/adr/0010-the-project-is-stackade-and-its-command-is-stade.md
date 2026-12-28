# ADR 0010: The project is StackADE, and its command is `stade`

- Status: accepted
- Date: 2026-12-27, the move of the data 2026-12-28

On 2026-12-27 the owner renamed the project (#722). In their words, "the project is going to be called StackADE. The ADE stands for Agentic Development Environment", and "I just care about it being everywhere".

The decision:

- **The name is StackADE** for people, `stackade` in paths, packages, the hook and host programs, the link and the skill, and `STACKADE_` in environment variables.
- **The command is `stade`,** short for the name ("STADE is good").
- **The owner's data moves once, by a script** (#730): it copies `~/.marshell` to `~/.stackade` and rewrites the copy. The old folder stays as a backup until the owner says to delete it (#722).
- **The app reads the new names only.** It has no fallback to an old name, a second hook tag or a clean-up of old entries, and none is to be added (#722). There is one user, the owner, and uninstalling Marshell before the switch takes its own hooks and skill out (#722).

Dated research and plans, ADR file names and recorded fixtures keep the old name.

## Considered options

- `ade` or `stk` as the command: other developer tools install those.
- The app reading both the old and the new names, and moving the data itself: #722's first plan, replaced by the script.

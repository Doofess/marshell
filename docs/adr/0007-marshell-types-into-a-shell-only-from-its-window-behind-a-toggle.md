# ADR 0007: Marshell types into a shell only from its own window, behind a toggle

- Status: accepted
- Date: 2026-12-08
- Supersedes in part: ADR 0001, its line that Marshell never presses Enter on its own (the `/v1/sessions/{tab}/input` section)

Until 2026-12-08 Marshell never pressed Enter in a tab, and `SCOPE.md` and ADR 0001 said so. Two features of spec #400 need it: a shell panel that follows its tab with `cd`, and a Resume on a live tab whose harness exited that types the resume command at the shell's prompt. The owner decided on 2026-12-08 to allow both, behind a Settings toggle, "Allow Marshell to Input", off by default. The research is `docs/research/2026-12-08-marshell-input-toggle.md`.

The decision:

- **Only Marshell's own window writes.** Never the local API's token routes, the `marshell` CLI or the Marshell skill. Whoever holds the token can reach those routes, and a route that presses Enter behind the token would run commands as the person for any program that reads `run/endpoint.json`. ADR 0001's rule stands for all of them: `/input`, `/fill`, `marshell send` and the skill never press Enter.
- **Only for a listed feature.** The core checks the toggle against an allow list of features, not one global switch. Today the list is the shell panel's `cd` and that Resume. A new feature needs its own entry and the owner's word.
- **Only into a plain shell at its own prompt.** Never into a harness, a running command, an administrator tab, a held tab or a tab waiting on a permission request. The core's prompt state (OSC 133) says where the shell is.
- **Check and write as one step.** Both run under one lock, so a program that comes to the front in between can't receive the text.
- **Text as a bracketed paste, Enter as a separate write.**
- **Always visible.** Each write shows a notice on the tab and puts a line in the log.

## Considered options

- **No toggle:** Resume on a live tab restarts the shell instead, and the shell panel stays where it started. Safe, and the features stay weaker.
- **One global switch, any route:** the CLI and the skill could then press Enter, and the token would be the only guard.
- **Typing without Enter only:** the person presses Enter. It leaves Resume and the `cd` unfinished at a prompt, which is the case the owner wants covered.

## Consequences

- `SCOPE.md`'s "Marshell itself never presses Enter in a terminal" now says Marshell does so only as this ADR allows. The rest of that line stands: agents developing Marshell send no input to a session the user runs.
- `docs/PLAN.md`'s input rule (the delivery rule in §2.5 and the shell panel's `cd` rule) points here. Slice #400's decisions hold the rest.
- The write path is high-risk code: `marshell-reviewer` reads it before it merges.

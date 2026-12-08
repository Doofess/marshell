# ADR 0006: Marshell is a terminal, and the items in its list are tabs

- Status: accepted
- Date: 2026-12-08
- Supersedes in part: ADR 0002, its wording that the app and the docs call a running program a "terminal"

`GLOSSARY.md` called each item in Marshell's list a terminal, and said "a shell means the same thing". On 2026-12-08 the owner found that wrong. In their words: "A terminal is the window that shows text and takes your keystrokes. example terminals -> Windows Terminal, ConEmu, Cmder." Marshell is a terminal. What runs inside one is a shell or a harness.

The decision, as the glossary now has it:

- **Terminal** is the program: the window that shows text and takes your keystrokes. Marshell is one.
- **Shell** is a command-line program that runs in a terminal: sh, bash, zsh, fish, dash, ksh, cmd, Windows PowerShell (`powershell.exe`) and pwsh.
- **Tab** is each item in Marshell's list: one shell or harness running, with its own screen, status and id. Windows Terminal, ConEmu and Cmder call these tabs too. The side pane's tabs are **panel tabs**.
- **Shell tab** replaces "plain terminal": a tab that isn't running a harness.
- **Tab id** and **tab label** replace "terminal id" and "terminal label".
- **Session history** is the name of the feature that lists past sessions (today "History"). A **conversation** is the content within a session, not another word for a session (owner, 2026-12-08, #392).

ADR 0002 stands where it says the code keeps its session and tab names and the `/v1/sessions` routes. Only its wording that the app and the docs say "terminal" for an item changes: they say tab.

Scope: this ADR and `GLOSSARY.md` only. The UI copy, `docs/PLAN.md` and the other docs keep "terminal" until a separate slice renames them. That slice is the follow-up. Until then, `GLOSSARY.md` wins where they disagree.

## Considered options

- **Pane** for each item: it already means the side pane, and no terminal calls its tabs panes.
- **Shell** for each item: a harness can run in a tab without a shell being the thing you use, so the word leaves harnesses out.
- Keep "terminal" for each item: it clashes with what Windows Terminal, ConEmu and Cmder mean, and with Marshell being a terminal itself.

## Consequences

- The UI copy and `docs/PLAN.md` rename as a later slice. Until it ships, they say "terminal" where the glossary says tab, and `src/lib/terminalWording.test.ts` still guards the old wording.
- The code needs no change: it already says tab (`tab_id`, `SessionInfo`), as ADR 0002 records.
- The Launcher's "New terminal" sheet and the "History" page keep their titles until that slice.

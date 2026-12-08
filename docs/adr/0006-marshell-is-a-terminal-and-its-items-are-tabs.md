# ADR 0006: Marshell is a terminal, and the items in its list are tabs

- Status: accepted
- Date: 2026-12-08
- Supersedes in part: ADR 0002, its sentence "New code says 'terminal'" now, and its wording that the app calls a running program a "terminal" when #397 ships

`GLOSSARY.md` called each item in Marshell's list a terminal, and said "a shell means the same thing". On 2026-12-08 the owner found that wrong. In their words: "A terminal is the window that shows text and takes your keystrokes. example terminals -> Windows Terminal, ConEmu, Cmder." Marshell is a terminal. What runs inside one is a shell, a harness or another program.

The decision, as the glossary now has it:

- **Terminal** is the program: the window that shows text and takes your keystrokes. Marshell is one.
- **Shell** is a command-line program that runs in a terminal: sh, bash, zsh, fish, dash, ksh, cmd, Windows PowerShell (`powershell.exe`) and pwsh.
- **Tab** is each item in Marshell's list: one shell, harness or other program running, with its own screen, status and id. Windows Terminal, ConEmu and Cmder call these tabs too. The side pane's tabs are **panel tabs**.
- **Shell tab** replaces "plain terminal": any tab that isn't running a harness.
- **Tab id** and **tab label** replace "terminal id" and "terminal label".
- **Session history** is the name of the feature that lists past sessions (today "History"). A **conversation** is the content within a session, not another word for a session (owner, 2026-12-08, #392).

ADR 0002 stands where it says the code keeps its session and tab names and the `/v1/sessions` routes. Its sentence "New code says 'terminal'" changes now: new code says tab, as `tab_id` does. Its wording that the app calls an item a terminal changes when #397 ships.

Scope: this ADR and `GLOSSARY.md` only. #397 is the rename slice. Until it ships, on-screen copy and `docs/PLAN.md` keep their current words ("terminal", "History"), new copy matches the screen around it, and a review doesn't flag those words. The glossary's words apply to docs and agent prose.

## Considered options

- **Pane** for each item: it already means the side pane, and no terminal calls its tabs panes.
- **Shell** for each item: a harness can run in a tab without a shell being the thing you use, so the word leaves harnesses out.
- Keep "terminal" for each item: it clashes with what Windows Terminal, ConEmu and Cmder mean, and with Marshell being a terminal itself.

## Consequences

- #397 renames the UI copy and `docs/PLAN.md`: the Launcher's "New terminal" sheet, the "History" page and the history UI's "conversation" for a whole past session among them. It also updates `src/lib/terminalWording.test.ts`, which guards the on-screen wording until then.
- The code needs no change: it keeps its names (`SessionInfo`, `/v1/sessions`, `terminal_id`, `MARSHELL_TERMINAL_ID`, `Conversation`, `ConversationView`), as ADR 0002 does for session and tab. New code says tab, as `tab_id` does.

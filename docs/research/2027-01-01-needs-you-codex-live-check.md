# Needs-you live check, part 2 of 3: Codex CLI, copying out of Git Bash (spec #791)

- **Date:** 2027-01-01, from 12:50 (times are local).
- **Build:** `needs-you-762-785` at `bba92eb6` (the code of `7959a24c`) under `pnpm tauri dev`, on Windows 11. Codex CLI 0.180.0, GPT-6 Luna.
- **Home:** a new scratch `STACKADE_HOME` and user folders; `CODEX_HOME` a signed-in test home. StackADE's own 8 hook entries were trusted there.
- **Data:** scratch project folders (two of them `git init`ed); short prompts asking for empty files, sleeps and one-line questions.
- **How it was driven:** the webview over CDP. Banners were read from Windows' notification history, rows from the page, Codex's screens from the tab's peek. `document.hasFocus` was stubbed to false while banners were counted; the dev window stayed in the background. Raw OSC 7501 reports and hook bodies were not captured.

## Codex CLI's waits

| Wait | Result | What was seen |
| --- | --- | --- |
| Hooks review, launched tab not on screen | pass | "Hooks Need Review" 5 s after Start, one banner, one reminder at 60 s ("for you to review its hooks"). "Trust all and continue" ends it: the row says Idle. |
| Folder trust, `codex` typed in PowerShell, tab not on screen | pass | "Asks to Trust This Folder", one banner, one reminder at 60 s ("for you to trust this folder"). Enter ends it at once. |
| Folder trust, launched, tab not on screen | pass | Same words about 2 s after Start, one banner. Enter ends it. The one-minute reminder was not waited for here. |
| A command (Manual mode) | pass | "Wants to Run Command", one banner, one reminder at 60 s ("to run a command"). Enter ends it: Working, then Done with one Done banner. |
| A blocking question (Plan mode, `request_user_input`) | pass | "Has a Question", one banner, one reminder at 60 s ("for an answer"). Enter on the option ends it; Done. |
| A queued question (`request_user_input_async`) | pass | "Has a Question" while the turn runs, one banner, one reminder at 60 s. The answer (Shift+Left, Enter) ends it; the row goes back to Thinking. |

The folder-trust question showed before any hook of that session, so the status query was answered through the bundled ConPTY (inferred: the bytes were not captured).

A waiting row's spoken name for a question, a folder to trust and hooks to review is "Needs you: question".

## #796: answers at a command, with banners counted

| Answer | Result | What was seen |
| --- | --- | --- |
| `y`, the command runs 90 s | pass | Working within 3 s; one banner in all, **no "has waited 1 min"** (#719). |
| `p`, the command runs 75 s | pass | The same: one banner, no reminder, one Done banner at the end. |
| No (option 3) | pass | Idle within 2 s, one banner, nothing in the next 70 s. |
| Esc | pass | Idle within 1 s, one banner, nothing in the next 70 s. |
| A no to a subagent after its parent finished | pass | Row: Done, then "Running Command", then "Wants to Run Command" (one banner); after the no, Done again with the first Done's time, no second Done banner. |

## Ctrl+C on a highlight, and "Mouse copies and pastes"

Each copy was pasted into another tab: Codex's into Git Bash and PowerShell, PowerShell's into Git Bash, Git Bash's into PowerShell. Each text was the check's own marker, compared and never printed.

| Where | Setting off (default) | Setting on |
| --- | --- | --- |
| Git Bash, `sleep` running | pass: letting go copies nothing; Ctrl+C copies, clears the highlight, and the command goes on | pass: letting go copies; Ctrl+C copies too, the command goes on; right-click pastes |
| PowerShell tab, `Start-Sleep` running | pass: letting go copies nothing; Ctrl+C copies and the command goes on (whether the highlight cleared was not looked at) | pass: letting go and Ctrl+C both copy, the command goes on |
| Codex composer (Codex reads the mouse) | pass: a plain drag highlights, letting go copies nothing, Ctrl+C copies, the draft stays | pass: Shift+drag copies on release and with Ctrl+C; right-click pastes |

The drags, clicks and right-click were synthesized mouse events in the webview; the keys went through CDP.

- **Seen:** a highlight on Codex's grey composer row cannot be seen. The pixels there go from `62,62,62` to `60,60,60`; on the dark background a highlight goes from `36` to `58`. The text is highlighted all the same (Ctrl+C copies it). Dark theme; not compared with `main`.

## Left to the lead

- Highlighting, right-click and Ctrl+C with a real mouse and keyboard.
- The copy after a drag held for several seconds (#792).
- Pasting into another program's window.
- The banners' look and a click on one.

## What is not StackADE's

- Codex 0.180.0 asked to trust a folder only in a git repository. In three plain folders, `codex` typed in PowerShell showed no question and the row raised none (the first of the three ran before a Windows sandbox was set up in the test home).
- Before that, a typed `codex` showed "Set up the Codex agent sandbox"; the row raised no wait (sandbox menus are out of #791's scope). "Use non-admin sandbox" was chosen.

## Record points

- **Two queued questions in one turn:** two banners, about 4 s apart, one per question. **One answer took the wait off the row** although Codex still showed the second question ("LF or CRLF?"): the row said "Thinking" and did not ask again. `docs/PLAN.md` says a queued question is a wait "until the next message".
- **A yes (`y`) to a subagent whose parent's turn had ended:** the row went back to "Done · ok" and said so for the 40 s the command ran, then "Thinking" from the command's end, still so 70 s later, until the next turn. No banner after the ask's. This is the limit `docs/PLAN.md` names (no `SubagentStop`).
- **Two subagents asking at once:** Codex shows one prompt, and the next when it is answered. Two banners came 4 s apart, and **one** one-minute reminder. The row kept "Wants to Run Command" after the first answer and left it after the second; it then said "Working" while the parent waited, as Codex did.
- **A queued question from a subagent:** not reproduced. The subagent's transcript shows no question (it wrote to its parent and said "done"), and the row raised none.
- **Not covered:** a queued question followed by a switch to another agent's thread; `codex exec` from a turn (its question, its `SessionEnd`); hook bodies whole (no logging hook was added to Codex); a failed turn.

## Seen beside the check

- **An idle Codex tab said "Working" for about 2 s once a minute** (every 61 s, from its launch at 12:53 to the last reading at 13:35:36): the launched tab that never had a turn, whose row reads "Status Limited". It raised no banner. The tab with turns did not do it. Cause not looked into; not compared with `main`.

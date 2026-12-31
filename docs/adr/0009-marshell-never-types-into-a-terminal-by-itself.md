# ADR 0009: StackADE never types into a terminal by itself

- Status: accepted
- Date: 2026-12-25
- Supersedes: ADR 0007. ADR 0001's line that StackADE never presses Enter on its own holds again without exception.

ADR 0007 let StackADE type one line and press Enter, behind "Allow StackADE to Input": Resume on a tab whose harness had exited while its shell still ran. The owner decided on 2026-12-25 that such a tab offers no Resume, since the conversation can be resumed from History. The toggle had no other use, so it went too (#606, #607).

The decision:

- **StackADE never types a command line of its own into a terminal, and never presses Enter in one.** No setting allows it.
- **Resume of a live tab's conversation lives in History.** A tab in which nothing runs keeps its own Resume, which starts a new shell with the command and types nothing.

What still reaches a terminal:

- the person's own keys and pastes;
- text StackADE fills in (`/input`, `/fill`, attachments, `/review`, comments, the GitHub question), with no Enter: the person sends it;
- the terminal's own answer to a program that asks where the cursor is;
- the terminal's own answer to a program that asks whether it reads status reports (OSC 7501; the owner's approval of 2026-12-31, #785, #795): one fixed line, `ESC ] 7501 ; ? : states=idle,working,done,blocked,error : kinds=permission,question,auth ESC \` without the spaces, once per question. Nothing of the program's is in it, and a shell that says it is at its prompt gets none.

`crates/core/tests/no_typed_lines.rs` lists every such write and fails on one that isn't listed.

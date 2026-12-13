# ADR 0008: A reported directory is untrusted, and a network path is never opened

- Status: accepted
- Date: 2026-12-08

A tab's current directory comes from what its shell or harness prints (spec #400; `docs/research/2026-12-08-shell-current-folder.md`). Any program in the tab can print the same report, so a hostile one, such as a script from a repository the person cloned, can name any path. Windows opens a UNC path (`\\host\share`) by connecting to that host and sending the person's NTLM credentials, as ADR 0001 records for a Write target. So a report must never make Marshell touch the network.

The decision:

- **A reported directory is untrusted input.** The core decodes it strictly and drops a report it can't decode cleanly, one with control characters, or one from another host (a remote one goes to the tab's SSH state instead).
- **A reported network path is never opened:** a directory a shell or harness reported is not listed, not read, not checked for existence when it is on the network. This holds for every spelling the file guard already refuses.
- **A launch directory is the person's choice, not a report:** Resume and Restart open it even on a share or a mapped network drive, but the Resume bar never reads one to show its plan (the owner's rulings 47 and 43 on #410, 2026-12-12).
- **One exception: a WSL distro's files.** A path opens when its server is exactly `wsl.localhost` or `wsl$` and its share is a distro installed on this PC, as WSL lists them. The core matches the parsed path, never a text prefix, so `\\wsl.localhost.evil\Ubuntu` and `\\wsl$\NotInstalled` stay refused. Touching a stopped distro starts it, which the owner accepted.
- **The file guard gets this one exception and no other.** It is security surface, which the owner approved on 2026-12-08.

## Considered options

- **Refuse every network path, WSL included:** a WSL tab then has no Files tree, and the side pane is useless there.
- **Open any path the shell reports:** a hostile report could make Windows connect to another machine.
- **Match a `\\wsl.localhost\` prefix:** a look-alike server name passes a prefix test.

## Consequences

- `docs/PLAN.md` slice #400's decisions amend 6r-1b decision 29, which left the guard as it was. Its other refusals stay, with the settings folder's "Choose a folder on this PC." among them.
- The file guard's WSL exception is high-risk code: `marshell-reviewer` reads it before it merges.

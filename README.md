<p align="center"><img src="assets/icon/app-night-shift.svg" alt="Marshell icon" width="96" height="96"></p>

<h1 align="center">Marshell</h1>

<p align="center">
A terminal for Windows that runs your AI coding agents and every other program in tabs, and tells you which one needs you.
</p>

<p align="center">
<a href="https://github.com/Doofess/marshell/releases">Download</a> ·
<a href="docs/DEVELOPING.md">Developing</a> ·
<a href="https://github.com/Doofess/marshell/issues/236">Road map</a>
</p>

[![CI](https://github.com/Doofess/marshell/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/Doofess/marshell/actions/workflows/ci.yml)
[![Latest pre-release](https://img.shields.io/github/v/release/Doofess/marshell?include_prereleases&label=pre-release)](https://github.com/Doofess/marshell/releases)
[![License: MIT](https://img.shields.io/github/license/Doofess/marshell)](LICENSE)

<!-- SCREENSHOT: main window, dark theme. Four or five tabs in the sidebar with different states (one Needs you, one working, one done, one shell tab running npm run dev), a Claude Code tab on screen and the side pane open on Files. Save as docs/images/main-window.png, then replace this comment with: ![Marshell with four tabs in the sidebar, a Claude Code tab on screen and the side pane open on its files](docs/images/main-window.png) -->

<!-- Ideas for later: docs/images/side-pane-changes.png, session-history.png, settings-diff.png -->



## About

If you run Claude Code, Codex and Antigravity side by side, you end up with a
pile of terminal windows and no idea which agent is waiting on you. Marshell
puts them all in one window. Each agent runs in a tab as it would in any
terminal, with its own sign-in and its own config. Marshell watches the tab
and shows you what it is doing.

Shells and other programs (`npm run dev`, `ssh`, a REPL) run in tabs too.

Marshell is an alpha. It runs on Windows 11 x64 only.

## What you get

- **Status for every tab.** Working, needs you or done, in the sidebar and as
  a Windows notification. For Claude Code, Codex and Antigravity it also
  shows the model and how much of its context is used.
- **A side pane next to each tab** with its files, its git changes and a
  browser for the dev server it started. It follows the tab's current
  directory as you `cd` around.
- **Resume after a restart.** A tab comes back with the agent conversation
  or the command it was running, in the directory it was in.
- **Session history** you can search, for conversations from every supported
  agent, kept even after the agent cleans up its own files.
- **Agent settings with undo.** Every change Marshell makes to an agent's
  config files is shown as a diff first and can be undone. The Doctor lists
  each agent's MCP servers and skills and what they cost in tokens.
- **Real shells.** PowerShell, cmd, Git Bash and WSL, administrator tabs, and
  a git worktree per task when you want one.

Other agent CLIs (Copilot CLI, Qwen Code, Cursor, opencode, Amp, Grok, Kimi,
aider, Crush) are recognised: Marshell shows their name and mark, starts them
from the launcher and tells you when one stops. It doesn't hook into them or
touch their config.

Marshell can paste text into an agent's prompt but never presses Enter there.
It runs a command in a shell only when you turn on Allow Marshell to Input.
It never stores your agent sign-ins and calls no model itself.

## Install

Download the installer from the
[latest pre-release](https://github.com/Doofess/marshell/releases) and run it.
It needs no administrator rights.

The build isn't signed yet, so Windows SmartScreen will warn you. Choose
**More info**, then **Run anyway**. Each release page lists the checksum and
what uninstalling removes.

There is no auto-update yet. To update, run the newer installer.

## How it works

Marshell is a Tauri app. A Rust core runs inside the app and owns the tabs:
it starts each program in a ConPTY, keeps its scrollback, and serves the
React front end over a local HTTP and WebSocket API on `127.0.0.1`.

Supported agents report back through `marshell-hook`, a small program
Marshell adds to their hook settings. If Marshell isn't running, the hook
gives up after 50 ms and the agent carries on as normal.

```mermaid
flowchart LR
    UI["Window<br/>React and xterm.js"]
    Core["Rust core<br/>local API on 127.0.0.1"]
    Tabs["Tabs<br/>shells, agents, programs"]
    Hook["marshell-hook"]
    Data[("~/.marshell<br/>layout, history, backups")]
    Cfg[("Agent config files")]

    UI <-->|"HTTP and WebSocket"| Core
    Core <-->|"ConPTY"| Tabs
    Tabs -->|"agent runs its hook"| Hook
    Hook -->|"status events"| Core
    Core --> Data
    Core -->|"diff, backup, undo"| Cfg
```

How a tab gets its status:

```mermaid
sequenceDiagram
    participant S as Shell in a tab
    participant A as Agent in a tab
    participant H as marshell-hook
    participant C as Core
    participant W as Window

    S->>C: directory and command, at each prompt
    A->>H: runs the hook (working, waiting, done)
    H->>C: posts the event
    C->>W: tab status and directory change
    W-->>W: sidebar badge, side pane, notification
```

The local API needs a token that changes on every launch and is kept in a
folder only you can read. The threat model is in
[ADR 0001](docs/adr/0001-threat-model.md), and the other design records are
in [docs/adr](docs/adr).

## Status

Alpha. Expect bugs and things that change between releases.

- Windows 11 x64 only. Linux and macOS are planned but not tested.
- No auto-update and no signed installer yet.
- What comes next is on the [road map](https://github.com/Doofess/marshell/issues/236).

## Building from source

See [docs/DEVELOPING.md](docs/DEVELOPING.md) for setup, and
[AGENTS.md](AGENTS.md) if you work on the code with a coding agent.

```sh
pnpm install
pnpm fetch:conpty
pnpm tauri dev
```

## License

[MIT](LICENSE). Notices for bundled components are in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md). To report a security issue,
see [SECURITY.md](SECURITY.md).

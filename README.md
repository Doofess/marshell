<p align="center"><img src="assets/icon/app-night-shift.svg" alt="Marshell icon" width="96" height="96"></p>

# Marshell

A Terminal made for running harnesses. Claude Code, Codex CLI and Antigravity each run in a tab, and Marshell tells you which one needs you.

[![CI](https://github.com/Doofess/marshell/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/Doofess/marshell/actions/workflows/ci.yml)
[![Latest pre-release](https://img.shields.io/github/v/release/Doofess/marshell?include_prereleases&label=pre-release)](https://github.com/Doofess/marshell/releases)
[![License: MIT](https://img.shields.io/github/license/Doofess/marshell)](LICENSE)

**[Download the alpha for Windows 11](https://github.com/Doofess/marshell/releases)**. Free, open source, no administrator rights.

<!-- SCREENSHOT: main window, dark theme. Four or five tabs in the sidebar with different states (one Needs you, one working, one done, one shell tab running npm run dev), a Claude Code tab on screen and the side pane open on Files. Save as docs/images/main-window.png, then replace this comment with the two lines below.

Four tabs in the sidebar, a Claude Code tab on screen and the side pane on its files:

![Marshell with four tabs in the sidebar, a Claude Code tab on screen and the side pane open on its files](docs/images/main-window.png) -->

**The problem.** Run three harnesses side by side and you get a pile of terminal windows. One has been waiting on your answer for ten minutes, and nothing told you. A vendor's desktop app helps, but it is built around that vendor's agent.

**The fix.** One window for every vendor. Each harness stays a raw terminal, with its own sign-in and its own config. Around it you get Live Status, git changes, a browser and searchable history. And Claude Code can hand work to Codex CLI.

## What you get

- **Never hunt for the one waiting on you.** Every Claude Code, Codex CLI and Antigravity session shows Working, Needs you or Done in the sidebar. When Marshell is in the background, Windows notifies you when one needs you or finishes. Both states come from the harness's own reports, never from guessing at its output.
- **Review without leaving the tab.** A Side Pane shows the tab's files, its git changes against the base branch and a browser for the dev server. It follows the tab as you `cd`. A pull request bar works through the `gh` CLI.
- **Restart without losing your place.** After a crash or a reboot, your tabs come back. One click on Resume reopens the session in its own folder.
- **Find what an agent did last week.** Session History is searchable, and keeps sessions after the harness deletes its own files. It covers Claude Code and Codex CLI, not Antigravity.
- **Change settings without fear.** When Marshell changes a harness's config, you can see the exact diff first. Each change is backed up and undoable.
- **Write your instructions once.** The Instruction Library keeps one set of docs and copies it into the supported harnesses you pick.
- **Keep your shells.** PowerShell, cmd, Git Bash and WSL run in tabs too, next to `npm run dev` and `ssh`. A Sidebar Shell is always there at the bottom. Start a harness in it and it moves to the tab list by itself.
- **Keep tasks apart.** Start each one in its own git worktree.

## Your agents can use it too

Marshell has its own CLI, and a skill that teaches it to each supported harness. So Claude Code can hand work to Codex CLI:

```sh
marshell list                                                  # see the other tabs and their ids
marshell new --agent codex --prompt "Review this branch"       # start Codex with the prompt filled in
marshell send t3fa91c02b7de "The API is ready"                 # put text on another tab's prompt line
marshell open http://localhost:5173                            # show a page in the side pane
```

You read the prompt and press Enter. Marshell can paste text into an agent's prompt but never presses Enter there. It runs a command in a shell only when you turn on Allow Marshell to Input.

## Which harnesses

- **Supported – Claude Code, Codex CLI, Antigravity.** Live Status, Resume and settings with undo.
- **Preset – DeepSeek.** Runs on Claude Code with your `DEEPSEEK_API_KEY`. Support for DeepSeek's own harness, the fourth in focus, is not built yet.
- **Recognised – Copilot CLI, Qwen Code, Cursor CLI, opencode, Amp, Grok Build, Kimi Code CLI, Aider, Crush.** Marshell shows the name and mark, starts them from the Launcher and tells you when one stops. It does not hook them or touch their config.
- **Anything else** runs as a shell tab.

## Install

Download the installer from the [latest pre-release](https://github.com/Doofess/marshell/releases) and run it. It needs Windows 11 x64.

Note: the build is not signed. At the SmartScreen warning, choose **More info**, then **Run anyway**.

This is an alpha, so things change between releases. macOS and Linux are planned, not tested. There is no auto-update: run the newer installer. Each release page has the winget commands, the SHA-256 and what uninstalling removes.

## How it works

Marshell is a Tauri 2 app on WebView2, with a Rust core and a React window. The core owns the tabs. It starts each program in a ConPTY. The window, the `marshell` CLI and the hooks reach it through one local API.

```mermaid
flowchart LR
    UI["Window<br/>React and xterm.js"]
    Core["Rust core<br/>local API on 127.0.0.1"]
    Tabs["Tabs<br/>shells, harnesses, programs"]
    Hook["marshell-hook"]
    Data[("~/.marshell<br/>layout, history, backups")]
    Cfg[("Harness config files")]

    UI <-->|"HTTP and WebSocket"| Core
    Core <-->|"ConPTY"| Tabs
    Tabs -->|"harness runs its hook"| Hook
    Hook -->|"status events"| Core
    Core --> Data
    Core -->|"diff, backup, undo"| Cfg
```

- **Typing stays fast.** Batching held each lone keystroke for a Windows timer tick. Now it goes out at once, and PowerShell typing latency fell from 21.7 ms to 7.5 ms (p95, my PC). The runs are in [S1](docs/spikes/S1-webview-gate.md).
- **Almost no cost over raw ConPTY.** 50 MB passes through the core in 1.63 s, against 1.58 s raw ([S6](docs/spikes/S6-throughput.md)).
- **A closed Marshell never stalls a harness.** Supported harnesses report through `marshell-hook`, a small program in their hook settings. If Marshell is not running, the hook gives up after 50 ms and the harness carries on.
- **The local API needs a token.** A new one on every launch, kept in a folder other users can't read. The threat model is [ADR 0001](docs/adr/0001-threat-model.md).
- **It keeps to itself.** No telemetry. Marshell never stores your harness sign-ins and calls no model.
- **Every release tests its installer first.** CI installs it, starts it, reinstalls over the running app and uninstalls it. Only then is it published. More than 5,000 Rust and 7,000 TypeScript tests run on every pull request.

## Where it is going

Marshell has two goals:

1. **Understand your harness.** See and organize its agents, skills, plugins and MCP servers from the UI.
2. **Keep harnesses in sync.** The same toolsets and a common language across vendors.

Planned. Only small parts exist today:

- **See more.** Session Data: model, effort, tools, every prompt, tokens, cost in dollars, run time and a short summary, for each session and each subagent. Input History, one right-click away. Session Info, a bottom bar with the branch and the agents running. Usage limits and API errors for every supported harness.
- **Manage more.** Auth Management: every vendor sign-in and connected tool account in one place, with a notification when one expires. The Git Feature: forks, pull requests and issues you can hand to an agent, through the GitHub and GitLab CLIs. A shell switcher in the Sidebar Shell.
- **Fewer interruptions.** Update Marshell while sessions keep running. [better-tui](https://github.com/Doofess/better-tui) bundled, for a better-looking harness CLI.
- **Learn from mistakes.** Self Improvement: records of each problem a model hit and how it was resolved, as in [claude-setup](https://github.com/Doofess/claude-setup), synced across harnesses.

## Docs

- [Road map](https://github.com/Doofess/marshell/issues/236): what comes next, in order.
- [docs/DEVELOPING.md](docs/DEVELOPING.md): build from source, tests, the folder map and the design notes.
- [GLOSSARY.md](GLOSSARY.md): the project's words, such as Harness, Session and Tab.
- [docs/adr](docs/adr): the decisions that are hard to reverse.
- [AGENTS.md](AGENTS.md): the rules for working on the code with a coding agent.

## License

[MIT](LICENSE). Notices for bundled components are in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md). To report a security issue, see [SECURITY.md](SECURITY.md).

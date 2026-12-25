<p align="center"><img src="assets/icon/app-night-shift.svg" alt="Marshell icon" width="96" height="96"></p>

# Marshell

A Terminal made for running harnesses. Claude Code, Codex CLI and Antigravity each run in a tab, and Marshell tells you which one needs you.

[![CI](https://github.com/Doofess/marshell/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/Doofess/marshell/actions/workflows/ci.yml)
[![Latest pre-release](https://img.shields.io/github/v/release/Doofess/marshell?include_prereleases&label=pre-release)](https://github.com/Doofess/marshell/releases)
[![License: MIT](https://img.shields.io/github/license/Doofess/marshell)](LICENSE)

**[Download the alpha for Windows 11](https://github.com/Doofess/marshell/releases)**

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/main-window-dark.png">
  <img src="docs/images/main-window-light.png" alt="Marshell with five Claude Code sessions in the sidebar, four done and one waiting for its subagents. The Side Pane shows the file tree with main.rs open.">
</picture>

**The problem.** Run three harnesses and you get a pile of terminal windows. One has been waiting on you for ten minutes, and nothing told you.

**The fix.** One window for all of them. Each harness stays a raw terminal, with its own sign-in and config.

## What you get

- **Live Status.** See which session is working, done or needs you. Windows notifies you when you're in another app.
- **Side Pane.** Files, git changes and a browser, next to the tab.
- **Resume.** After a reboot, one click reopens the session where it was.
- **Session History.** Search old Claude Code and Codex CLI sessions, even after the harness deletes them.
- **Settings with undo.** See the diff before Marshell changes a harness's config.
- **Real shells.** PowerShell, cmd, Git Bash, WSL and any other CLI run in tabs too.

## Your agents can use it too

Claude Code can hand work to Codex CLI:

```sh
marshell new --agent codex --prompt "Review this branch"
```

Marshell can paste text into an agent's prompt but never presses Enter there.

## Install

Run the installer from the [latest pre-release](https://github.com/Doofess/marshell/releases). It needs Windows 11 x64 and no administrator rights.

The build is not signed. At the SmartScreen warning, choose **More info**, then **Run anyway**.

## How it works

Marshell is a Tauri 2 app. A Rust core runs each program in a ConPTY and serves a React window over a local API.

- **Fast.** PowerShell typing latency is 7.5 ms (p95, my PC), down from 21.7 ms. [How I measured it](docs/spikes/S1-webview-gate.md).
- **Private.** No telemetry. It never stores your harness sign-ins and calls no model.
- **Tested.** More than 5,000 Rust and 7,000 TypeScript tests run on every pull request. CI installs and uninstalls each release before it ships.

Read the [architecture](docs/DEVELOPING.md) and the [threat model](docs/adr/0001-threat-model.md).

## Where it is going

Two goals: understand your harness from the UI, and keep harnesses in sync.

Planned: Session Data, Input History, Auth Management, the Git Feature, Self Improvement, [better-tui](https://github.com/Doofess/better-tui) bundled, and macOS. See the [road map](https://github.com/Doofess/marshell/issues/236).

## License

[MIT](LICENSE), with [third-party notices](THIRD_PARTY_NOTICES.md).

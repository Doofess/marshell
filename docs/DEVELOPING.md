# Developing Marshell

This is for people who build Marshell from source. If you only want to use it,
see the [README](../README.md).

Rules for coding agents, and for people working with one, are in
[AGENTS.md](../AGENTS.md) and [SCOPE.md](../SCOPE.md). The product plan is
[docs/PLAN.md](PLAN.md), and the words the project uses are in
[GLOSSARY.md](../GLOSSARY.md).

## Setting up a Windows PC

In this order:

1. Set up the global layer with
   [claude-setup's new-machine steps](https://github.com/Doofess/claude-setup).
   They install Git, the GitHub CLI, Python, Node and Claude Code, and sign
   you in. Use the Node they install.
2. Install [PowerShell 7](https://learn.microsoft.com/powershell/scripting/install/installing-powershell-on-windows).
3. Install the C++ workload of the Visual Studio Build Tools. Rust needs it
   to link on Windows.
4. Install Rust through [rustup](https://rustup.rs). `rust-toolchain.toml`
   pins the version, and rustup fetches it on the first `cargo` run.
5. Clone this repo and set `user.name` and `user.email` in it.
6. Turn on pnpm. `package.json` pins its version.

   ```sh
   npm install --global corepack
   corepack enable pnpm
   ```

7. Install the project's Claude Code plugins once per clone, from your
   claude-setup clone:

   ```sh
   install.cmd -Project <this clone>
   install.cmd -Check -Project <this clone>
   ```

WebView2 ships with Windows 11, so there is nothing to install for it.

## Running it

```sh
pnpm install
pnpm fetch:conpty   # once: the pinned ConPTY build
pnpm tauri dev
```

## Tests

```sh
cargo test --workspace -j 4
pnpm test
pnpm build
pnpm check:generated
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
```

CI runs on Windows for every pull request. `.github/workflows/ci.yml` is the
list of what it checks.

## Layout

| Folder | What's in it |
| --- | --- |
| `crates/core` | The Rust core: tabs, PTYs, the local API, adapters, config writes, history |
| `crates/protocol` | Types shared with the front end. `ts-rs` writes them to `src/generated/` |
| `crates/hook` | `marshell-hook`, which agents run from their hook settings |
| `crates/host` | The helper that runs administrator tabs |
| `crates/cli` | The `marshell` command |
| `src-tauri` | The Tauri app around the core |
| `src` | The React front end. Each folder in `src/features/` is one area |

```mermaid
flowchart LR
    UI["React front end<br/>src/"]
    Shell["Tauri app<br/>window, tray, toasts"]
    Core["marshell-core<br/>axum on 127.0.0.1"]
    Host["marshell-host<br/>admin tabs"]
    PTY["Programs in ConPTY"]
    Hook["marshell-hook"]
    CLI["marshell CLI"]
    Home[("~/.marshell")]
    Cfg[("Agent config<br/>and transcripts")]

    UI -->|"HTTP /v1, token"| Core
    UI <-->|"WebSocket: screen and events"| Core
    UI -->|"Tauri commands"| Shell
    Shell <-->|"in process"| Core
    Core --> PTY
    Core <-->|"named pipe"| Host
    Host --> PTY
    PTY --> Hook
    Hook -->|"POST /v1/hook"| Core
    CLI -->|"HTTP"| Core
    Core --> Home
    Core -->|"preview, backup, undo"| Cfg
```

Administrator tabs never go through the token API: they start, take input and
answer prompts only through Tauri commands into the core.

## Design notes

- **Tauri over Electron** for a small installer and Rust for the PTY and
  config code. The API between core and window lets the core become a
  separate daemon later.
- **The local API** follows the [threat model](adr/0001-threat-model.md):
  random port, a 32-byte token per launch, `Host` and `Origin` checks and a
  size cap on each route.
- **One write path for agent config** (`crates/core/src/config/`). A write
  needs the file hashes its preview showed, so an edit made in between is a
  conflict, and a backup is taken first. JSON is edited so comments survive.
- **The hook never blocks an agent.** It times out after 50 ms and always
  exits 0.
- **Backpressure in Rust.** The PTY reader pauses when the window falls 1 MiB
  behind, so a slow screen slows the program down instead of dropping output.

## Releases

See [RELEASING.md](RELEASING.md). Don't push a `v*` tag unless you are making
a release.

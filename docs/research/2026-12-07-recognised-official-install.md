# Do the nine recognised harnesses pass the rule "official install of a vendor CLI that starts a terminal UI"?

Date: 2026-12-07. Branch `research-recognised-official`, started from `harnesses-353` (head 52a30b1b). Read-only research. Nothing installed, no harness run. Pages and registries were read; install scripts were downloaded as text, never run (copy kept in the scratch folder `...\scratchpad\marshell-scout\recognised-official\`).

## Question

The owner's rule of 2026-12-07 (ticket #381): Marshell recognises a harness only if its vendor offers an official install of a CLI that starts a terminal UI; a terminal UI from a third party, or one you have to set up yourself, does not count. For each of the nine recognised harnesses: who is the vendor and is the CLI theirs; is there an official install; does the CLI start an interactive terminal UI by default; verdict. Also: which executable `crates/core/src/agents/recognised.rs` (branch `harnesses-353`) expects, against what the vendor ships.

Labels: **documented** = URL given. **this PC** = read here. **unverified** = not seen.

## Answer first

All nine have a first-party CLI with an official install. Eight pass cleanly on the three tests. One is a judgement call: **Aider** has an official install and is first party in the sense of its own project, but it is a line-oriented chat in the terminal, not a full-screen terminal UI. Two need an owner decision on identity rather than on the rule:

- **Cursor CLI and Grok are merging.** Since 2026-11-30 "Cursor is now Grok Build". Cursor's own installer still installs Cursor's `agent.exe`/`cursor-agent.exe`, but the unified Grok installer now makes `grok.exe` and `agent.exe` copies of one binary. `recognised.rs` treats `agent` in `.grok\bin\` as not Cursor, which is the opposite of what the unified build does.
- **Amp's vendor is no longer Sourcegraph**, and its npm package `@sourcegraph/amp` is a scheduled-for-removal alias of `@ampcode/cli`.

| # | Harness | Vendor | First party | Official install | TUI by default | Verdict |
|---|---|---|---|---|---|---|
| 1 | Copilot CLI | GitHub (Microsoft) | y | `winget install GitHub.Copilot`; `npm i -g @github/copilot` (1.0.121); GitHub release binaries | y | Pass: GitHub's own CLI, official winget/npm, `copilot` opens the interactive session. |
| 2 | Qwen Code | Qwen team, Alibaba Cloud (`QwenLM`) | y | `irm https://qwen-code-assets.oss-cn-hangzhou.aliyuncs.com/installation/install-qwen-standalone.ps1 \| iex`; `npm i -g @qwen-code/qwen-code` (0.29.5) | y | Pass: vendor's own scripts and npm package; `qwen` starts the interactive session. |
| 3 | Cursor CLI | Anysphere, owned by SpaceX since 2026-08 | y | `irm 'https://cursor.com/install?win32=true' \| iex` (Cursor CLI 2026.12.04-3564be9) | y (demo; not stated in words) | Pass, with an identity caveat: Cursor's CLI is being folded into Grok Build. |
| 4 | opencode | Anomaly (`anomalyco`, formerly SST) | y | V2 `npm i -g @opencode/cli` (2.4.5), `curl https://opencode.ai/v2/install \| bash`, Windows standalone binaries; V1 `npm i -g opencode-ai` (1.19.6), `curl https://opencode.ai/install \| bash` | y | Pass: vendor's own installs; native Windows route is the weakest of the nine. |
| 5 | Amp | Amp Inc / "Amp Frontier Corporation" (spun out of Sourcegraph 2025-12) | y | `curl -fsSL https://ampcode.com/install.sh \| bash`; `https://ampcode.com/install.ps1` (served, Windows); `npm i -g @ampcode/cli` | y | Pass on the rule; vendor is not Sourcegraph now, and the docs still say Windows only through WSL. |
| 6 | Grok (Grok Build) | xAI / SpaceXSI (`xai-org`) | y | `irm https://x.ai/cli/install.ps1 \| iex`; `irm https://x.ai/cli/unified/install.ps1 \| iex` | y | Pass: `grok` is xAI's; the community `grok` (`grok-dev`) is a different program. |
| 7 | Kimi Code CLI | Moonshot AI (`MoonshotAI`) | y | `irm https://code.kimi.com/kimi-code/install.ps1 \| iex` (needs Git for Windows) | y | Pass: Moonshot's own script, `kimi` starts the TUI. |
| 8 | Aider | Aider-AI project (Paul Gauthier; no company named) | y (the project's own) | `python -m pip install aider-install` then `aider-install`; `pip install aider-chat` (0.86.2); `irm https://aider.chat/install.ps1 \| iex` | **Borderline**: interactive terminal chat (prompt_toolkit), not full-screen | Borderline: official install yes; passes only if a terminal chat counts as a terminal UI. Owner decides. |
| 9 | Crush | Charm (`charmbracelet`) | y | `winget install charmbracelet.crush`; scoop; `npm i -g @charmland/crush` (0.105.0); release binaries | y (Bubble Tea) | Pass: Charm's own winget/scoop/npm/binaries; built on Bubble Tea. |

## Executable Marshell expects against what the vendor ships

`recognised.rs` on `harnesses-353`: `commands`, `exe_names`, `packages`, `version_shape`, `reject_paths`.

| Harness | Marshell expects | Vendor ships | Match |
|---|---|---|---|
| Copilot | `copilot`; package `@github/copilot` | npm bin `copilot` (`npm-loader.js`); winget `GitHub.Copilot` (npm registry, 2026-12-07) | yes |
| Qwen | `qwen`; `@qwen-code/qwen-code` | npm bin `qwen` (`cli-entry.js`) | yes |
| Cursor | `cursor-agent`, then `agent`; reject `\.grok\bin\`; exe name `cursor-agent`; no package | Windows installer puts `cursor-agent.exe` and an `agent.exe` copy in `%LOCALAPPDATA%\cursor-agent` (install script, 2026-12-07) | yes, but see the merge below |
| opencode | `opencode`; package `opencode-ai` only | V1 npm `opencode-ai` bin `opencode`; V2 npm `@opencode/cli` bin `opencode` (and `opencode2`) | command yes; **package list misses V2's `@opencode/cli`** |
| Amp | `amp`; `@sourcegraph/amp` | `@ampcode/cli` bin `amp` (`bin/amp.exe`); the old name is an alias | command yes; **package is the old, to-be-removed name** |
| Grok | `grok`; `version_shape ^grok \d+\.\d+\.\d+ \(` | `grok.exe` (and `agent.exe`) in `%USERPROFILE%\.grok\bin` | command yes; version shape unverified for the unified build (see below) |
| Kimi | `kimi` | `kimi` (README) | yes; exact exe file name still unverified (earlier note) |
| Aider | `aider` | `aider` entry point of `aider-chat` | yes |
| Crush | `crush` | npm bin `crush`; winget/scoop/binary `crush.exe` | yes |

## Findings

### 1. Copilot CLI (GitHub)

- Vendor and ownership: repo `github/copilot-cli`, org GitHub. npm `@github/copilot` 1.0.121, bin `copilot`, repository `github/copilot-cli` (registry, 2026-12-07). **documented**: https://github.com/github/copilot-cli
- Install: **documented** https://raw.githubusercontent.com/github/docs/main/content/copilot/how-tos/copilot-cli/set-up-copilot-cli/install-copilot-cli.md : `winget install GitHub.Copilot`, `npm install -g @github/copilot`, `brew install --cask copilot-cli`, `curl -fsSL https://gh.io/copilot-install | bash` (macOS/Linux), and direct downloads. Windows needs PowerShell.
- TUI: the README says to "launch `copilot`", greets with an animated banner, and uses slash commands in the interactive session. The install page does not say "interactive UI" in words. The 2026-12-06 note ran it headless only; earlier notes cover interactive use.

### 2. Qwen Code

- Vendor: org `QwenLM`, described by GitHub as "Alibaba Cloud's general-purpose AI models" (`gh api orgs/QwenLM`, 2026-12-07). The docs name Alibaba ModelStudio and Alibaba Cloud Token Plan as providers. The repo page names no parent company. npm maintainers are individuals' accounts (registry); the package's repository is `QwenLM/qwen-code`.
- Install (**documented**, https://github.com/QwenLM/qwen-code and https://qwenlm.github.io/qwen-code-docs/en/users/overview/): the Windows script on the Alibaba OSS bucket `qwen-code-assets.oss-cn-hangzhou.aliyuncs.com`, `npm install -g @qwen-code/qwen-code@latest` (Node 22+), `brew install qwen-code`. npm latest 0.29.5 (this PC had 0.26.5 on 2026-12-06; so the version moved).
- TUI: docs say `cd your-project` then `qwen`; "lives in your terminal"; a separate headless mode is `qwen -p`. The pages never use the words "terminal UI". Seen running in earlier notes.

### 3. Cursor CLI

- **Vendor.** Cursor is Anysphere's product; "Cursor has officially been acquired by SpaceX" (https://cursor.com/blog/joining-spacex, 2026-08-14; footer "(c) 2026 Anysphere, Inc."). On 2026-11-30: "SpaceXSI's and Cursor's coding products come together under the Grok Build brand... The Grok Build TUI becomes its companion terminal product, now with Cursor's agent harness and third-party models built in... Command-line and API automations calling `agent` will keep working as written" (https://grok.com/news/cursor-is-now-grok-build).
- **Install, still served.** `https://cursor.com/install?win32=true` (PowerShell) installs "Cursor CLI 2026.12.04-3564be9" from `https://downloads.cursor.com/lab/2026.12.04-3564be9/` into `%LOCALAPPDATA%\cursor-agent\versions`, adds `%LOCALAPPDATA%\cursor-agent` to PATH and copies `cursor-agent.exe/.cmd` to `agent.exe/.cmd` (script read 2026-12-07, not run). The macOS/Linux script names `agent` the primary command and `cursor-agent` the legacy name. The earlier note's install route holds.
- **Not the same page any more.** https://cursor.com/cli now shows the banner "Cursor is now Grok Build" and gives only `curl -fsSL https://x.ai/cli/unified/install.sh | bash`; its demo shows `agent` and an interactive prompt ("/ commands . @ files . ! shell"). So the TUI is shown, not stated in words.
- **Anomaly (the same as in the 2026-12-06 note, now explained).** `https://cursor.com/docs/cli/installation` answers a 308 redirect to `https://docs.grok.com/build/overview#install`. It is the merge, not a hijack. Because of it, Cursor's own CLI docs pages could not be read; the installer script and the two announcement pages are the primary sources. The earlier note's "an unrelated vendor's host" reading should be updated.
- **What the merge does to `recognised.rs`.** The unified Grok installer (`https://x.ai/cli/unified/install.ps1`, read 2026-12-07) says it installs "agent-host, grok with its agent-host daemon embedded"; `bin\grok.exe` and `bin\agent.exe` "become copies of bin\agent-host.exe"; and "Cursor owns grok and agent". It also checks a Cursor file `grok-switch.json` (in `%USERPROFILE%\.cursor`, or `XDG_CONFIG_HOME\cursor`, or `CURSOR_CONFIG_DIR`) and leaves `grok.exe`/`agent.exe` alone while Cursor's switch is pending or active. Cursor's own installer has the reverse step: `Stop-AgentHostSwitch` says "agent still runs the Grok CLI. Close any running agents and run this installer again." So on one PC the same `agent` can be Cursor's, or the Grok binary under Cursor's name, and `grok` can be the unified build. Marshell's `reject_paths` for Cursor (`\.grok\bin\`) and the Grok `version_shape` were written for two distinct programs. **Unverified by running**: what `grok --version` prints for the unified build (the installer mentions a `public <version>` text in `--version` and versions like 0.1.7567), and whether a unified `agent.exe` in `.grok\bin` should count as Cursor or Grok. Nothing was run to find out.
- This PC (read-only listing): `%USERPROFILE%\.grok` exists (config, sessions, `bin`); `%LOCALAPPDATA%\cursor-agent` does not; `%USERPROFILE%\.cursor` exists (IDE folders: `agents`, `ai-tracking`, `argv.json`, `extensions`, `plugins`, `projects`, `skills-cursor`). No `grok-switch.json` was in that listing.

### 4. opencode

- Vendor: org `anomalyco`, GitHub name "Anomaly" (`gh api orgs/anomalyco`), the SST team's company. npm maintainer `thdxr` on both packages.
- Two lines (registry, 2026-12-07): `opencode-ai` latest 1.19.6 (dist-tag `latest-1` 1.1.4 and `latest` 1.19.6), bin `opencode`; `@opencode/cli` latest 2.4.5, bin `opencode` and `opencode2`, repository `anomalyco/opencode`. The repo README (default branch) now leads with V2: `curl -fsSL https://opencode.ai/v2/install | bash`, `npm i -g @opencode/cli@latest`, brew, pacman, mise, nix, plus a desktop app (beta) with `opencode-desktop-win-x64.exe`. https://github.com/anomalyco/opencode
- Windows: https://opencode.ai/docs/ says "Windows package managers are not supported" and offers standalone CLI binaries for Windows ARM64, x64 and x64 baseline (as read by the fetch tool). The V1 page https://opencode.ai/docs/windows-wsl/ says "While OpenCode can run directly on Windows, we recommend using ... WSL". So an official native Windows install exists but the vendor steers to WSL.
- TUI: the README image is "OpenCode Terminal UI"; https://opencode.ai/docs/tui/ shows `opencode` launching it ("Run OpenCode from your project, type a request, and press Enter"). No "by default" sentence, but `opencode` with no argument is the documented launch.
- **Compared with `recognised.rs`:** `packages` lists only `opencode-ai`. A V2 user installed `@opencode/cli`, so a package-based "installed" check would miss it.

### 5. Amp

- Vendor: Amp left Sourcegraph. Its own post https://ampcode.com/news/amp-inc is titled "Amp Frontier Corporation" ("Amp is becoming a separate company"); the spin-out was announced 2025-12-02 (Sourcegraph: https://sourcegraph.com/blog/why-sourcegraph-and-amp-are-becoming-independent-companies, found in search, not fetched). The legal name is Amp Inc or Amp Frontier Corporation: sources differ. The brief's "Amp (Sourcegraph)" is out of date. The CLI is closed source and proprietary ("SEE LICENSE IN LICENSE.md").
- Install: **documented** https://ampcode.com/docs/cli : `curl -fsSL https://ampcode.com/install.sh | bash` (Mac/Linux/WSL tab); "The CLI supports macOS, Linux, and Windows through WSL". Not in those docs, but served: `https://ampcode.com/install.ps1` ("downloads a pre-compiled Amp CLI binary for Windows", to `$HOME\.amp\bin`, from `static.ampcode.com`; HTTP 200, read 2026-12-07) and `install.sh` handles `MINGW64` as `windows-x64`. npm `@ampcode/cli` 0.0.1796630438-g6600a0 has an optional `@ampcode/cli-win32-x64` and bin `amp.exe`. So an official native Windows binary exists, though the docs still say WSL.
- npm rename: https://ampcode.com/news/npm-package-changes (2026-05-14): "The Amp CLI is now @ampcode/cli (was @sourcegraph/amp)"; "The old package names are aliases but will be removed on June 15, 2026." On 2026-12-07 `@sourcegraph/amp` still resolves, at the same version, with bin pointing at `node_modules/@ampcode/cli/bin/amp.exe` and maintainers `sourcegraph-bot` and Sourcegraph staff. So the deadline passed without removal.
- TUI: `amp` with no argument starts interactive mode, "the interactive TUI" (docs/cli). The CLI was rebuilt as "Neo" (https://ampcode.com/news/neo, search result only; not fetched): no change to the TUI claim found.
- **Compared with `recognised.rs`:** command `amp` fine; `packages: ["@sourcegraph/amp"]` is the old name. The comment in `recognised.rs` ("Amp's is unofficial", the Windows program) is now wrong: a native Windows installer exists.

### 6. Grok (Grok Build)

- **First party.** The `grok` command Marshell recognises is xAI's. Repo `xai-org/grok-build` (org name "SpaceXSI Org", site x.ai) describes itself as "SpaceXAI's coding agent harness and TUI", Apache-2.0, and says "official installs ship it as `grok`" (https://github.com/xai-org/grok-build). The community program is `grok-dev` (`superagent-ai/grok-cli`, "not affiliated with xAI", bin `grok`), per the 2026-10-25 note; not rechecked. Marshell's `version_shape` and the `.grok\bin` check guard against it.
- Install: **documented** `irm https://x.ai/cli/install.ps1 | iex` (README); the docs page https://docs.grok.com/build/overview now shows `irm https://x.ai/cli/unified/install.ps1 | iex` for Windows, "use PowerShell or WSL". winget `xAI.GrokBuild` was in the 2026-10-25 note; not rechecked.
- TUI: README says Grok Build "runs as a full-screen TUI"; the docs say `grok` in a project opens an interactive prompt, headless needs `-p`.
- **This PC:** `%USERPROFILE%\.grok` with `bin`, `config.toml`, `docs`, `sessions` exists; version last recorded 1.0.70 (2026-12-06 note). Not run today.
- **Unified build.** See finding 3. The installer scripts exist side by side (`install.ps1` native, `unified/install.ps1` unified) and Grok has been renamed again: "Grok Build TUI formerly Grok Build CLI" (search results, 2026-11-30). Whether `version_shape` still matches the unified build is unverified.

### 7. Kimi (Kimi Code CLI)

- **First party.** Repo `MoonshotAI/kimi-code`, org "Moonshot AI" (blog moonshot.ai), MIT. README: "Install with the official script. No Node.js required." `irm https://code.kimi.com/kimi-code/install.ps1 | iex`; the docs site gives `code.kimi.ai` for the same script (Moonshot's two domains). Needs Git for Windows. https://github.com/MoonshotAI/kimi-code
- TUI: README "Open a project and start the interactive UI" and "Purpose-built TUI"; docs page https://moonshotai.github.io/kimi-code/en/ says "Polished TUI".
- The older Python `kimi-cli` (`MoonshotAI/kimi-cli`, `~/.kimi`) is archived (2026-10-25 note) and also `kimi`; both are Moonshot's. No community project using the command `kimi` was searched for: **not found**, not searched.
- npm: the README gives none; the docs "Getting Started" page was not fetched, so an npm package name is unverified. `recognised.rs` lists none.

### 8. Aider

- Vendor: org `Aider-AI`, site aider.chat. The install page does not name a maintainer; PyPI `aider-install` lists the author Paul Gauthier (2026-12-07). It is an open-source project, not a company. It is "official" in that the project itself publishes the install.
- Install: **documented** https://aider.chat/docs/install.html : `python -m pip install aider-install` then `aider-install`; `python -m pip install -U --upgrade-strategy only-if-needed aider-chat`; Windows `powershell -ExecutionPolicy ByPass -c "irm https://aider.chat/install.ps1 | iex"`. PyPI `aider-chat` 0.86.2, requires Python >=3.10,<3.13. Not under a vendor org name on PyPI (no author field); the project URL is `Aider-AI/aider`.
- TUI: the README says "AI Pair Programming in Your Terminal". `aider/io.py` uses `prompt_toolkit` for input (completion, history, vi/emacs keys) with the chat printed as scrolling text. I found no full-screen screen. So it starts an interactive terminal session, not a full-screen terminal UI. Whether that satisfies "starts a terminal UI" is the owner's reading; Marshell already treats it as a terminal chat, with `mark: generic`.
- Note: development is slow (last commit 2026-05-22 per the 2026-12-06 note).

### 9. Crush (Charm)

- Vendor: org `charmbracelet`, GitHub name "Charm" (charm.land). FSL-1.1-MIT.
- Install (**documented** https://crush.charm.land/installation and https://github.com/charmbracelet/crush): `winget install charmbracelet.crush`; Scoop bucket `charm`, `scoop install crush`; `npm install -g @charmland/crush` (0.105.0, bin `crush`, repository `charmbracelet/crush`, registry 2026-12-07); prebuilt binaries for Windows; Homebrew, apt, yum, nix and `go install`.
- TUI: the installation and README pages I read do not use the words "terminal UI". `go.mod` requires `charm.land/bubbletea/v2` and `lipgloss/v2`; the earlier note read the window title code in `internal/ui/model/ui.go`; earlier live checks ran it inside Marshell. `crush run` is the non-interactive subcommand; plain `crush` is the interactive UI (2026-10-25 note).

## What changes in earlier notes

- `2026-12-06-recognised-info-cursor-opencode-amp-grok.md`: its "anomaly" about `cursor.com/docs` redirecting to `docs.grok.com` is the Cursor and Grok Build merger (announced 2026-11-30), not an unrelated vendor.
- `2026-10-25-agent-and-tool-cli-manifests.md`: Grok install URL changed (`x.ai/cli/unified/install.ps1` added); Amp npm package renamed to `@ampcode/cli` and a native Windows installer (`install.ps1`) exists; opencode V2 is `@opencode/cli`, V1 `opencode-ai` (2.4.5 and 1.19.6); Qwen Code is at 0.29.5 and Copilot CLI at 1.0.121.
- `recognised.rs` comment "Amp's is unofficial" is stale (see finding 5).

## Not found / unverified

- Cursor's own CLI docs (redirected away). Whether a unified `agent.exe` should be recognised as Cursor or Grok; what `grok --version` prints on the unified build; whether the Cursor winget or npm routes exist (none searched).
- Grok winget id `xAI.GrokBuild`: not rechecked today.
- opencode: whether the V1 installer line is still offered; which Windows binary names V2 ships; the claim "Windows package managers are not supported" comes from the fetch tool's reading of the page.
- Amp: the legal company name; whether `@sourcegraph/amp` outlives its announced removal; the "Neo" page was read only as a search snippet.
- Kimi: an npm package; any community `kimi` command.
- Copilot and Crush: the docs I read do not say "TUI" in words; the claim rests on the interactive launch description and on the code.
- Qwen: the docs name no parent company; the Alibaba link rests on the GitHub org description.
- Searched: the vendors' docs and READMEs above, the npm registry for six packages, PyPI for two, the Cursor, Grok, Amp, Kimi and Aider install scripts (read as text), `gh api orgs/...` for seven orgs, this PC's `.grok`, `.cursor` and `%LOCALAPPDATA%\cursor-agent` folder names.

## Addendum 2026-12-07: what this PC's installs put down (#383)

Read-only check by the adapters builder for #383. Nothing installed or updated. The only program run was Grok's own binary, by its full path, with `--version`; `version.json` and the `bin` folder's file times were the same afterwards. Labels as above: **this PC** = read or run here.

**Grok (this PC).** `where.exe grok agent cursor-agent agent-host` finds `C:\Users\<user>\.grok\bin\grok.exe` and `C:\Users\<user>\.grok\bin\agent.exe`, and no `cursor-agent` or `agent-host`. `.grok\bin` holds:

| File | Size | Modified | SHA-256 |
|---|---|---|---|
| `grok.exe` | 176011920 | 2026-10-25 10:16:58 | `1E03C16C...296BA326` |
| `agent.exe` | 176011920 | 2026-10-25 10:16:58 | `1E03C16C...296BA326` (the same file) |
| `grok.exe.old` | 165241672 | 2026-10-10 23:26:22 | `591675B9...F7925A` (the previous update) |
| `grove.exe`, `grove-credential.exe`, `grove-fsmonitor.exe` | | 2026-10-25 | not hashed |

- The files carry no version resource (FileVersion, ProductName and CompanyName are empty). `grok.exe` is Authenticode-signed by `CN=X Corp., O=X Corp., L=Bastrop, S=Texas, C=US`.
- `.grok\version.json` reads `"version": "1.0.70"`, checked 2026-10-25; `.grok\CHANGELOG.md` tops at "1.0.70 — 2026-10-23"; `.grok\README.md` installs with `curl -fsSL https://x.ai/cli/install.sh | bash` (the native installer, not `unified/`).
- `"...\.grok\bin\grok.exe" --version` prints `grok 1.0.70 (f50904eaee6c) [stable]`, exit 0. `"...\.grok\bin\agent.exe" --version` prints the same line, exit 0.

**What that changes.** Grok's native installer already put `agent.exe` beside `grok.exe` as a copy of it on 2026-10-25, five weeks before the 2026-11-30 merger, and that `agent` is Grok (it answers as Grok). So "the unified Grok installer makes `grok.exe` and `agent.exe` copies of one binary" (finding 3) is not new with the unified installer: the native one does it too. On this PC, `recognised.rs`'s rule that `agent` under `.grok\bin\` is not Cursor holds, and Grok's `version_shape` (`^grok \d+\.\d+\.\d+ \(`) matches what this build prints.

**Cursor (this PC).** Cursor's CLI is not installed: no `%LOCALAPPDATA%\cursor-agent`, no `cursor-agent` on PATH, no `%USERPROFILE%\.cursor\grok-switch.json`, `CURSOR_CONFIG_DIR` and `XDG_CONFIG_HOME` unset. The Cursor IDE is: `%LOCALAPPDATA%\Programs\cursor\Cursor.exe`, ProductName Cursor, ProductVersion 3.32.10, CompanyName Anysphere. Its `resources\app\bin` holds `cursor`, `cursor.cmd`, `cursor-tunnel.exe` and `code-tunnel.exe`, and no `agent` or `cursor-agent` anywhere under the IDE folder.

**Others (this PC).** No `opencode` or `amp` on PATH, no `%USERPROFILE%\.amp\bin`, and none of their npm packages in `%APPDATA%\npm\node_modules`. No winget package folder for xAI, Cursor, opencode or Amp.

**Still unverified** (neither installed here): Cursor's own CLI (`cursor-agent.exe` and its `agent.exe` copy in `%LOCALAPPDATA%\cursor-agent`, and what its `--version` prints); the unified Grok build (`agent-host.exe`, its `grok.exe` and `agent.exe` copies, and what its `--version` prints, which may not match `version_shape`); and what `agent` runs once Cursor's Grok switch is on. Whether Cursor's own CLI and Grok are one binary rests on the unified installer's text alone; Cursor's own installer still downloads its own `cursor-agent` from `downloads.cursor.com` (finding 3).

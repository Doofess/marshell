# "Allow Marshell to Input": is a Settings toggle safe, and what must guard it

Date: 2026-12-08. Branch `research-marshell-input-toggle`, from `main` at 07e4f521. Read-only research: no code, no setting, no install.

## Question

The owner wants a Settings toggle, "Allow Marshell to Input", off by default. When on, Marshell may type text into a tab's terminal, and possibly press Enter, for some of its features (issues #391, #393). `SCOPE.md` says "Marshell itself never presses Enter in a terminal". Is the toggle safe enough, and what must guard it?

## Answer

Yes for typing text without Enter, which Marshell already does today through routes that all stop short of Enter. Such text is only ever staged, and the person submits it. So the toggle's text half mostly gates what exists.

Pressing Enter is a different kind of feature: it turns a staged edit into an executed command or an approved prompt, and it breaks one guarantee that appears in six places: SCOPE.md:36, the threat model, PLAN.md 913, 1154, 1273 and the skill. Enter is safe enough only behind guards that are all checked in the core, per call, at write time:

1. A per-feature allow list, not one global switch.
2. Shell at prompt, from the existing `CommandState::Prompt` (OSC 133).
3. A foreground re-check immediately before the write.
4. Bracketed paste for the text, then a separate Enter.
5. A visible notice for each Enter.
6. No elevated tabs, no harness tabs, no pending approval.

Without the Enter half, the minimum is guards 4 and 6 plus the existing refusals, which are already there. The toggle should not make `POST /input`, `/fill` or the `marshell send` CLI press Enter. The token is the only thing standing between another local process and those routes (threat model, below), and an Enter-capable route behind the same token is remote code execution as the user for any process that can read `endpoint.json`.

## 1. Every path that writes to a tab's pty today (this repo, main 07e4f521)

All of them end in `Session::write_input` (`crates/core/src/pty/session.rs:699`). Routes sit in the token-guarded router (`crates/core/src/server/mod.rs:1565-1602`). The route list is this scan's result, from `grep write_input|type_in`.

| # | Path | Can it send Enter or newline | Who calls it | Guards |
|---|---|---|---|---|
| 1 | Pane keystrokes, WebSocket `ClientFrame::Input`, `server/pty_ws.rs:120-130` | Yes, any byte (the person's own keys) | Webview with the token (WS subprotocol) | Dropped if elevated (117), dropped if frozen (122). Counts as typing: `release_tab` and `note_input` (126-127), except passive reports |
| 2 | `POST /v1/sessions/{tab}/input`, `server/sessions.rs:1086-1105`, route `mod.rs:1565` | No newline: `\r` and `\n` refused (1097). **Other controls are not refused**, so ESC, Ctrl+C, `\x1b[13u` (CSI-u Enter) and `\x1b[201~` pass | Anyone with the token: webview, CLI, hook bridge | Elevated 409 (1091), frozen 409 (1094). No waiting or foreground check. Calls `release_tab`, which releases a held permission card (1101) |
| 3 | `POST .../fill`, `server/fill.rs:162-236`, route `mod.rs:1566`; the CLI's `marshell send` and `new --prompt` (`crates/cli/src/client.rs:77-85`) | No. `check_text` (fill.rs:32) refuses every C0, DEL and C1 control, max 4000 chars | CLI with token (the skill tells harnesses to use it, `agents/skill/SKILL.md:19-20`) | Ended, elevated, paused, `Waiting` (held card, pending NeedsPermission or NeedsQuestion, unanswered Claude SessionStart, agent_prompt) via `assess` (fill.rs:84-126). `wait` mode holds until output has been quiet 1.5 s (45). Does not release holds (230). No bracketed paste |
| 4 | `POST .../paste`, `server/attachments.rs:109-149` | No. Comment must have no control chars (`check_comment`, 69) | Webview (region to prompt, PDF/image) | Elevated, frozen; attachment name must match `<digits>[-<digits>].png` and exist. Bracketed when the program asked (`paste_pieces`, 80) |
| 5 | `POST .../paste-paths`, `attachments.rs:163-207` (drop) | No. `pasteable` (155): absolute, no `"`, no control chars; 1-32 paths; must exist | Webview on drop | Elevated, frozen. Bracketed per piece when the program asked. Quoting by `dropped_path_ref` per shell family |
| 6 | `POST .../review`, `.../comments`, `server/changes.rs:260-356`; `type_in` at 252 | No. Base has no control char (266); comments allow `\n` and `\t` only (`comments_refused`) and a `\n` becomes CR **inside** a bracketed paste (`changes.rs`, comments route, only when the pty asked for bracketed paste) | Webview (Changes panel, review) | `agent_ready` (235): needs an agent (not a plain shell), then the same `busy` refusals as fill (ended, elevated, paused, waiting, not_ready). `release_tab` and `note_input` |
| 7 | `POST .../ask` (GitHub "ask the agent"), `server/github.rs:1033-1080` | No (`typed_text`) | Webview | `agent_ready` as in 6 |
| 8 | Elevated tabs: Tauri command `elevated_input`, `src-tauri/src/main.rs:44` into `Trusted::input`, `server/mod.rs:1318-1328` | Yes (keys) | Webview only, in process, no token | Only for a session that is elevated (1310). The token API refuses elevated tabs on every route above (`API_WRITE_COPY`, `pty/elevated.rs:21`), tested in `crates/core/tests/elevated_api.rs:686-706` |
| 9 | Handoff (`marshell new --agent x --prompt`) | No. It is path 3 after start, with `wait` | CLI with token | Same as 3. A handoff from the skill is model-driven, so it is the likeliest path to want Enter and the likeliest to be abused |
| 10 | Prompt line (webview) | Held in the webview; the person presses Enter in the pane, so path 1 | Webview | PLAN.md 913: "While a session waits on the user, the prompt line keeps its block" |
| 11 | Replies to terminal queries (DSR), `session.rs:446` | Not text | Core itself | Passive reports are not counted as typing (`reports::is_passive_report`) |

Notes. (a) There is no `Enter` route anywhere in production code: every `\r` write found is in tests (`crates/core/tests/fill.rs:152`, `tasks.rs:1216`, `session.rs:145`, and others). (b) "Handoff" in the brief has no route of its own: the code is path 9 / fill; `grep -i handoff` finds only `rollout.rs` and `foreground.rs` (shell-panel adoption of an agent, not input). (c) The `/input` route is the weakest of the text paths: the line break check is the only one, and the comment on it (sessions.rs:1083-1085) says "the user reads it first". Escape bytes are allowed, so a token holder can already send `ESC[13u`, or Ctrl+C, today, which is Enter or an interrupt for programs that read CSI-u. Fill closed that hole in its own check (fill.rs:29-31); `/input` did not.

### What the docs say about input today

- `SCOPE.md:36`: "Don't send input to an agent session the user is running, or approve anything on their behalf. Marshell itself never presses Enter in a terminal." (Under "Never". It binds the agents that develop Marshell as well as the product, so the owner would have to change the wording.)
- `docs/adr/0001-threat-model.md:46-50`: "`/v1/sessions/{tab}/input`, paste and paste-paths. Token only; anyone with the token can type into any session ... the token is the boundary. Marshell never presses Enter on its own. Prompts, pastes and dropped paths are placed in the input, and the person sends them. Input sent through the API counts as typing: it releases a held permission request."
- `docs/PLAN.md:227` "Enter never allows." (permission card, a different Enter: the card's own key). `:388` risk table "Accidental approval: focus-gated card, 500 ms arming delay, Enter never allows, hold-to-allow for risky requests, no global approve key". `:865-867` routes "no Enter", "never Enter". `:878` "bracketed paste ... never Enter". `:888` drop "with no Enter". `:913` "Every feature here only fills the prompt line; the user edits it and presses Enter. Marshell still never types into a terminal on its own." `:1154` send "never presses Enter". `:1273` `new --prompt` "without pressing Enter". `:1292` skill body says the same.
- `.claude/rules/local-api.md` (auth rules): token on every request, Host check, CSP loopback, `endpoint.json` owner-only.
- Contradiction to settle: PLAN.md:913 says "Marshell still never types into a terminal on its own", yet the code types on a user click in the webview. "On its own" means "without a user action". A toggle that lets a feature press Enter needs that sentence and SCOPE.md:36 rewritten, not just a switch added.
- The skill is at `crates/core/src/agents/skill/SKILL.md` (not `.claude/skills/marshell`, which holds only `marshell-live-check`, `marshell-ship`).

## 2. Prior art (primary sources, fetched 2026-12-08)

| Tool | What it does | Guards found |
|---|---|---|
| Windows Terminal `sendInput` | `{ "action": "sendInput", "input": "..." }`: "The text input to feed into the shell"; escapes written as `\u001b`; unbound by default. https://learn.microsoft.com/en-us/windows/terminal/customize-settings/actions | None documented: no bracketed paste, no foreground check, no confirmation. The input comes from the user's own settings file, so the boundary is the file. Its `tasks` suggestions list the `sendInput` actions |
| VS Code `sendSequence` | "send a specific sequence of text to the terminal, including escape sequences"; the page says "providing shell input should be an explicit action or configuration by the user" and no auto replies are configured by default. https://code.visualstudio.com/docs/terminal/advanced | The guard is user configuration only. Auto replies are off by default, exact-match on output |
| VS Code "Run Recent Command" | Runs a command from history; holding Alt "write[s] the text to the terminal without running it". Needs shell integration command detection. https://code.visualstudio.com/docs/terminal/shell-integration | No confirmation; Alt is the no-execute escape. Page says nothing of foreground checks |
| VS Code `Terminal.sendText` (extension API) | **Not verified**: the vscode-api page is 2.4 MB and my 200-300k-character slice did not reach `sendText`. Not found, not guessed | |
| iTerm2 Python API `async_send_text` | Signature `async_send_text(text, suppress_broadcast=False)`, "as though the user had typed it". https://iterm2.com/python-api/session.html | Page says nothing on newline or permission. `suppress_broadcast` stops the text going to every broadcast session. (Documented separately: the API is off until the user enables it. Not fetched here, so not claimed.) |
| WezTerm `pane:send_text` / `send_paste` | `send_text` "Sends text to the pane as-is." `send_paste` sends "as if it had been pasted from the clipboard"; in bracketed paste mode it sends a bracketed paste and does not rewrite newlines. https://wezterm.org/config/lua/pane/send_text.html and `send_paste.html` | `send_text` has none. `send_paste` is the safer one, and the only one here with a bracketed paste |
| tmux `send-keys` | `send-keys [-FHKlMRX] [-c target-client] [-N repeat-count] [-t target-pane] [key ...]`. `-l` sends literal UTF-8 (no key-name lookup). A key such as `Enter` is a key name, so any key name goes through. https://man7.org/linux/man-pages/man1/tmux.1.html | None per call. The guard is the socket: "tmux creates sockets so that only the owner and root can access them" and the page warns against granting access to untrusted users, "even read-only" |

Pattern across all of them: none puts a gate on the send itself. Each relies on a capability boundary (a settings file, a socket mode, an API toggle) and on the sender being the user. Marshell's boundary is a per-launch bearer token in an owner-only file, plus Host and Origin checks. The tools that address paste safety (WezTerm `send_paste`, VS Code's Alt) separate "type" from "run". So the useful prior art for Marshell is the split: staged text uses bracketed paste, running is a separate, explicit act. No tool in the list refuses to send while a non-shell program is in front; that guard would be new.

## 3. Risks and the guard that closes each

| Risk | Where it bites today | Closing guard |
|---|---|---|
| Input answers a harness's permission prompt (a "1", "y", Enter) | Path 2 `/input` has no waiting check and even releases the held card (sessions.rs:1101). Paths 3, 6, 7 refuse while `Waiting` (fill.rs:108-120). Enter would approve a prompt Marshell's own card rule says Enter never allows (PLAN 227) | Enter allowed only when the tab is a plain shell (no agent) **and** `CommandState::Prompt` (`registry.rs:1277-1279`) **and** `!has_tab` hold **and** `!agent_prompt_showing`. Never Enter on an agent tab. Never release a hold from an automated write |
| Foreground changed between check and write (race) | `assess` and `write` are separate steps; `wait` loops with a 100 ms poll, so seconds pass. The foreground watcher polls once a second (foreground.rs:15) | Re-read state under one lock immediately before the write (check-and-write in a single registry call), refuse unless still `Prompt`. A residual window of a few ms remains: the person can type or a program can start in that time. A shell at its prompt that has started a command is `Running`. Marker `Executed` makes that visible |
| Another local process holds the token | Any process that reads `run/endpoint.json` (owner-only ACL, so same-user processes only) can call `/input` and `/fill` | The toggle must be checked server-side per call, not in the webview. Keep Enter off every token route: Enter only through a new route, or an in-process Tauri command like `elevated_input`, that the webview alone can reach (no token). Then a token holder gets what it has today. Rate limit and a one-shot nonce from the webview are further options. Do not read `endpoint.json` to test this (SCOPE) |
| Newline and escape injection through paths and text | Drop: `pasteable` refuses `"` and controls (attachments.rs:155). `/input` allows ESC (see note c) | Keep refusing every C0, DEL and C1 (fill.rs:32) on any text that precedes an Enter. Wrap in bracketed paste when the pty asked. If it did not, refuse Enter rather than type raw. A path with `;`, `&`, `$()` or backticks passes `pasteable`; `dropped_path_ref` quotes per shell family (attachments.rs:196). With Enter, any quoting miss becomes execution, so quoting needs a test per shell family before Enter is allowed there |
| Elevated tabs | Token routes refuse elevated tabs (`API_WRITE_COPY`) | Keep it. The toggle never applies to elevated tabs (a token holder typing Enter into an administrator shell is privilege escalation). Only the webview door, `Trusted::input`, reaches them |
| Agent drives agent | The skill lets a harness call `marshell send`; model output (or a prompt-injected page) becomes terminal input | Allow list per feature (Marshell's own buttons) and never the CLI/skill path; the CLI stays fill-only. The harness is the party the toggle is least safe against |
| User forgets the toggle is on | | Visible notice: a persistent indicator on the tab, and a toast naming the feature when an Enter is sent. Off at every launch is an option |
| Wrong tab | Tab ids are in the URL; `marshell send` can name any tab | The write names the tab the feature was started from; re-check the tab id and process generation at write time |

## Recommended minimum guard set

1. Keep the text half as it is (no Enter); the toggle may gate it, but it is not a safety control.
2. For Enter, a per-feature allow list (each feature opts in by name; the toggle is the master gate, off by default), checked in the core.
3. Enter only on a plain shell tab at a prompt (OSC 133 `Prompt`), no hold, no agent prompt, not elevated, not frozen; check and write under one registry call, text sent as a bracketed paste (or refused), Enter sent as a separate write after the paste ends.
4. Enter never through token routes `/input` and `/fill` or the CLI/skill; only from the webview via an in-process path.
5. A visible per-tab notice and a log line for each Enter. Rewrite SCOPE.md:36, ADR 0001 and PLAN.md 913 first, as the owner's decision.
6. Also close the `/input` gap: refuse C0 and C1 controls there as fill does, or the toggle is moot.

## Not found / unverified

- VS Code `Terminal.sendText(text, shouldExecute)` and iTerm2's API authorization prompt: not fetched in full.
- Whether xterm.js in Marshell turns a bracketed-paste CR into a newline for every shell. Not tested on this PC.
- No probe was run on this PC; everything under section 1 is a read of the source at 07e4f521, and section 2 is documented, not tested.

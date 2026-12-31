# Codex CLI 0.180.0: which signal reports each wait on the person (#785, #719)

- Date: 2026-12-31. Codex on this PC: `codex --version` printed `codex-cli 0.180.0`.
- Source: openai/codex at tag `rust-v0.180.0` (tag object `3faccb326e929ab5f813ba00237b1b598b3fc618`, commit `cc8ab2ea5654c15673ca3095fee461c88429a0c3`). All `file:line` below are at that tag, under `codex-rs/`.
- Nothing was run but `codex --version` and `codex --help`. No harness session, no `~/.codex`, no credential.
- Marks: **source** (file:line), **documented** (URL), **earlier** (an earlier note).

## Answer

1. **Codex 0.180.0 reports its own waits to the terminal with OSC 7501** (`ESC ] 7501 ; state=…:app=codex[:kind=…][:id=…] ESC \`). States: `idle`, `working`, `blocked`, `done`, `error`, `clear`; `kind` is `permission`, `question` or `auth`. It does not depend on focus, on `tui.notifications` or on hook trust. It covers approvals, both question tools, MCP elicitation, the folder trust screen and "Hooks need review", and it says when each ends. StackADE does not parse it (searched `crates/core/src` for `7501`: no hit). **Whether it gets through StackADE's ConPTY was not seen** (probe 1).
2. **It does not cover the "Implement this plan?" menu** (it reads `done`) **or the sign-in screen** (nothing). No hook covers them either.
3. **Hooks alone** cover: approvals of commands, patches, network and MCP tools (`PermissionRequest`), and both question tools (`PreToolUse` by `tool_name`). They do not cover `request_permissions` approvals by `PermissionRequest`, MCP elicitations, trust, hooks review or sign-in. No hook field carries Plan mode or a proposed plan.
4. **A queued async question is not a wait while the turn runs.** The turn goes on, and when it ends the live TUI drops the question.
5. **Approval prompts take `y a p d n c r`, digits, Enter, Esc and Ctrl+C**, by kind (table below). Most are rebindable.
6. **No hook runs before trust, hooks review or sign-in.** Hooks start with the first turn.

## 1. The waits

| Wait | Hooks (fields that tell it apart) | Hook that marks its end | OSC 7501 | Terminal notification (`tui.notifications` type: text) |
| --- | --- | --- | --- | --- |
| Command approval | `PermissionRequest`, `tool_name` `Bash` | `PostToolUse` after yes; none after no | `blocked:kind=permission`, then `working` | `approval-requested`: `Approval requested: <command>` |
| Terminal input approval | `PermissionRequest`, `write_stdin` | as above | as above | `Approval requested: send terminal input` |
| Patch approval | `PermissionRequest`, `apply_patch` | as above | as above | `Codex wants to edit <path or "N files">` |
| Network approval | `PermissionRequest`, `Bash`, `tool_input.description` `network-access <target>` | as above | as above | `Approval requested: network access to <host>` |
| `request_permissions` (feature `request_permissions_tool`, off by default) | **`PreToolUse` only**, `tool_name` `request_permissions` | `PostToolUse` when answered | `blocked:kind=permission` | **none** |
| MCP tool approval | `PermissionRequest`, the MCP tool's hook name | `PostToolUse` after yes | `blocked:kind=permission` | `Approval requested by <server>` |
| MCP server elicitation (form) | **none of its own** | none | `blocked:kind=question` | `Approval requested by <server>` |
| `request_user_input` | `PreToolUse`, `tool_name` `request_user_input`, `tool_input.questions` | `PostToolUse` (answered), `Interrupt` (Esc, inferred) | `blocked:kind=question` | `plan-mode-prompt`: `Plan mode prompt: <header>` |
| `request_user_input_async` | `PreToolUse`, `tool_name` `request_user_input_async`; `PostToolUse` follows at once | **none for the answer**; `UserPromptSubmit` carries the reply | `working` while the turn runs | `async-question`: `Question: <title>` |
| "Implement this plan?" | **none** beyond the turn's `Stop` | `UserPromptSubmit` `Implement the plan.` on yes; **none** on "stay in Plan mode" | **`done`** | `plan-mode-prompt`: `Plan mode prompt: Implement this plan?` |
| Folder trust | **none** | none | `blocked:kind=permission:id=startup/trust`, then `clear:id=startup/trust` | none |
| "Hooks need review" | **none** | none | `blocked:kind=permission:id=startup/hooks`, then `clear:id=startup/hooks` | none |
| Sign-in missing (start screen) | **none** | none | **none** | none |
| Sign-in expired mid-session | `UserPromptSubmit`, then **no `Stop`** | none | `error` | none found |
| Verification or app sign-in asked by a tool | none of its own | none | `blocked:kind=auth` | none found |

`notify` program: one payload type only, `agent-turn-complete`, so it reports none of these waits (**source** `hooks/src/legacy_notify.rs:19`; same at 0.174, **earlier** `2026-12-06-codex-wait-signals.md` on `research-wait-signals-codex`).

### OSC 7501

- **Source** `tui/src/terminal_program_status.rs:200` (root record), `:296` and `:337` (bytes), `:109` and `:129` (the two startup records, with `id`).
- Sent whenever stdout is a terminal, unless the terminal is an old VTE (`tui/src/terminal_capabilities.rs:590`). No setting, no focus test. `tui/src/chatwidget/status_surfaces.rs:334`: "Reports the displayed thread's actual state independently of terminal title/notification settings".
- Re-worked out on each draw tick and written only on a change (`tui/src/chatwidget.rs:1333`).
- `blocked` comes from the open view (`tui/src/bottom_pane/mod.rs:2052`), and includes an approval or question held back because the person is typing in the composer. So it ends when the person answers, a "no" included, which no hook says.
- Unlike `PermissionRequest`, it shows only when a prompt is queued for the person, so not when auto review decides (inferred from the source: the status is built from the views).
- A dialog record (`id=startup/…`) never clears the root one.
- The protocol: **documented** https://mitchellh.com/writing/program-status-osc7501, spec https://www.superlogical.com/rex/docs/build/program-status. OpenAI's hooks page does not mention it; no OpenAI page on it was looked for beyond that.
- Not read: what the status says for an approval of a background (non-displayed) agent thread.

### Permission approvals

- `PermissionRequest` has one call site, `core/src/tools/approvals.rs:628`, inside `request_approval_with_user_prompt`. Commands, patches, network and MCP tool approvals go through it.
- **`request_permissions` does not.** `core/src/session/mod.rs:4029` asks only the auto reviewer and then sends the event to the person (`:4098`). This corrects `2026-12-06-codex-wait-signals.md`, which said `PermissionRequest` fires for it (it read the payload function, `approvals.rs:203`, not the call path).
- The hook runs before auto review, so it can report a wait when no person is asked (**earlier**, same note; unchanged order at `approvals.rs:628`).
- `TUI` notify calls: `tui/src/chatwidget/tool_requests.rs` (exec, patch, elicitation; `handle_request_permissions_now` has none).

### Its own question

- `PreToolUse` fires for both tools: neither handler overrides the default payload (`core/src/tools/registry.rs:166`, applied at `:950`), and the name stays plain (`request_user_input`, `request_user_input_async`). **documented** https://learn.chatgpt.com/docs/hooks: PreToolUse covers "other local function tools"; it does not name these two.
- StackADE installs `PreToolUse` and `PostToolUse` with no matcher (`crates/core/src/agents/codex/hooks.rs`), so both already reach it; `tool_phrase` folds them to "Working".
- `request_user_input` is offered in Plan mode, and in Default mode only with `default_mode_request_user_input` (under development, off). **False-wait trap:** called in a mode that lacks it, `PreToolUse` has fired and the handler then returns an error with no prompt and no `PostToolUse` (`core/src/tools/handlers/request_user_input.rs:70`).
- Only in Plan mode is it blocking (`:79`). Outside Plan mode the TUI can resolve it by itself after a time.

### Plan menu

- The menu is a plain selection list opened after the turn (`tui/src/chatwidget/turn_runtime.rs:275`); a list view reports no `blocked` kind, so the status is `done`.
- **No hook carries the plan mode.** `hook_permission_mode` returns only `bypassPermissions` or `default` (`core/src/hook_runtime.rs:1128`), so `permission_mode` is never `plan`, although the documented values include it. `Stop` has `last_assistant_message`, `stop_hook_active` and the common fields (`hooks/src/schema.rs`); in Plan mode the `<proposed_plan>` block is stripped from the message (`core/src/stream_events_utils.rs:39`, `core/src/session/turn.rs:3129`).
- The only signals: the `plan-mode-prompt` notification, when notifications are sent at all (below), and, as a file rather than a signal, the rollout's `Plan` item and the turn context's collaboration mode (`rollout/src/policy.rs`, `TurnItem::Plan` is persisted). The menu also does not open with a follow-up queued or another popup up, so a plan item in the rollout is not proof that it is showing.

### Trust, hooks review, sign-in

- Trust: `tui/src/onboarding/onboarding_screen.rs:747`. Hooks review: `tui/src/startup_hooks_review.rs:110`. The sign-in step of the same onboarding screen sets no record.
- "Review hooks" opens the hooks browser, which reports no `blocked` kind: the startup record clears and nothing says the person is still there.
- A failed turn returns without `Stop` (`core/src/session/turn.rs:949`) and sets `error` (`tui/src/chatwidget/turn_runtime.rs:401`). That an expired token takes this path is inferred.

### Terminal notifications and title, as StackADE would get them

- Default: `notifications = true`, method `auto`, condition `unfocused` (`config/src/types.rs:811`, `:845`).
- `auto` sends OSC 9 only to Ghostty, iTerm2, Kitty, Warp and WezTerm (`tui/src/notifications/mod.rs:21`). StackADE sets `TERM=xterm-256color` and strips `WT_SESSION`, so it gets a **bare BEL with no text**, unless a `TERM_PROGRAM` is inherited.
- On Windows the TUI turns focus reporting off (`tui/src/tui.rs:281`) and starts as focused (`:855`), so with `unfocused` it may send nothing at all unless a focus event still arrives (probe 2).
- StackADE drops bells and OSC 9 on a row that has live status (`crates/core/src/registry.rs`, `attention_allowed`), so with hooks installed it reads none of these today.
- Another signal that does not depend on focus: the window title starts `[ ! ] Action Required` (blinking with `[ . ]`) while an approval, question or elicitation is open (`tui/src/chatwidget/status_surfaces.rs:42`), with the default `terminal_title`. Not for the plan menu, trust or hooks review.

## 2. Is an async question a wait?

No, not while the turn runs.

- The tool sends the question as an agent message and returns `{"accepted":true}` at once (`core/src/tools/handlers/request_user_input_async.rs:90`, `:146`). The turn goes on; the answer, if given, is sent as user input.
- **When the turn ends (completed, interrupted or failed), the live TUI removes the pending questions** (`tui/src/chatwidget/protocol.rs:612`, `:625`, `:641`; `tui/src/bottom_pane/async_questions/state.rs:229`, which clears all). Only an answer already typed goes back into the composer. So after `Stop` there is nothing left to answer, and "Done" is right.
- The status would say `blocked:kind=question` only for a question still pending with no task running (`bottom_pane/mod.rs:2052`: "Async questions only block once the agent is no longer running"), which the lines above leave to replay and resume.
- A 30 s timer is set on a question not opened (`state.rs:19`), shown as a countdown. I found no code that acts when it reaches zero (probe 4).

## 3. Approval prompt keys (defaults)

Source: `tui/src/bottom_pane/approval_overlay.rs:565` (dispatch), `:882`, `:1068`, `:1088`, `:1129` (options); `tui/src/keymap.rs:782` `defaults()` (approval at `:2421`, list above it).

| Prompt | Answers at once |
| --- | --- |
| Command (and terminal input) | `y` yes; `a` yes for this session; `p` yes, don't ask again for this prefix; `d` no, go on; `n` or Esc no, say what to do. Each only when that option is offered |
| Network | `y` once; `a` this host for this conversation; `p` this host in future; `d` block this host in future; `n` or Esc |
| Patch | `y`; `a` don't ask again for these files; `n` or Esc |
| `request_permissions` | `y` this turn; `r` this turn with strict auto review; `a` this session; `d` or Esc no |
| Elicitation Codex cannot display | `y` accept (no required fields); `n` decline; `c` or Esc cancel |
| All of the above | **digits `1`…`n`** pick and confirm that option (`list_selection_view.rs:318`, `:1044`); Enter confirms the highlighted one; Ctrl+C cancels |
| **MCP tool approval** and elicitation forms (another view, `mcp_server_elicitation.rs:1609`) | digits pick and submit (`:1726`); Enter; Esc and Ctrl+C cancel; F6 declines a form. **No `y`, `a` or `p`** |

Move or open only: Up, Down, `j`, `k`, Ctrl+P/N/J/K, PageUp/Down, Ctrl+B/F, Home, End; Ctrl+A or Ctrl+Shift+A (full screen); `o` (open the asking thread, when labelled). In the MCP view also Left, Right, `h`, `l` (fields), Space (selects), Backspace (clears).

Rebinding: `[tui.keymap.approval]` (`open_fullscreen`, `open_thread`, `approve`, `approve_for_session`, `approve_for_prefix`, `deny`, `decline`, `cancel`) and `[tui.keymap.list]` (`config/src/tui_keymap.rs:520`, `:580`). Not rebindable: digits, `r`, F6, Ctrl+C, Esc as cancel in elicitations. So a letter table in StackADE can be wrong for a person who rebound; OSC 7501 leaving `blocked` needs no keys.

An approval that arrives while the person is typing is held until they pause (1 s), so letters typed then go to the composer (`bottom_pane/mod.rs:2315`), after `PermissionRequest` has already fired.

## 4. Do hooks run before trust, review or sign-in?

No.

- `SessionStart` is dispatched from inside the first turn (`core/src/session/turn.rs:412`); the other events belong to a turn or a tool call. Trust, hooks review and sign-in all come before any turn (**source**; **earlier** `2026-12-31-owner-hand-test-live-check.md`, commit `77b5ece7`: trust and sign-in showed no hook).
- A new or changed hook is skipped until trusted (**documented** https://learn.chatgpt.com/docs/hooks); `--dangerously-bypass-hook-trust` skips that for one run (**this PC**, `codex --help`).
- A hook therefore cannot report any of the three. OSC 7501 reports trust and review.

## Recorded bodies (#797)

`crates/core/tests/fixtures/codex/hooks/0.180.0/` holds the hook events of both question tools and of the message, the end and the interrupt after them, from the hook logger of the probe on 2026-12-31. The logger kept no whole bodies: it wrote each event's list of keys, the event, tool, model, mode, turn and tool-use id, and the first 160 characters of `tool_input` (200 of `tool_response`).

- As recorded: the keys, those values but the ids, the queued question's input and result, the blocking one's result.
- Stand-ins: the session and turn ids, the blocking question's tool-use id, every path, the prompt, the last message, and the end of the blocking question's input.

The same run shows that a subagent's end has a hook: `SubagentStop` came 1.4 s after its last result (`sub-a`). StackADE doesn't install it.

## Needs a probe

One attempt at probe 1 without Codex was refused: the git guard does not let a scout run a script file (`pwsh -File <scratch>\…\probe.ps1`, "a script the guard can't read"). The two scripts are left in `%TEMP%\stackade-scout\codex-waits\osc-probe\` (`probe.ps1`, `child.ps1`) for someone who may run them.

1. **Does OSC 7501 pass ConPTY?** Without Codex: copy `conpty.dll` and `OpenConsole.exe` from `src-tauri\resources\conpty\x64\` beside the scripts, then `pwsh -File probe.ps1 -Dll <that folder>\conpty.dll -Child <that folder>\child.ps1`, and once more with `-Dll kernel32.dll` (the inbox ConPTY). Pass: the output holds `<ESC>]7501;state=blocked:kind=permission:app=codex<ESC>\`, the `:id=startup/hooks` one and `state=clear`.
2. **The real TUI, in a scratch `CODEX_HOME` with a signed-in test home,** logging the raw pty bytes: (a) a new folder and new hooks: the two startup records and their clears; (b) a command approval answered `y`, `3`, Esc: `blocked` then `working`; (c) StackADE's window not in front: whether a BEL or OSC 9 arrives at all; (d) a subagent's approval while another thread is shown.
3. **Plan mode:** ask for a plan; note whether `<ESC>]7501;state=done` is the last word while the menu shows, and whether the `Stop` body says anything of the plan.
4. **Async question:** have one queued, leave it 40 s without opening it, then let the turn end: whether it stays, and what the status says.
5. **`request_permissions`** with `request_permissions_tool` on: confirm no `PermissionRequest`.
6. **A spent sign-in in a launcher tab:** what shows at start and on the first prompt, and whether `error` follows.

## Searched

`tui`, `core`, `hooks`, `config`, `features`, `rollout`, `terminal-detection` at `rust-v0.180.0`; https://learn.chatgpt.com/docs/hooks; a web search for OSC 7501; this repo's `crates/core/src` and the notes named above.

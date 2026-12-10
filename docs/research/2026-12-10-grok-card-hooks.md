# Grok Build: does a hook mark its permission card showing and gone? (#464, #428)

Date: 2026-12-10. Read-only research. Nothing was installed or run: Grok Build was not started, and no package runner was used. Marshell code read on `current-directory-400` at `dab44b00`.

## Question

Marshell wants to hold a `marshell send` into a Grok Build tab until its permission card is gone, because on native Windows any digit 1-9 picks a card option. Does Grok Build fire a hook event Marshell could read when the card shows, and does any event or other signal mark the card answered or dismissed? Which settings file does Grok read hooks from, what is in the payload, what is the order of events, and does it hold on Windows, WSL and Linux?

## Sources and marks

- **Mirror**: `github.com/xai-org/grok-build`. Newest commit reachable: `2bdd1d6a6369de0e8c68132ea4539e9abd9e14a8`, committed **2026-09-29 16:57 UTC**, "Synced from monorepo", `Source-Revision: 559751fdcec02d413e4c57c8832ab275e4f44980` (`gh api repos/xai-org/grok-build/commits`, 2026-12-10). The mirror is **10 weeks old** on today's date. I read the source from a tarball of that commit, extracted to the scratch folder (not a clone). Paths below are relative to `crates/codegen/`.
- **Docs on this PC**: `C:\Users\Home Office\.grok\docs\user-guide\10-hooks.md` and `05-configuration.md`, shipped with Grok Build **1.0.70** (`.grok\version.json`; `CHANGELOG.md` tops at "1.0.70 - 2026-10-23"). Newer than the mirror by 3.5 weeks. Read as text only; `auth.json` and the other files in `.grok` were not opened.
- **Online docs**: `https://docs.grok.com/build/features/hooks` (fetched 2026-12-10). A short page: it lists the events but not the detail the local docs carry.
- Marks: **[V]** verified by reading the line named. **[V-doc]** stated in the docs named, not checked in source. **[I]** inferred.

## Answer first

1. **Yes, a hook marks the card showing, mostly.** Grok fires `Notification` with `notificationType: "permission_prompt"` just before it asks the user for a tool permission. There is no `PermissionRequest` event: Grok has no such event, and a settings file that names it has the entry skipped. [V]
2. **No hook marks the card answered or dismissed.** What follows an answer depends on the answer, and for "allow" nothing fires until the tool finishes. [V]
   - Deny: `PermissionDenied`, then the turn ends with `StopCancelled` (`permission_rejected`).
   - Ctrl+C on the card: `StopCancelled` (`permission_cancelled`), no `PermissionDenied`.
   - Allow: nothing until `PostToolUse` or `PostToolUseFailure`, after the tool has run.
   - Esc: no event. Esc does not cancel; it parks the card, still pending.
   - "Followup message" answer: no hook found.
3. **Hooks alone can't give "card gone" reliably.** They give a sound upper bound only: a card exists only while a tool call is in flight (`PreToolUse` to its `PostToolUse`, `PostToolUseFailure` or `PermissionDenied`, same `toolUseId`). That window is far longer than the card for any slow tool. [V for the order, I for the use]
4. **Other cards the digits reach fire no hook.** The question card (1-9), the cancel-turn panel (1-4), the feedback modal (1-3) and the MCP elicitation card do not raise `permission_prompt`. Plan approval and diff review do. [V]
5. **The terminal title is a better "showing and gone" signal than any hook, for the permission card only.** While a permission request is queued, Grok sets the title to include `⚠ Action Required`, and it drops when the queue empties. Marshell does **not** read the title today: its terminal view registers only an OSC 133 handler (`src/features/terminal/promptMarks.ts:25`) and no `onTitleChange` appears in `src/` (grep); it would be new work, and whether ConPTY passes crossterm's `SetTitle` through unchanged is not checked [I]. [V in the mirror that Grok sets it; default on; the user can turn it off]

## 1. Which settings file Grok reads hooks from

- **Claude Code's own files are read, as well as Grok's own.** For the user: `~/.grok/hooks/*.json`, `~/.grok/hooks-paths`, then `<home>/.claude/settings.json` and `<home>/.claude/settings.local.json`, then `<home>/.cursor/hooks.json`. For the project (git root): `.claude/settings.json`, `.claude/settings.local.json`, `.grok/hooks`, `.cursor/hooks.json`. `xai-grok-hooks/src/discovery.rs:341-402`. [V]
- Config-layer hooks (`~/.grok/config.toml` and managed layers) are read too (`discovery.rs:407`, `assemble_hooks`). [V]
- **Switch that stops the Claude files being read.** `include_claude = compat.claude && claude_import == NotImported` (`discovery.rs:342-343`). `compat.claude.hooks` defaults on (`xai-grok-config/src/compat.rs:304`, "Every cell defaults on"); `claude_import` is `Imported` once `[claude_compat] imported = true` is in `~/.grok/config.toml` (`xai-grok-config/src/claude_import.rs:21-33`). That marker is written by `/import-claude`, which the 1.0.70 docs say brings over "permissions, environment variables, MCP servers, hooks, and paths" (`04-slash-commands.md:529`). [V for the switch; V-doc for what the import does]
  - So for a person who ran `/import-claude`, Grok no longer reads `~/.claude/settings.json` live. If the import copied the hooks, Marshell's entries are then copies in Grok's own files and go stale. [I]
  - **This PC**: `.grok\config.toml` has no `claude` text (grep, no match), so no marker: the Claude files are read live. [this PC, 1.0.70]
- **Trust gate.** `~/.claude/settings.json` hooks run "After folder trust"; the home folder and drive roots count as trusted; in an untrusted folder the user's own hooks are held back too (`10-hooks.md:66-69, 84`). [V-doc, 1.0.70] No Marshell event reaches an untrusted folder's Grok tab, whatever is installed. [I]
- **Home folder on each platform.** `xai_dirs::home_dir()` is `std::env::home_dir()`, "`HOME` on Unix, `USERPROFILE` on Windows" (`xai-dirs/src/lib.rs`, doc on `home_dir`, line 33; also `xai-grok-shell/src/claude_import_state.rs:121`). A Grok in WSL or Linux reads its own distro's `$HOME/.claude/settings.json`, which is what `crates/core/src/agents/claude/hooks.rs:1908` already assumes. [V for the code path; I that WSL's `$HOME` is the distro's]
- **Unknown events are skipped, not fatal.** A settings file with `PermissionRequest`, `TaskCreated`, `FileChanged` or `WorktreeCreate` keeps its known events: `xai-grok-hooks/src/config.rs:1411-1448` (test `claude_settings_with_unknown_hook_events_skipped_leniently`, "assert_eq!(specs.len(), 2)"). So Marshell's `PermissionRequest` entry (`crates/core/src/agents/claude/hooks.rs:46`) does no harm in Grok and never fires there. [V]

## 2. Events Grok fires and the payload

- The event list is exactly sixteen names: SessionStart, UserPromptSubmit, PreToolUse, PostToolUse, PostToolUseFailure, PermissionDenied, Stop, StopFailure, StopCancelled, Notification, SubagentStart, SubagentStop (with legacy SubagentEnd), PreCompact, PostCompact, SessionEnd. `xai-grok-hooks/src/event.rs:58-170`. **No `PermissionRequest`.** The online page agrees: "There is no PermissionRequest row" (`https://docs.grok.com/build/features/hooks`). [V]
- **Common fields** on every event: `hookEventName` (grok's snake_case value) and `hook_event_name` (Claude's PascalCase value), `sessionId` (`session_id` alias), `cwd`, `workspaceRoot`, `timestamp`, `transcriptPath`, `promptId`, `permissionMode` (`permission_mode`). `event.rs:359-375` and the alias table at `event.rs:378-389`; the envelope is built at `xai-grok-shell/src/session/acp_session/hooks.rs:143-161` with `cwd: self.session_info.cwd`. [V]
- **Tool events** carry `toolName` (`tool_name`), `toolUseId` (`tool_use_id`), `toolInput` (`tool_input`), `toolInputTruncated`; PostToolUse adds `toolResult` (`tool_response`), `durationMs`; PostToolUseFailure adds `error`, `isInterrupt`. `event.rs:437-532`. [V]
- `permissionMode` is `default`, `auto`, `plan` or `bypassPermissions` (`10-hooks.md:679`, V-doc). In `bypassPermissions` the pager auto-allows without a card (`xai-grok-pager/src/app/acp_handler/permissions.rs:25-40`). [V]
- **Hook process** gets `GROK_HOOK_EVENT`, `GROK_HOOK_NAME`, `GROK_SESSION_ID`, `GROK_WORKSPACE_ROOT`, `CLAUDE_PROJECT_DIR`, set over the inherited environment (`xai-grok-hooks/src/runner/command.rs:215-225`; there is no `env_clear`: grep). The JSON is on stdin. [V] `GROK_HOOK_EVENT` is the marker Marshell's bridge already keys on (`crates/core/src/agents/claude/hooks.rs:106-111`).
- **`Notification` payload**: `notificationType`, `message`, `title`, `level` (`event.rs:540-552`). In the mirror's alias table `notificationType` has **no** snake_case alias (`event.rs:378-389`), so Marshell's fold, which reads `notification_type` (`crates/core/src/agents/claude/status.rs:186`), would see nothing from the mirror's build. The 1.0.70 docs list `notification_type` among the aliases sent (`10-hooks.md:674`), so a later build fixed it. [V in the mirror; V-doc for 1.0.70; the version where it changed is unknown]

## 3. The order around a permission card

Source: `xai-grok-shell/src/session/acp_session_impl/tool_calls.rs`, unless named.

1. `PreToolUse` fires for **every** tool call, awaited, before any permission check (`prepare_tool_call`, `tool_calls.rs:1631-1651`; `apply_pre_tool_use_gate` at `:1301-1384`, `dispatch_pre_tool_use(...).await` at `:1317`). It is not a card marker: most calls never get a card. A `PreToolUse` hook can answer `ask`, which forces a card (`HookDecision::Ask` at `:1337`, `hook_forced_prompt` in `xai-grok-workspace/src/permission/manager/mod.rs:1337`). [V]
2. Then the permission manager decides. Auto-allow, a stored grant, `bypassPermissions`, `prompt_policy` allow or deny all return without a card (`manager/mod.rs:1305-1330`). [V]
3. If a card is needed, **immediately before the prompt is sent to the UI** the manager signals `user_prompt_notify` (`manager/mod.rs:1363-1367`), which fires the `Notification` hook with `permission_prompt`, message "Tool permission requested" (`xai-grok-shell/src/session/acp_session_impl/updates.rs:957-983`, wired at `spawn.rs:2102`). The prompt itself follows at `manager/mod.rs:1369`. The hook is dispatched from a spawned task, not awaited by the permission path. [V]
   - So the event is not ordered against the card: the hook process may start before or after the card is drawn, and a quick answer can overtake it. [I from the spawn, not measured]
   - `permission_prompt` also fires for plan approval (`tool_calls.rs:2191`, "Plan approval requested") and diff review (`hook_dispatch.rs:47-58`). In the mirror's own words, "`DiffReview` always waits on the user". [V]
   - It carries **no `toolUseId`**. To tie it to a tool call, use the last `PreToolUse` of the same `sessionId`. [V that the payload has no id; I for the pairing]
   - Docs: "`permission_prompt` fires only when a permission UI is actually waiting"; the chain runs in a per-session queue, up to 32 at once (`10-hooks.md:181, 716`, V-doc 1.0.70). The docs also say the queue's chains are given 1.5 s in total at exit.
4. The answer comes back as a `Decision` (`tool_calls.rs:1857-1984`):

| Card answer | Decision | Hook events that follow | Source |
|---|---|---|---|
| Allow once, always, edits for session | `Allow` | none at the answer. `PostToolUse` (or `PostToolUseFailure`) after the tool finishes | `:1983`, `:1144-1190` |
| Deny, deny-always | `Reject` | `PermissionDenied` at once (`toolUseId`, `toolName`, `toolInput`); the loop is `PermissionReject`, and the turn ends with `StopCancelled` reason `permission_rejected` | `:1928-1952`; `turn_end_hooks.rs:133`; docs "a declined permission prompt" (`10-hooks.md:104`) |
| Policy deny | `PolicyDeny` | `PermissionDenied`, no turn end (`ToolLoop::Continue`) | `:1941-1943` |
| Ctrl+C on the card (`PermissionCancel`) | `Cancelled` | **no `PermissionDenied`**; turn ends with `StopCancelled` reason `permission_cancelled` | `:1955-1963`; `turn_end_hooks.rs:134`; the pager sends `RequestPermissionOutcome::Cancelled` (`xai-grok-pager/src/app/dispatch/permissions.rs:237-257`); that this becomes `PromptOutcome::Cancelled` in the shell is [I] |
| Followup message typed on the card | `FollowupMessage` | **no hook found** (`ToolLoop::FollowupMessage`, not a turn end); the model gets the message | `:1964-1974`; I that nothing fires |
| Esc on the options | not an answer: `EscStep::ParkFocus` | **none**; the card stays drawn and pending, keyboard goes to the scrollback, `Tab` or `Space` returns | `xai-grok-pager/src/app/agent_view/key_owner.rs:175-180, 247`; keys at `interactions.rs:30-35` |
| Turn interrupted while the card shows | requester closed → `Cancelled` | `StopCancelled` `user_interrupt` or `permission_cancelled`; the 1.0.70 docs say an interrupt fires `StopCancelled` and that "`Esc` never cancels a running turn" (`10-hooks.md:569`) | `manager/mod.rs:1369-1371`; V-doc |

   Esc ends nothing: the card is pending, and the keyboard is in the scrollback, so a digit probably does not pick an option [I: `key_owner_when_parked` drops the card from the ranking, `key_owner.rs:125`]; but nothing in a hook says the card is parked. The hook-side view is unchanged: still no answer. [V]
5. Any answer in the permission queue also removes the card by non-user means, with no hook: the session closing a tool call (`xai-grok-pager/src/app/agent_view/interactions.rs:1058-1112`, `dismiss_resolved_interaction`, `permission_queue.remove`). [V]

## 4. What else marks the card, besides hooks

All in the pager (the TUI), which Marshell reads through the PTY.

- **Terminal title.** `update_notifications` (`xai-grok-pager/src/app/app_view.rs:5706-5759`) computes `has_perms = !agent.permission_queue.is_empty()` for the active agent view and passes it to the title manager; the `ActionRequired` item writes `⚠ Action Required` into the title (`notifications/title.rs:180-193`) and the title is re-emitted only when it changes (`title.rs:55-76`). Default items put `action-required` first (`notifications/config.rs:72-90`), `[ui.notifications.title] enabled = true` by default (`05-configuration.md:439`). [V]
  - It covers **the permission card only**. It is set from `permission_queue`, not from the question card, cancel-turn panel, elicitation or plan approval (`key_owner.rs:96-108` `blocking_card` shows they are separate). [V]
  - **A parked card still counts**: the queue is not empty, so the title still reads Action Required while the keyboard is in the scrollback. [V]
  - **When the terminal is not focused, it blinks** (the prefix toggles every 15 ticks, `title.rs:20, 186-188`). Focus comes from the terminal's focus reports; if Marshell never sends them, Grok treats the window as focused and the prefix is steady. [V for blink; I for what a ConPTY host sends]
  - Only the active view: on the dashboard view `has_perms` is false (`app_view.rs:5718-5731`). [V]
  - **Cleared** when the queue drains (`update_notifications` runs on the tick). [V]
  - A user who sets `title.enabled = false` or removes the item turns it off. [V]
- **`[[ui.notifications.hooks]]`** (Grok's own, in the user's `config.toml` only): shell commands run on `approval_required`, with `GROK_EVENT`, `GROK_MESSAGE`, `GROK_SESSION_ID`. Fired once per batch of queued permissions, "only_unfocused" by default, no matching "gone" event (`xai-grok-pager/src/app/acp_handler/permissions.rs:42-53`, `notifications/hooks.rs:8-23`, `notifications/mod.rs:42-44`, `185-199`). It runs `sh -c` with no Windows branch (`hooks.rs:15`). [V] Marshell would have to write the user's `config.toml`, which is not a research question; noted only.
- **OSC 7501 "program status"** (Grok 1.0.70 docs): "Grok reports whether it is working, waiting for you (an approval, a question, or a sign-in), done, or failed, and removes the report when it exits", sent when the terminal answers a support query at startup, or when `program_status = "on"` (`05-configuration.md:430-470`). If real, it would mark the question card too. **Not in the mirror** (grep for `7501` in the whole tree: no match), so I could not read when it is set or cleared, or whether a parked card counts. [V-doc 1.0.70 only]
- The ACP route (editors) has its own client hooks and `x.ai/session_notification`; not relevant to a TUI tab. [I]

## 5. Windows, WSL, Linux

- **Event logic is the same on all three**: one code path, no `cfg(windows)` in the permission or hook-dispatch code read above. [V for what I read; I that nothing else differs]
- **Hook process start differs.** Unix runs `sh -c` (`runner/command.rs:158-161`). Windows runs the detected shell: pwsh, Windows PowerShell, Git Bash or cmd (`command.rs:162-170`, `xai_grok_config::shell`), and 1.0.70 docs say PowerShell is started with `-ExecutionPolicy Bypass` (`10-hooks.md:183`). A bare `command` with no spaces, `|`, `&`, `;`, `>`, `<`, `$` or leading `~` is spawned directly (`command.rs:140-148`), which is what the Marshell comment at `crates/core/src/agents/claude/hooks.rs:1908-1913` handles for a distro. [V]
- **WSL**: the Linux Grok runs the hook in the distro, so the Windows `marshell-hook.exe` is reached through interop, and `GROK_HOOK_EVENT` crosses only through `WSLENV`, as Marshell's `DISTRO_WSLENV` does (`crates/core/src/agents/claude/hooks.rs:106-111`). [V code; not run]
- **Digit risk differs**: on Linux and WSL the paste arrives as `Event::Paste` and the permission card ignores it (`xai-grok-pager/src/app/agent_view/input.rs:779-795`, options focus returns `Changed`); on native Windows crossterm gets no `Event::Paste`, and each character is a key, so `1`..`9` at `interactions.rs:91-98` picks an option. [V from the source; the Windows ConPTY half rests on the owner's note and the 2026-12-09 ConPTY report, not re-run]
- **Which process runs the hook.** The 1.0.70 docs describe a "daemon route" (`grok host-server`): there, `Notification` hooks "share one pool with the other observe hooks of every session that `grok host-server` runs", with 64 queued dispatches then dropped (`10-hooks.md:716-718`, V-doc). A hook run from a shared daemon inherits the **daemon's** environment, not the tab's, so a `MARSHELL_TAB_ID` set on the tab's shell would not be visible. The mirror's runner uses the process's own environment with no `env_clear` (V), but I did not find which route a tab uses by default. [I; **unverified**: whether the unified build routes tabs through the daemon]

## 6. Verdict

**Can Marshell know "card showing" from hooks alone? Mostly, not reliably.**
- A `Notification` with `notificationType == "permission_prompt"` from a Grok tab means a tool-permission, plan-approval or diff-review UI is about to show. That is the best hook signal, and it exists in the mirror's source (2026-09-29) and in the 1.0.70 docs. [V]
- It can arrive after the card is drawn, a fast answer can overtake it, it is one-shot with no id, and a slow or dropped hook (the 1.5 s exit wait, the 32/64 pool limits, a 400 ms bridge budget) can lose it. A tab whose hook environment is the daemon's loses the tab id. [V/I as marked]
- It says nothing about the question card, the cancel-turn panel, the elicitation card or any other digit-taking surface. [V]

**Can Marshell know "card gone" from hooks alone? No.**
- The hook-derived upper bound: from a `permission_prompt`, hold until the first of `PermissionDenied`, `PostToolUse` or `PostToolUseFailure` with the same `toolUseId`, `StopCancelled`, `Stop`, `StopFailure`, `SessionEnd`. This is a safe release point, never an early one, **but for "allow" it is the end of the tool, which can be minutes**, and for Esc-park, a followup answer, a card removed by the session, or a lost hook, no event ends it. A hold needs a time limit. [V for the events; I for the rule]
- Never fires: any event at the moment of an allow answer, at Esc, or at a followup answer. [V]

**What can't be known from hooks**: whether a card is on screen right now; which of the card's options was chosen (only deny shows); whether it is parked; whether a question or cancel-turn card is up; anything for a tab whose hooks did not load (untrusted folder, `/import-claude` marker, hooks disabled, `GROK_HOOK_EVENT` marker lost).

**The better signal from the PTY**: the title's `⚠ Action Required` item gives "permission queue non-empty" and "empty again" with the queue's own timing, no hooks, on all three platforms [V that Grok sets it from the queue on every tick: `update_notifications` runs each loop pass and each throttled draw, `app_view.rs:5413`, `event_loop.rs:2314, 2919`; I that the byte reaches Marshell on ConPTY]. It misses the other cards, is off if the user changed the title items, blinks when Grok thinks the window is unfocused, and needs Marshell to start reading titles. [V]

## Where this changes earlier notes

- `crates/core/src/server/hook.rs:166` comment ("Grok Build runs Claude Code's hooks too"): true for discovery (`discovery.rs:370-375`), with the marker and trust caveats in section 1.
- `2026-12-10-recognised-side-pane-428.md` (owner's note, in OneDrive): the digit claim at `interactions.rs:91` is confirmed in the mirror, with two narrowings. A digit past the last option does nothing (`interactions.rs:91-98`: `options.get(idx)` else `Changed`). A non-digit text key typed while the cursor is on a "reject once" row moves focus to the followup text box and is inserted there (`interactions.rs:168-176`); on any other row it is ignored. So text that starts with a letter does not pick an option, and the first digit of a send does, then the card is gone and the rest goes to the prompt. The paste claim at `input.rs:779-795` is confirmed for the non-Windows path.
- `crates/core/src/agents/claude/hooks.rs:92, 1812` ("Grok Build has no `args`"): the 1.0.70 docs say Grok reads `type`, `command`, `args`, `url`, `timeout` and `env` from a handler (`10-hooks.md:239`, V-doc), so a later build reads `args`. The mirror's own runner reads `inv.args` for the Windows shell path only (`command.rs:178`); I did not check whether the mirror reads a handler's `args` field. Marshell's one-string `command` is safe either way.

## Not found, and what I searched

- **Source for 1.0.70 and later**: the mirror stops at 2026-09-29. The 1.0.70 docs describe features not in it (a `notification_type` alias, OSC 7501, the "daemon route" pool). I could not check them in code.
- **Any event on allow or on Esc**: searched `HookEventName` uses and `dispatch_hook(` across `xai-grok-shell`; only the sites above.
- **A hook for the question card**: `notification_hook_for_update` (`hook_dispatch.rs:47-83`) lists DiffReview, AutoRecoveryExhausted and RetryState only; `permission_prompt` is also raised at `tool_calls.rs:2191`; nothing for questions.
- **What `FollowupMessage` fires next**: not traced past `ToolLoop::FollowupMessage`.
- **How a tab's hook process gets its environment on the daemon route**: not found in the mirror.
- **Grok on WSL, Linux or Windows behaviour measured**: nothing was run.
- Online docs (`docs.grok.com/build/features/hooks`) say nothing about `permission_prompt`, Windows, WSL or the daemon; the local 1.0.70 docs carry that detail.

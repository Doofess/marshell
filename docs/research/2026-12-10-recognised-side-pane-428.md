# #428: side-pane features for recognised harnesses — research

From the owner's claude.ai Project, 2026-12-10; copied into the repo on 2026-12-10 with names removed.

Date: 2026-12-10. Read-only research for the grilling of issue #428. No code was changed.

Code read on `current-directory-400` at `d6e611d` (the slice is built after #400 ships), and `main` at `85c3a77` where it matters. Third-party source was read at the commits listed under Sources.

Marks: **[V]** verified by reading the source or docs named; **[V-run]** verified by running something; **[I]** inferred, not verified. "Recognised harnesses" are the nine in `crates/core/src/agents/recognised.rs:85`: Qwen Code, Copilot CLI, Cursor CLI, opencode, Amp, Grok Build, Kimi Code CLI, Aider and Crush.

---

## Summary

1. **Bracketed paste is not proven safe for the recognised class, so the clipboard wins under the issue's rule.**
   - Grok Build on native Windows disproves it. Grok Build reads keys through crossterm. On Windows, crossterm reads console key events without VT input, so ConPTY strips the paste markers and every character arrives as a typed key. Grok Build's permission card picks an option on any digit from 1 to 9, at once (`interactions.rs:91`). Any text Marshell types that contains a digit, such as a comments file name, would pick an option. [V]
   - Amp and Cursor CLI are closed source, and their menus could not be read. [V that they could not be read]
   - Where the markers do arrive, every harness that could be read ignores a paste in its permission menu, with one narrow exception. Qwen Code takes a paste of digits only (for example `1`) as a number key (`useSelectionList.ts:330`). Copilot CLI, Crush, opencode, Kimi, Aider and Grok Build on Linux or WSL ignore a paste there or put it in a text box. [V]
   - Each of these proofs holds for one version. The harnesses ship weekly, and keeping the proofs fresh is the per-harness cost that ADR 0004 was written to avoid.
2. **Marshell can't tell a harness's input box from its menu by a harness-free signal.** Every harness checked turns bracketed paste on once and leaves it on, menus included, so the mode says nothing. [V for Qwen Code, Copilot CLI, OpenTUI and prompt_toolkit; I for the rest]
3. **This is reachable today on #400's branch.** For a tab launched as a recognised harness, "Ask *X* to review", Send comments, the pull request bar's requests and the CLI's `fill` already type into it. Their only guard is `busy()`, and that has no menu state for a recognised harness (`fill.rs:89-133`, `changes.rs:227-243`, `LiveApp.tsx:2633`). So the slice closes an existing gap as well as adding features. [V from code; not run]
4. **File watching works on Windows folders, but not on `\\wsl.localhost`.** Windows' change notification is not supported over WSL's 9P redirector, by a WSL maintainer's statement. [V, docs and issue] Marshell's `notify` 8.2.0 has two problems for this job. It uses a 16 KiB buffer, and it silently drops a watch when the kernel reports an overflow, which a build or `npm install` can cause. `notify` 9.0.0 turns an overflow into a rescan event. [V] For WSL folders the honest replacement is a poll.
5. **Rows 3 and 4 are already harness-free.** `attachment_ref` gives every non-supported harness a quoted absolute path, and `review_request` gives every harness without a review command a plain-language request (`detect.rs:1358-1388`). [V] One gap remains, and it affects every harness in a WSL tab: references are Windows paths, which a program inside the distro can't open. [I from code]

---

## Q1. Bracketed paste as the way to type into a recognised harness

### 1a. What Marshell does today

- Marshell wraps text in `ESC[200~ … ESC[201~` whenever the program asked for bracketed paste (`attachments.rs:79-91`, `session.rs:977`). It refuses control characters in what it types (`fill.rs:31-45`, `changes.rs:276-289`), so it never types Enter. [V]
- On Windows, ConPTY passes the program's `?2004h` through to Marshell, so `bracketed_paste()` turns true for Windows-native CLIs. This is shown by the S16 spike's live run (`docs/spikes/S16-multiline-paste.md:11`). [V-run, repo]
- ConPTY delivers the markers to the program only when the program has `ENABLE_VIRTUAL_TERMINAL_INPUT` on. Otherwise it drops them and types the text as keys (earlier report `2026-12-09-conpty-input-450.md`, (a); `InputStateMachineEngine.cpp:465-477`). [V]
- Marshell can't see the program's console input mode. It can't tell whether its markers will survive. [I: no API in ConPTY's output reports it]

### 1b. Does each harness's input layer get the markers on Windows?

| Runtime or library | Windows console input mode | Markers arrive? | Source |
| --- | --- | --- | --- |
| Node (Qwen Code, Copilot CLI and the Ink apps) | `setRawMode(true)` → `UV_TTY_MODE_RAW_VT`, which sets VT input | yes | Node `src/tty_wrap.cc` on v22.x (lines 115-131), v24.x and main; libuv `src/win/tty.c:388-389` [V]. Node before v22 not checked. |
| Bun (Amp, and opencode's OpenTUI) | `setRawMode` → `UV_TTY_MODE_RAW_VT` on Windows | yes | `ProcessBindingTTYWrap.cpp:173-177` ("Some input sequences, such as bracketed paste, only arrive with ENABLE_VIRTUAL_TERMINAL_INPUT") [V] |
| Bubble Tea v2 / ultraviolet (Crush) | sets VT input | yes | `ultraviolet/terminal_windows.go:31` [V] |
| prompt_toolkit ≥ 3.0.49 (Aider, Kimi pins 3.0.52) | VT input reader when available; turns on `?2004h` on Windows 10+ | yes | `input/win32.py:82-86, 888-905`; `output/windows10.py:68-86`; CHANGELOG 3.0.49 [V] |
| crossterm (Grok Build, and Codex) | console key events, no VT input. `EnableBracketedPaste` writes `?2004h` but `Event::Paste` never occurs on Windows | **no: the text arrives as typed keys** | `crossterm/src/event/commands.rs:149-160`; no `Paste` in the Windows event source [V]. The same finding for Codex is in `docs/spikes/S16-multiline-paste.md:30` [V-run, repo] |
| Textual | not used by any recognised harness | — | — |

### 1c. What a permission menu does with a paste that arrives as a paste

| Harness (version read) | Bracketed paste on? | Paste in a permission or selection menu | Verdict |
| --- | --- | --- | --- |
| **Qwen Code** (main `27aa2efa`, 0.29.8) | yes, once, at the app's mount (`useBracketedPaste.ts:9-35`, `AppContainer.tsx:4094`) | A paste is one key `{name:'', paste:true, sequence:text}` (`KeypressContext.tsx:1399-1415`). The tool confirmation ignores it (`ToolConfirmationMessage.tsx:176-193` checks only Escape, Ctrl+C and `o`). The selection list treats `sequence` as a number when it matches `/^[0-9]$/`, so **a paste of one digit selects** (`useSelectionList.ts:330, 361-400`). AskUserQuestion takes `/^[1-9]\d*$/` (`AskUserQuestionDialog.tsx:366-385`). | Safe for any text that isn't digits only. Marshell never types digits-only text. [V] |
| **Copilot CLI** (1.0.124, the npm SEA's `cli-main.js`) | yes (`BPASTE_ON`) | Its own input layer sends a paste to the same handlers as keys, but with `code:""` (`wSr`, `CSr`). Its menus match on `code`, for example `/^[1-9]$/.test(x.code)` and `code==="return"`, so a paste never matches. It also turns a burst of typed keys into a "synthetic" paste. | Safe [V, minified source] |
| **Crush** (main `d96b60b`, Bubble Tea v2.2.0) | yes | "An open dialog is modal: it takes … pastes" (`internal/ui/model/ui.go:1044-1071`). The permissions dialog handles only `KeyPressMsg` (`dialog/permissions.go:255`), so a `PasteMsg` does nothing. | Safe [V] |
| **opencode** (main `f3b39b92`, TUI on OpenTUI) | yes, always (`opentui/packages/native/src/terminal.zig:729-730`) | Permission options are keymap bindings (`routes/session/permission.tsx:440-496`). The keymap listens only to `keypress` (`opentui/packages/keymap/src/opentui.ts:77`), and paste is its own event (`KeyHandler.ts:123`). | Safe [V]. The V1 Go TUI (`opencode-ai` 1.x) was not read. |
| **Grok Build** (public mirror `2bdd1d6`, 2026-09-29; crossterm 0.28) | yes | Linux, macOS and WSL: `Event::Paste` in the permission card goes only to the follow-up or pattern text box, and is otherwise ignored (`app/agent_view/input.rs:779-795`). **Windows: there is no `Event::Paste`.** Keys are coalesced into a paste only for a multi-line run or a path-shaped drop (`app/event_loop.rs:3507-3530, 3686-3694`). Otherwise each character is a key, and digits `1`-`9` select at once (`app/agent_view/interactions.rs:91-98`). | **Unsafe on native Windows** [V]. Safe in WSL [I: wsl.exe has VT input on, per the 2026-12-09 ConPTY report]. |
| **Kimi Code CLI** (main `9ab1286`, 1.52.0) | yes, through prompt_toolkit | Approval keys are `1`-`4`, arrows and Enter (`visualize/_interactive.py:429`). A paste is inserted into the buffer (`ui/shell/prompt.py:1483-1485, 1907-1909`) and answers nothing. | Safe [V] |
| **Aider** (main `5dc9490`, 0.86.3.dev) | yes, through prompt_toolkit | A confirm question is a one-line `prompt_session.prompt()`. A paste becomes its text. Only Enter submits it, and a long sentence is no valid answer: `any(valid.startswith(res) …)` (`aider/io.py:892-893`). | Can't answer by itself. But the text is lost into the answer line, and a later Enter re-asks. [V] |
| **Amp** (0.0.1796889643, Bun-compiled binary) | likely: the binary holds `enableBracketedPaste`, `handlePasteEvent` and `?2004h` | not readable (bytecode or minified, closed source) | **Unproven** |
| **Cursor CLI** | unknown | closed source; its download host is blocked from this container; and since 2026-11-30 `agent` may be the Grok binary (repo note `2026-12-07-recognised-official-install.md`, finding 3) | **Unproven**. If it is the Grok binary, it is unsafe on Windows as above [I]. |

The libraries on their own:
- **Ink 7/8** (`011b1d1`) parses bracketed paste. When no component uses `usePaste`, the whole paste goes to `useInput` as one `input` string (`App.tsx:348-355`). A menu that compares `input === 'y'` or `/^[1-9]$/` then reacts only to a one-character paste. [V] Older Ink was not checked.
- **Bubble Tea v1** was not read. Crush is on v2.
- **Ratatui** has no input of its own. crossterm decides, as above.

### 1d. What happens to text pasted while a menu shows

Even where it can't answer, a paste typed while a menu shows is lost or misplaced.
- Crush, opencode and Grok Build (in the options) drop it.
- Aider puts it in the answer line.
- Kimi keeps it in the buffer.

[V, the rows above] So the person may believe the request was sent when it was not. The clipboard has no such failure, because the person pastes when they can see the input box.

### 1e. Can Marshell tell the input box from a menu?

- **The 2004 mode: no.** Qwen Code, Copilot CLI and OpenTUI turn it on once for the whole run. prompt_toolkit turns it on for every `prompt()`, and Aider's confirm question is a `prompt()`. [V]
- **Cursor visibility, quiet output and the window title: no.**
  - Ink apps draw their own cursor.
  - A menu is quiet too, and `FILL_QUIET` (`fill.rs:24`) can't tell them apart.
  - Qwen Code's title is the folder name only (`ui/utils/windowTitle.ts:31`).
  - [V for Qwen Code; I for the rest]
- **Screen text ("Allow", "1. Yes", "(y/n)"):** possible, but it needs per-harness phrases that change with each release. That is harness-specific and contradicts the seam. [I] Not recommended.
- **Supported-harness signals** (hooks, the status line, `agent_prompt_showing`): not available for recognised harnesses by ADR 0004. One aside: Grok Build runs Claude Code's hooks (`hook.rs:165`), so it could report live state. That would be a supported-harness feature, not a harness-free one.

### 1f. Cost and limits of each route

- **Bracketed paste**
  - Costs: one proof per harness per version, and an unsafe case on Windows (Grok Build) that Marshell can't detect.
  - Can't know: whether a menu shows, or whether the markers survive ConPTY.
- **Clipboard** (copy, then an announcement such as "Copied. Paste it into Qwen Code with Ctrl+V")
  - Costs: it replaces whatever the person had copied, and the person needs one keystroke.
  - Can't know: nothing it needs to.
  - There is prior art: the pull request bar's `copy` form already returns text with `AskForm::Copy`, and the app copies it and announces it (`github.rs:1019-1053`, `ChangesPanel.tsx:561`). After #421, Ctrl+V is the terminal's Paste, so the hint is one key.

**Answer to question 1:** under the issue's rule ("bracketed paste only if research proves a permission menu can't take pasted text as an answer"), the proof fails for Grok Build on Windows, and can't be made for Amp or Cursor CLI. So recognised harnesses take the clipboard.

---

## Q2. File watching on the tab's checkout, to replace file-written hook events

### 2a. What auto-open needs

Auto-open opens only **HTML files** (`.html` or `.htm`) that the agent wrote, and only while the `open_agent_html` setting is on (`auto_open.rs:93-148`). [V] So the watcher's job is small: report HTML files created or changed under the tab's checkout while the recognised harness is in front, then run the same checks `marshell open` runs (`auto_open.rs:156-170`).

### 2b. Windows folders (NTFS, including a WSL tab's `/mnt/c/...`)

- **Mechanism.** One recursive `ReadDirectoryChangesW` handle per checkout root. The kernel keeps nothing per file. The cost is the event stream that Marshell's own process filters. A build or `npm install` produces tens of thousands of events. [V for the mechanism (notify's backend; VS Code's watcher wiki lists RDCW for Windows); I for the counts]
- **Marshell's `notify` is 8.2.0** (`Cargo.lock`). Its Windows backend has these limits:
  - The buffer is 16 KiB (`windows.rs:40`).
  - `_bytes_written` is never read, so an overflow that completes with 0 bytes is not seen as one.
  - `ERROR_NOTIFY_ENUM_DIR` falls into the "unknown error … unwatch" branch, so **the watch stops silently** (`windows.rs:330-366`). [V]
  - `notify` 9.0.0 (`ef32cf1`) has a 64 KiB buffer and turns both cases into `Flag::Rescan` (`windows.rs:50, 724-727, 964`). [V]
  - Moving to 9 is a version bump that SCOPE.md says needs the owner's word. Writing a small RDCW loop of Marshell's own is the other choice.
- **Ignoring `.git`, `node_modules` and build output.**
  - RDCW can't exclude subtrees, so every event is filtered in Marshell. [V, the API has only a subtree flag]
  - Filter in this order, cheapest first:
    1. The extension is `.html` or `.htm` (a string check).
    2. The path is not under `.git`.
    3. `ignores.rs` says the path is not ignored. It reads git's own rules without running git, and caches the matchers.
  - Because only HTML paths reach step 3, the ignore check runs a few times per build, not thousands. [I]
- **WSL tab on `/mnt/c`.** A WSL 2 harness writes through the 9P mount that the Windows host serves, so the write happens on NTFS and RDCW sees it. A WSL 1 harness writes NTFS directly through DrvFs. [I: not run. A live check with one `echo > x.html` from each would confirm.]
- **A mapped or network drive.** VS Code's wiki says these "are not guaranteed to produce file events". [V] Combined with #451's mapped-drive guard, a watcher there should not be started at all.

### 2c. WSL folders reached through `\\wsl.localhost` (ext4 inside the distro)

- **Change notification does not work over the 9P redirector.** Microsoft/WSL issue #4581 (2019): "FindFirstChangeNotification doesn't work" on `\\wsl$`, and .NET's `FileSystemWatcher` "never returns any changes". A WSL collaborator answered that Windows supports change notifications over SMB3, "but not WSL's 9p". The issue was closed for inactivity, not fixed. [V] The issue names WSL 2 era builds. WSL 1's `\\wsl$` uses the same 9P server and redirector (2026-12-10 WSL mechanisms note), so it is the same. [I]
- I found nothing newer that says this changed. [I: searched, not run] A live check on the owner's PC settles it in a minute: watch `\\wsl.localhost\<distro>\tmp\w` and `touch` a file inside.
- **The replacements, best first:**
  1. **A poll inside the distro, while the harness runs.** For example, every 2 s: `wsl.exe -d <distro> --exec find <checkout> \( -name .git -o -name node_modules \) -prune -o \( -name '*.html' -o -name '*.htm' \) -newer <stamp> -print`. Then apply the ignore rules on the Windows side to the few paths it returns.
     - A walk on native ext4 is fast. Each run pays for starting `wsl.exe`.
     - [I: timings not measured. Measure a 100k-file repo before choosing the interval.]
     - It runs no program the repository controls. Running git in the repo would, through `core.fsmonitor` (spike S15).
  2. **A long-lived `inotifywait` in the distro.** It needs `inotify-tools`, which is not in a default Ubuntu install. [I] Marshell won't install anything in a distro.
  3. **Diff the Changes check's file list between polls.** It reuses `gitbox`, which is safe by S15's design. But it misses HTML files in ignored folders, and it runs Windows git over 9P, which the cache already backs off to 10 s when slow (`changes/cache.rs:23-27`). [V for the backoff]
- **Cost.** One process start per interval per WSL tab running a recognised harness, and up to one interval of delay before a page opens. [I]

### 2d. Telling the harness's writes from the person's and a build's

- **There is no harness-free attribution.**
  - `ReadDirectoryChangesW` and inotify report no process. [V, API shape]
  - The Windows routes that can (ETW file I/O, a minifilter) need administrator rights. Linux's `fanotify` needs `CAP_SYS_ADMIN`. [I]
- **What narrows it:**
  - Only while the recognised harness is the tab's harness (the foreground watcher, already shared).
  - Only under the tab's checkout.
  - Only HTML files.
  - Not ignored by git, which drops most build output.
  - Not a file Marshell's own editor just saved (the save route knows the path).
  - Each path opens at most once per harness run.
- **What it can't know:** an HTML file the person saves from another editor while the harness runs will open too, and so will a non-ignored file a build writes. If the open is an unfocused side-pane tab, as `marshell open` makes it, that cost is small. [I: check `opens::push` with the focus flag Marshell passes]

---

## Q3. The remaining rows

- **File reference syntax.**
  - Already harness-free: `attachment_ref`'s fallback arm is `"<absolute path>"` (`detect.rs:1358-1366`). `dropped_path_ref` adds shell quoting only when the name holds `$`, `` ` `` or `!` (`detect.rs:1411-1421`). [V]
  - Nothing to research for Windows tabs.
  - **The gap: WSL tabs**, for every harness. An attachment lives under Marshell's Windows home, and a dropped file is a Windows path, but a program in the distro needs `/mnt/c/...` or the share's Linux path. `wsl::to_linux` already converts both (`wsl.rs:236-255`). It assumes the default `/mnt` automount root. [I from code: not run in a WSL tab. A live check with one region Add in a WSL tab settles it.]
- **"Ask to review".**
  - Already harness-free: `review_command` is `None` for anything but Claude Code and Codex, so `review_request` types a plain-language request (`detect.rs:1370-1388`). The menu row says so: "no review command, so it types a request" (`review.ts:13-17`). [V]
  - Copilot CLI's bundle holds a `/review` string. [V as a string only] The design's plain-language request stays correct for it, and it avoids a per-harness table.
  - What remains is delivery: typed today, copied under this design (Q1).
- **Comments.** `comments_delivery` gives recognised harnesses the file form, a line that points at a comments file (`detect.rs:1404-1410`). That line contains digits (`comments-<ms>.md`), which is exactly what Grok Build on Windows would take as an option. [V] Under the clipboard route, copy the line or the comments themselves.

---

## Recommended design, per row

The seam: `fn delivery(class) -> Delivery { Type, Copy }`, `fn written_files(class, tab) -> Source { Hooks, Watch }`, `fn reference(...)` and `fn review_text(...)`, picked by the class from the harness table. Features ask the seam and never the harness id.

| Row | Supported (unchanged) | Recognised |
| --- | --- | --- |
| Safe to type | hook live state and the status line, then type | **Copy**. The route answers with the text, as the PR bar's `copy` form does, and types nothing. The app copies it and announces "Copied. Paste it into {name} with Ctrl+V". Drop onto the terminal and a region's Add are the person's own gesture, like a paste, so they stay typed. That is their behaviour today, with no busy check even for supported harnesses (`attachments.rs:108-146, 162-205`). Keep it, and ask the owner (decision 3). |
| Files written (auto-open) | hook events | **Watch**: RDCW on Windows folders, through `notify` 9 or Marshell's own loop. A 2 s `find -newer` poll inside the distro for `\\wsl.localhost` folders. Only HTML, not ignored, under the checkout, while the harness is in front, once per path per run. |
| File reference | per harness | quoted absolute path (as today), converted to the distro's path in a WSL tab (for every harness) |
| Ask to review | the harness's command | plain-language request (as today), delivered by the Safe-to-type row |
| Which harness | foreground watcher | the same |

## Build order

1. **Core: the seam, with Copy for recognised harnesses.** Review, comments, the PR bar and the tasks fix request answer `copy` for a recognised harness, and `fill` refuses with "not_ready" or a new reason. This closes the gap that is live today, so it goes first. It is Rust only.
2. **Side pane: the app side of Copy.** Copy and announce for each of the four, using the PR bar's `copyOut`. Mark the menu rows "copies a request". This is TypeScript, blocked by 1.
3. **Side pane: WSL path conversion for references.** Attachments, drops and the comments line, for every harness in a WSL tab. Rust. It is independent of 1 and 2, and it fixes supported harnesses too, so it may deserve its own fix branch.
4. **Core: the watcher for Windows folders.** It needs the `notify` 9 decision first. Rust.
5. **Core: the WSL poll.** Rust, after a live check confirms that RDCW on `\\wsl.localhost` gets nothing.

Live checks the slice needs:
- RDCW on `\\wsl.localhost` (expected to get nothing).
- RDCW on `/mnt/c` writes from a WSL 2 and a WSL 1 distro.
- `find -newer` timing on a large WSL repo.
- One Copy round trip with Ctrl+V into Qwen Code on Windows.

---

## Questions for the owner, each with a recommended answer

1. **Recognised harnesses use the clipboard, not bracketed paste?** Recommended: **yes**, for all nine. Grok Build on Windows disproves the paste rule, Amp and Cursor can't be proven, and each proof dies with the next release.
2. **Keep a per-harness "proven paste" list for the safe ones (Copilot CLI, Crush, opencode, Kimi)?** Recommended: **no**. It is the per-harness upkeep ADR 0004 removed, for one keystroke saved.
3. **Drop onto the terminal and a region's Add: typed or copied for a recognised harness?** Recommended: **typed, as today**. The person aims them at the terminal, as with a paste. (On Grok Build for Windows, a dropped path with a digit can still pick an option while its card shows, the same as the person's own paste would.)
4. **The CLI's `fill` (`marshell` typing into a recognised harness): refuse, or type?** Recommended: **refuse with a reason that says Marshell can't tell when it is safe**. `fill` has no person to paste.
5. **Copy overwrites the person's clipboard. Accept that?** Recommended: **yes, and say so in the announcement**. Restoring the old contents would race the person's own paste.
6. **Move `notify` to 9.0.0 (a version bump), or write Marshell's own RDCW loop?** Recommended: **notify 9**. It fixes the silent watch loss on overflow that 8.2.0 has, and the config watcher and history import that use it gain the same fix.
7. **WSL folders: poll with `find -newer` every 2 s while the harness runs?** Recommended: **yes, once a live check shows that RDCW on the share gets nothing and the poll is cheap on a large repo**. Never run git in the repository for this (S15).
8. **Which writes open: HTML anywhere under the checkout, not git-ignored, while the harness is in front, once per path per run?** Recommended: **yes**. Accept that the person's own HTML saves from another editor may open too.
9. **Plain terminals stay as they are?** Recommended: **yes** (the issue's open question 1).
10. **A supported harness without hooks keeps its supported route?** Recommended: **yes, for now** (the issue's open question 2). Note that its typed route has the same blind spot as a recognised one, and revisit it after this slice.
11. **Convert reference paths for WSL tabs for every harness, as its own fix ahead of the slice?** Recommended: **yes, a `fix-` branch**, since supported harnesses in WSL have the same gap (after a live check confirms it).

---

## Sources

Marshell (Doofess/marshell, `current-directory-400` at `d6e611d`): `crates/core/src/server/{fill,changes,attachments,auto_open,hook,github}.rs`, `crates/core/src/profiles/detect.rs`, `crates/core/src/agents/recognised.rs`, `crates/core/src/wsl.rs`, `crates/core/src/changes/cache.rs`, `src/features/changes/review.ts`, `src/features/sessions/LiveApp.tsx`, `docs/spikes/S16-multiline-paste.md`, `docs/research/2026-12-07-recognised-official-install.md`, `docs/adr/0004-…`, issue #428.

Earlier project notes: `2026-12-09-conpty-input-450.md`, `2026-12-09-safe-typing-at-shell-prompts.md`, `2026-12-10-wsl-foreground-mechanisms.md`.

Third-party source (shallow clones, 2026-12-10):
- Qwen Code, github.com/QwenLM/qwen-code `27aa2efa`: `packages/cli/src/ui/hooks/{useBracketedPaste,useSelectionList}.ts`, `ui/contexts/KeypressContext.tsx`, `ui/components/messages/{ToolConfirmationMessage,AskUserQuestionDialog}.tsx`
- Copilot CLI, npm `@github/copilot-linux-x64` 1.0.124, `cli-main.js` from the SEA blob
- Amp, npm `@ampcode/cli-linux-x64` 0.0.1796889643-g032e2f, strings only
- Crush, github.com/charmbracelet/crush `d96b60b`: `internal/ui/model/ui.go`, `internal/ui/dialog/permissions.go`
- ultraviolet, github.com/charmbracelet/ultraviolet `39a2990`: `terminal_windows.go`
- opencode, github.com/sst/opencode `f3b39b92`: `packages/tui/src/routes/session/permission.tsx`
- OpenTUI, github.com/sst/opentui `5cbcc05`: `packages/core/src/lib/KeyHandler.ts`, `packages/keymap/src/opentui.ts`, `packages/native/src/terminal.zig`
- Grok Build, github.com/xai-org/grok-build `2bdd1d6`: `crates/codegen/xai-grok-pager/src/app/{event_loop.rs,agent_view/input.rs,agent_view/interactions.rs}`
- Kimi Code CLI, github.com/MoonshotAI/kimi-cli `9ab1286`: `src/kimi_cli/ui/shell/{prompt.py,visualize/_interactive.py}`
- Aider, github.com/Aider-AI/aider `5dc9490`: `aider/io.py`
- prompt_toolkit, github.com/prompt-toolkit/python-prompt-toolkit `6c7fbc1`: `input/win32.py`, `output/windows10.py`, `key_binding/bindings/basic.py`, `CHANGELOG`
- Ink, github.com/vadimdemedes/ink `011b1d1`: `src/components/App.tsx`, `src/input-parser.ts`
- crossterm, github.com/crossterm-rs/crossterm `9fa74e3`: `src/event/commands.rs`, `src/terminal/sys/windows.rs`
- libuv, github.com/libuv/libuv `26f0ed0`: `src/win/tty.c`
- Node: `src/tty_wrap.cc` on v22.x, v24.x and main (raw.githubusercontent.com/nodejs/node)
- Bun: `src/jsc/bindings/ProcessBindingTTYWrap.cpp` (raw.githubusercontent.com/oven-sh/bun, main)
- notify: tag `notify-8.2.0` and main `ef32cf1`, `notify/src/windows.rs`

Web:
- [Unable to watch directory changes via \\wsl$ redirector, microsoft/WSL #4581](https://github.lhy31512.workers.dev/microsoft/WSL/issues/4581)
- [VS Code wiki: File Watcher Issues](https://www.github.com/microsoft/vscode/wiki/File-Watcher-Issues)
- [WSL adds inotify & filesystem change notification support (2016)](https://devblogs.microsoft.com/commandline/wsl-adds-inotify-filesystem-change-notification-support/)

Not reached: Cursor CLI's package (cursor.com is blocked from this container), and Amp's readable source.

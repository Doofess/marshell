# Starting Antigravity CLI so that it asks, for one session

- Date: 2026-12-26.
- Question (#682, #685 "Manual mode"): how can Marshell start `agy` 1.6.4 so that it asks before edits and commands, for that session alone, without writing its saved settings?
- This PC: `agy --version` prints `1.6.4`. `agy` was not otherwise run for this note, so nothing below is a live test of the command.

## Answer

A way is documented. Pass the settings.json key `agentMode` through `--settings`:

```
agy --settings '{"agentMode":"","toolPermission":"request-review"}'
```

`agentMode` picks the starting mode (`""` is the default mode, shown as "request review"). `toolPermission` is added so that a saved `always-proceed` or `proceed-in-sandbox` does not take the asking away. `--settings` is documented as never saved. **Not verified: that 1.6.4 applies `agentMode` from `--settings` at startup.** A live check has to show it before Marshell promises it.

The stronger fallback is `{"agentMode":"","toolPermission":"strict"}`: `strict` is documented to win over `auto` and `accept-edits`. It asks more than a person may expect.

## 1. Which key, and does `--settings` take it

**Documented**, [CLI reference](https://antigravity.google/docs/cli/reference/), [settings](https://antigravity.google/docs/settings/), [execution modes](https://antigravity.google/docs/cli/modes/):

| Key | Values | Default |
|---|---|---|
| `agentMode` | `""`, `"accept-edits"`, `"auto"`, `"plan"`; the settings page also writes `default` | `"auto"` where available, else `""` |
| `toolPermission` | `"request-review"`, `"proceed-in-sandbox"`, `"always-proceed"`, `"strict"` | `"request-review"` |

- `--settings`: "Override `settings.json` keys for this session only (never saved to disk)", inline JSON starting with `{` or a file path (reference). So both keys are accepted as far as the docs go. No page names `agentMode` under `--settings` in an example.
- `""` is what `/config` saves for the default mode (changelog 1.5.7). Use `""` first, `"default"` only if `""` does not work.
- `toolPermission: "strict"` "also now takes precedence over Auto and accept-edits modes, so file edits still ask for approval under `strict`" (changelog 1.5.7). The [permissions page](https://antigravity.google/docs/permissions/) says `strict` and `always-proceed` override `auto`.
- `permissions.ask` rules also win over every mode (execution modes page). Not recommended here: how a `permissions` object under `--settings` combines with the person's own allow and deny rules was **not found**.

**Read from the program** (strings in `agy.exe` 1.6.4): the field is tagged `json:"agentMode"` without `omitempty`, and there is an error `--settings must be a JSON object of settings.json keys`. Neither shows how the overlay is merged.

**What default mode asks about (this PC, 1.6.4)**, from the scratch home's `cli.log` of #675's run: after Shift+Tab to the default mode it asked for a shell command (`Bash`), two edits in the project (`Edit`) and a read outside it (`ReadFile`). The permissions page's table says reads and writes inside the project are allowed, which this log contradicts for edits. The 2026-10-26 hooks note saw the same as the log for 1.4.x.

Not covered by either key: the person's saved `allow` rules still run without asking.

## 2. What decides the starting mode when nothing is passed

**Documented:** a changed default. [Changelog](https://github.com/google-antigravity/antigravity-cli/blob/main/CHANGELOG.md):

- 1.3.5: Auto mode added (Linux and macOS).
- 1.4.4: Auto on Windows 11 24H2 and later for personal accounts, opt-in; "`Agent` remains the default".
- 1.5.7: "Changed the default `Agent Mode` from Default to Auto: sessions with no saved mode [...] now start in Auto wherever Auto mode is available and in Default elsewhere; to keep the previous behavior, choose Default for `Agent Mode` in `/config`, which saves `"agentMode": ""`."
- 1.6.2: the `/config` option `default` now reads `request review`.

So a home that has been set up for a while starts in auto too, unless it holds a saved `agentMode`. Auto is not offered to business and enterprise accounts, or without the terminal sandbox (reference, execution modes).

**This PC** (scratch home `C:\lc-675`, 1.6.4):

- `settings.json` holds only `statusLine` and `trustedWorkspaces`: no `agentMode`, no `toolPermission`.
- `cli.log`: `CLI settings initialized: permissions=<nil>, toolPermission=request-review`, then 1.8 s later `admin_controls_manager.go:157] SetCycleMode called: auto`.
- The same `settings.json` still has no `agentMode` after the Shift+Tab presses of that run, so Shift+Tab does not save a last mode (**inferred** from this and from the docs, which name `/config` as what writes).

**First-run questions:** they saved no mode in this home (`onboarding.json` holds three completion flags). That they play no part is **inferred**.
**Workspace trust:** saved as `trustedWorkspaces`; no source ties it to the mode (searched the changelog and the three pages above).
**Managed setting:** 1.5.32 added an MDM `admin_settings.json` with `agentControls`, and Enterprise cloud controls exist. No source gives a managed setting that turns auto on; organization accounts do not get it.

## 3. `--conversation`, and what wins

- **A local conversation's saved mode: not found.** Searched the changelog for resume, `--conversation` and `--continue` together with mode and permission, the reference and execution modes pages, the repository's issues, and the scratch conversation databases (no mode field readable as text).
- **Documented, `--remote-agent` only:** "`--mode` overrides a resumed conversation's saved mode" (changelog 1.5.14). So remote conversations do keep one, and the flag wins over it.
- **Documented, `agy acp` only:** 1.5.4 fixed sessions dropping back to the default mode on resume.
- **This PC:** a `/resume` inside a running process logged no `SetCycleMode`, so the process kept its mode. This says nothing about `--conversation` at start.
- **Flag against saved setting, documented:** `--mode` overrides `agentMode` (reference).
- **Flag against `--settings`, not found.** Changelog 1.6.2 fixed `--model` being replaced by the `--settings` file's model after a later settings change, so there the flag is meant to win. That `--mode` behaves alike is **inferred**. Manual passes no `--mode`. A `--mode` or `--dangerously-skip-permissions` in the person's own extra arguments would be expected to win.
- `strict` wins over `--mode auto` and `accept-edits` (documented, above), whatever a conversation holds.

## 4. Is there a way

Yes by the documentation, unproven by a run. No flag names the asking mode: `--mode` takes `accept-edits`, `auto` and `plan` (`agy --help`, this PC).

## The live check

In a scratch home with no saved `agentMode`, Git Bash or PowerShell 7:

```
agy --settings '{"agentMode":"","toolPermission":"request-review"}'
```

Windows PowerShell 5.1 strips the inner quotes; a file path avoids quoting: `agy --settings C:\path\manual.json`, the file holding the same object (a UTF-8 BOM is accepted since 1.5.8).

Pass when all of these hold:

1. The status line has no `cycle_mode` (the default mode, per the #675 recordings) and no "Auto mode" banner shows.
2. A shell command and a file edit in the project each prompt.
3. `settings.json` is unchanged afterwards. Also after changing another setting in `/config` during the session, which writes the file.
4. `--conversation <id>` of a conversation last left in auto, with the same `--settings`, still prompts.

If 1 fails, repeat with `"agentMode":"default"`, then with `"toolPermission":"strict"`.

## Changes to earlier notes

- `2026-12-26-codex-antigravity-hook-events.md`, "Seen on the way", item 3: the cause of the auto start is the default changed in 1.5.7, not the scratch home.
- `2026-10-26-antigravity-hooks.md` describes default mode as what a start without `--mode` gives. That held for 1.4.x and no longer holds from 1.5.7.

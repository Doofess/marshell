# #439: why the Store PowerShell tests time out, ranked causes and how to tell them apart

From the owner's claude.ai Project, 2026-12-09; copied into the repo on 2026-12-10 with names removed.

Research note, 2026-12-09. Read only: nothing was run on the dev PC. "Verified" means checked in the repo, in Microsoft's source or in Microsoft's docs (linked). "Inferred" means reasoned, not observed.

## Summary

The most likely cause is in the test, not in the product, and not in Store PowerShell.

- `crates/host/tests/core_killed.rs` never answers ConPTY's cursor query (`ESC[6n`).
- The sibling test `crates/host/tests/elevated.rs` does answer it ("answers ESC[6n the way `Session` does", lines 40-70).
- Whether an unanswered query blocks depends on which ConPTY the helper loads:
  - The bundled OpenConsole 1.25 (the post-1.22 ConPTY rewrite) waits at most 1 s and then goes on.
  - An older ConPTY (Terminal 1.21 and earlier, and an inbox conhost of that generation) blocks console startup until the reply arrives. With no reply, it blocks forever, and the shell never prints anything.
- The helper loads `conpty.dll` only if Windows finds it by name, which in practice means beside `target\debug\marshell-host.exe`. That file gets there only when a build of `marshell-app` runs its `build.rs` and tauri-build copies the fetched resources. So the same code can pass in one target folder and time out in another: a new worktree, a `cargo clean`, a worktree without `pnpm fetch:conpty`, or `cargo test -p marshell-host`, which never builds `marshell-app`.

One run with the diagnostic in step 1 below settles it in under a minute.

If this is the cause, the product is fine (the core's `Session` answers the query, see `crates/core/src/pty/dsr.rs`), and the fix is in the test: answer `ESC[6n` with `DSR_REPLY` in `watch_for_kid`, as `play_core` in `elevated.rs` already does. That is not a loosening: it makes the test do what the core does.

## Evidence for the top cause

1. **The test never writes to the pty** (verified, `core_killed.rs`). `watch_for_kid` only reads. `pty.writer` is never used.
2. **portable-pty 0.9.0 always sets `PSEUDOCONSOLE_INHERIT_CURSOR`** (verified, `portable-pty-0.9.0/src/win/psuedocon.rs` line 87, together with `RESIZE_QUIRK` and `WIN32_INPUT_MODE`). With that flag, ConPTY sends `ESC[6n` and expects a reply on its input pipe. [Microsoft's pseudoconsole page](https://learn.microsoft.com/en-us/windows/console/creating-a-pseudoconsole-session) warns that leaving the "cursor inheritance query" unanswered "may result in another deadlock condition".
3. **Old ConPTY blocks with no timeout** (verified, [microsoft/terminal `release-1.21` `src/host/VtIo.cpp`](https://github.com/microsoft/terminal/blob/release-1.21/src/host/VtIo.cpp), lines 244-250). It calls `RequestCursor()` and then runs `while (_lookingForCursorPosition && _pVtInputThread->DoReadInput()) {}` before startup goes on. With no reply, the console never finishes starting, so the client (pwsh) produces no output. The repo's own `dsr.rs` header records the same behaviour: ConPTY "holds back all output until it gets an answer".
4. **New ConPTY waits at most 1 s** (verified, [microsoft/terminal `main` `src/host/VtIo.cpp`](https://github.com/microsoft/terminal/blob/main/src/host/VtIo.cpp), lines 191-224). It sends `ESC[6n`, then DA1, and calls `_pVtInputThread->WaitUntilDA1(1000)`, commented "The PTY host may not be a terminal and may never respond ... It's better to not wait for a response." So with OpenConsole 1.25.260930003 (the version `scripts/fetch-conpty.mjs` pins), the test passes about 1 s late.
5. **Which ConPTY the helper gets** (verified, `psuedocon.rs` `load_conpty`): `ConPtyFuncs::open(Path::new("conpty.dll"))`, falling back to kernel32's inbox ConPTY. A bare DLL name is found by the [standard DLL search order](https://learn.microsoft.com/en-us/windows/win32/dlls/dynamic-link-library-search-order): the exe's folder first, then the system folders, the current folder and PATH. `src-tauri/build.rs` says tauri-build copies the fetched `conpty.dll` and `OpenConsole.exe` "next to the built exe", which is `target\debug\`, the folder `marshell-host.exe` also lands in. Its comment, and the warning it prints when they are missing, are in the repo. That the copy happens on every app build and lands in the same folder is inferred from that comment, not checked in tauri-build's source.
6. **The test was written against the bundled OpenConsole** (verified). The header of `core_killed.rs` says "a packaged program started in a ConPTY from the bundled OpenConsole" (live check 2026-11-01).
7. **`marshell-host` does not depend on `marshell-app`** (verified, `crates/host/Cargo.toml`), so `cargo test -p marshell-host` in a fresh target never runs the copy step.

Still open (inferred): whether the dev PC's inbox conhost is pre-rewrite. If it is post-rewrite, missing `conpty.dll` would not block either, and the cause is further down this list. Step 1 shows which ConPTY ran.

## Ranked causes, each with the step that tells it apart

All the steps assume one small diagnostic change to the test, made on a scratch branch and never committed: when `recv_timeout` fails, print what the reader saw. Make `watch_for_kid` keep `seen` in an `Arc<Mutex<String>>` and print it escaped (`{:?}`). Almost every cause below leaves a different fingerprint in `seen`.

### 1. The unanswered `ESC[6n` on a pre-rewrite ConPTY (most likely)

- **Fingerprint:** `seen` holds `"\u{1b}[6n"` and nothing else: no `ESC[c`, no `ESC[?9001h`, no pwsh output.
- **Tell it apart:**
  - `dir target\debug\conpty.dll, target\debug\OpenConsole.exe` in the failing checkout, and in the checkout where it passed earlier today if that was a different one.
  - While the test hangs, look at the helper's child: `Get-CimInstance Win32_Process -Filter "ParentProcessId=<marshell-host pid>" | select Name,ProcessId`. `OpenConsole.exe` means the bundled ConPTY, `conhost.exe` means the inbox one. In the same window, `(Get-Process -Id <host pid>).Modules | ? ModuleName -like 'conpty*' | select FileName` shows which `conpty.dll`, if any, was loaded.
  - The test: copy `src-tauri\resources\conpty\x64\conpty.dll` and `OpenConsole.exe` into `target\debug\` (or run `cargo build -p marshell-app` with the files fetched) and run again. A pass confirms the cause.
  - The fix check: answer the query in `watch_for_kid`. It should pass with and without `conpty.dll` beside the helper.
- **Product impact:** none expected. The core's `Session` answers the query (`dsr.rs`). An installed Marshell ships `conpty.dll` beside the exe (`tauri.windows.conf.json`).

### 2. The inner `pwsh` fails or resolves to something else (medium)

The outer command runs a bare `pwsh`, found through the PATH inherited from `cargo test`. That may be the WindowsApps alias again, an MSI or winget PowerShell in `Program Files`, or nothing.

- **Fingerprint:** `seen` holds a PowerShell error, for example "The term 'pwsh' is not recognized" or "The file cannot be accessed by the system", or the outer prompt text with no `KID=`.
- **Tell it apart:** from the same shell that runs cargo, `Get-Command pwsh -All | select Source` and `where.exe pwsh`. Check whether anything put a PowerShell on PATH today (a winget or MSI install). Running the outer `-Command` line by hand in that shell shows the same error.

### 3. Slow start beyond 30 s: Defender scanning, memory pressure, or module lookup on OneDrive (medium-low)

- **Fingerprint:** `seen` holds ConPTY's setup (`ESC[c`, `ESC[?9001h`) and maybe the outer shell's output, but no `KID=` yet. A longer timeout (60 s, diagnostic only) passes.
- **Tell it apart:**
  - Time the same command line by hand: `Measure-Command { & "$env:LOCALAPPDATA\Microsoft\WindowsApps\pwsh.exe" -NoLogo -NoProfile -Command "Start-Sleep 1; pwsh -NoProfile -c 'Write-Output KID=`$PID'" }`.
  - Defender: `Get-MpComputerStatus | select AMEngineVersion,AMProductVersion,AntivirusSignatureLastUpdated`, and the `Microsoft-Windows-Windows Defender/Operational` log around the failing runs (1116/1117 detections, 5007 setting changes).
  - Memory: free memory during the run. The repo records the PC running critically low during parallel builder runs (CLAUDE.md, 2026-12-06).
  - Modules: the inherited `$env:PSModulePath`. A Documents folder moved to OneDrive (this PC's project folder is under OneDrive) puts `Documents\PowerShell\Modules` first in module lookup for `Start-Sleep`. Inferred: cloud-only files there can stall autoload.

### 4. Smart App Control or a Code Integrity policy blocking an exe (low)

- **Why low:** `connect` succeeded, so the unsigned `marshell-host.exe` ran, and Smart App Control's main target is unsigned and unknown binaries. Store pwsh is Microsoft-signed. Inferred.
- **Fingerprint:** a block shows as an error in `seen` (pwsh's "not recognized", or an Access denied text), or as `connect` failing. It doesn't show as silence.
- **Tell it apart:**
  - `Get-WinEvent -LogName 'Microsoft-Windows-CodeIntegrity/Operational' -MaxEvents 50` around the run times, looking for 3033, 3077 and 3089 blocks.
  - The Smart App Control state: `HKLM\SYSTEM\CurrentControlSet\Control\CI\Policy\VerifiedAndReputablePolicyState` (0 off, 1 on, 2 evaluation). Evaluation mode can switch itself on, which would explain an "it changed today" story. The value names are inferred from common documentation; confirm in Windows Security, App and browser control.

### 5. The alias launch dropping the pseudoconsole (low)

- **Fingerprint:** `seen` holds ConPTY's setup sequences but no PowerShell output at all, and a separate console window may flash. The pwsh process is attached to a conhost that isn't a child of the helper's ConPTY.
- **Why low:** Windows Terminal starts Store pwsh through the same alias inside a ConPTY every day, and this test passed today with the same package. Inferred.
- **Tell it apart:** run the same request with the real exe path, `(Get-AppxPackage Microsoft.PowerShell).InstallLocation + '\pwsh.exe'`, instead of the alias. If that path passes and the alias fails, the alias launch is the cause.

### 6. The job object and breakaway (cannot cause this failure)

- `Job::tie_child` failing only logs to stderr (`main.rs`, `unwrap_or_else(|e| { eprintln!...; None })`) and the session goes on. A kill-on-close job never stops a process from printing. MSIX breakaway ([MSIX breakaway discussion](https://techcommunity.microsoft.com/discussions/msix-discussions/msix-breakaway-in-22h2-win-10--11/4002473)) changes which job a packaged process ends up in. That affects the "still running 3 s after" assertions, not "the child never printed its pid".
- So job and breakaway behaviour can't explain either failure in #439. Both fail before the cleanup check. Verified from the code paths. The probe in `a_killed_core_...` waits on the same `KID=` line, so its "never reported its shell" is the same timeout one level up.

### 7. A Windows update changing conhost or AppX activation (low, cheap to rule out)

December 2026's Patch Tuesday was Tuesday 8 December. A cumulative update installed overnight could change the inbox conhost, which only matters if the helper is on the inbox ConPTY (cause 1).

- **Tell it apart:** `Get-HotFix | sort InstalledOn -desc | select -first 5` and `(Get-CimInstance Win32_OperatingSystem).LastBootUpTime`, set against the times of the passing and failing runs. A Defender platform update shows in `AMProductVersion` (cause 3).

## Suggested order for the local session

1. Add the `seen` dump (scratch only), run `closing_ends_a_store_shell_and_its_child` once, and read the fingerprint.
2. If it's `ESC[6n` alone: check `target\debug\conpty.dll` and the helper's child process (cause 1), then fix the test by answering the query in `watch_for_kid`. Reuse `marshell_core::pty::dsr::DSR_REPLY` and the writer pattern from `elevated.rs`, as `ticket-loop` would brief a core-builder.
3. Otherwise, follow the matching fingerprint above.

For #439's acceptance criteria: a test that fails without the fix exists already. These two tests, run with the helper on an old ConPTY, fail without the reply and pass with it.

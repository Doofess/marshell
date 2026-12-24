# What `ProcessConsoleHostProcess` (information class 49) returns

- Date: 2026-12-24
- Probed on: Windows 11, build 10.0.26300, 64-bit, Windows PowerShell 5.1, query only
- Asked for: `console_host` in `crates/core/src/pty/proctree.rs` (commit `2a46c0a6`), and ADR 0007's guarded write

## Question

`NtQueryInformationProcess` class 49 returns a pointer-sized value. Which bits are flags, what do they mean, and what is the value without a console, for a GUI program, detached, or under ConPTY? With a flag clear, can the number be something other than a console host's pid? Does it differ across Windows 10 and 11 builds?

## Answer

1. The two low bits are flags; `value & ~3` is a pid. **Bit 0 (`1`) says the pid is a console host's** (the kernel's "owner" was set by the console connection). The meaning of bit 1 (`2`) is **unknown**: System Informer calls it "console application", which does not fit what GUI processes show.
2. **Yes. With bit 0 clear the pid is the creating process's**, the one that called `CreateProcess`. It is usually the recorded parent but not always. It holds for every process until it has joined a console, and for good in a process that never joins one, such as an ordinary GUI program. The builder's claim is right, with "creator" for "parent".
3. No difference was found in the sources, but the behaviour below was **probed on build 26300 only**; no Windows 10 machine was probed. Structure dumps show one slot for "creator or console host" by name in Windows 8 (6.2), called `OwnerProcessId` from 8.1 on, and code written for Windows 8 and later reads bit 0 as "console, not creator".

For `console_host`: no process was seen sharing a console that honouring bit 0 would miss, a GUI-subsystem program after `AttachConsole` included (third probe, below).

| Process | Value | `value & ~3` |
|---|---|---|
| attached to a console (inbox conhost or OpenConsole, ConPTY included) | `host \| 1` | the console host |
| `CREATE_NO_WINDOW`, `CREATE_NEW_CONSOLE` | `host \| 1` | its own new host |
| `DETACHED_PROCESS`, or after `FreeConsole` | `0x1` | 0 |
| console program not yet joined (created, or starting) | `creator \| 2` while suspended; `creator \| 0` seen once, on a child that had exited | the creator |
| GUI program that never attached | `creator \| 2` or `creator \| 0` | the creator, alive or not |
| conhost itself (those of `CREATE_NO_WINDOW` and `CREATE_NEW_CONSOLE` children, and running ones) | `creator \| 2` | the client that caused it to start |

The values of the ConPTY child's own host and of the running OpenConsole hosts were not captured.

A GUI program that calls `AttachConsole` reads `host | 1`, and `0x1` after `FreeConsole` (third probe). `AllocConsole` from a GUI program was not probed.

## Findings

### The bits

- **documented** System Informer `phnt/include/ntpsapi.h` (commit `f5d1f392`): class 49 is `ProcessConsoleHostProcess // qs: PROCESS_CONSOLE_HOST_PROCESS_INFORMATION (s: NtCurrentProcess only)`; `PS_CONSOLE_HOST_PROCESS_MASK (~(ULONG_PTR)3)`; `PS_CONSOLE_HOST_CONSOLE_APP_FLAG ((ULONG_PTR)2)`; the union's bitfields are `Reserved : 1`, `ConsoleApplication : 1`, `ProcessId`. https://github.com/winsiderss/systeminformer/blob/f5d1f392d49745f2bec0408fa5097990ac69a350/phnt/include/ntpsapi.h#L807
- **documented** System Informer's tooltip labels the masked pid "Console application" when `& 2`, else "Console host" (`SystemInformer/itemtips.c` line 445, same commit). Its other readers only mask with `~3`. https://github.com/winsiderss/systeminformer/blob/f5d1f392d49745f2bec0408fa5097990ac69a350/SystemInformer/itemtips.c#L445
- **documented** NtUtilsLibrary (diversenok, commit `3188eb51`), `RtlxSelectConsoleAsOwner`, for Windows 8 on: "Adjust the lower bits to indicate console rather than creator ownership", `ConhostPID := (ConhostPID and not 3) or 1;`, then sets class 49 on the current process. This is the source for bit 0 and for "creator". https://github.com/diversenok/NtUtilsLibrary/blob/3188eb51345772986b4a74d388a4b001f548e04c/NtUtils.Console.pas#L508
- **documented** ntvdmx64 (commit `1fddbe32`) reads its own console host with `if (hConHost & 1) hConHost &= ~1;`. It treats bit 0 as the host marker, but leaves a value with bit 0 clear unchanged. https://github.com/leecher1337/ntvdmx64/blob/1fddbe32dc2d4df544eb65f8fed575057a7eee19/ntvdmpatch/src/ldntvdm/ldntvdm/conhostproc.c#L62
- **documented** libuv and a repro in microsoft/terminal issue 21045 only mask with `~3`, on processes they know have a console. https://github.com/libuv/libuv/blob/44a28327d156ae18ef3787ff6abae544d40c810b/src/win/tty.c and https://github.com/microsoft/terminal/issues/21045
- **this PC** Every joined process read `value % 4 == 1`; every console child read while suspended read `value % 4 == 2`. One console child given a named parent and no creation flags never joined, had left the process list, and read `0x87b4`, `creator | 0`. No value had both bits. So the two sources' names agree for bit 0; "console application" for bit 1 fits a conhost's value (its creator is the console program) but 102 running GUI processes also carry it and 35 do not. What sets bit 1: **not found**.

### The field behind it

- **documented** Geoff Chappell's `EPROCESS` page: Windows 7 (6.1) has `ULONG_PTR ConsoleHostProcess`; 6.2 has `union { EPROCESS *CreatorProcess; ULONG_PTR ConsoleHostProcess; }`; 6.3 and later have `ULONG_PTR volatile OwnerProcessId` in that slot. https://www.geoffchappell.com/studies/windows/km/ntoskrnl/inc/ntos/ps/eprocess/index.htm
- **documented** Vergilius lists `OwnerProcessId` and no console member in `_EPROCESS` for Windows 10 1507 and Windows 11 25H2. https://www.vergiliusproject.com/kernels/x64/windows-10/1507/_EPROCESS and https://www.vergiliusproject.com/kernels/x64/windows-11/25h2/_EPROCESS
- **documented** Microsoft says nothing about class 49: the `NtQueryInformationProcess` page does not list it and calls the function internal and subject to change. https://learn.microsoft.com/en-us/windows/win32/api/winternl/nf-winternl-ntqueryinformationprocess
- **this PC** The Windows SDK 10.0.26100.0 `um\winternl.h` has no console host entry.
- **not found** A setter in microsoft/terminal (GitHub code search for `ProcessConsoleHostProcess` and `ConsoleHostProcess`: 0 results). ReactOS declares the class and `ntoskrnl/ps/query.c` showed no case for it in the part read (commit `b690ee48`, first 100,000 characters). The Windows Research Kernel is Server 2003, older than the field's console use, and was not read. Who writes the value on a real attach (`kernelbase` is closed source): the NtUtils code and "set on the current process only" point to user mode in the attaching process.

### Probe: processes it started itself

All **this PC**. "Creator" is the probe's PowerShell. Children were `cmd.exe /c ping`.

| Child | Value while suspended | After it ran |
|---|---|---|
| inherits console | creator \| 2 | host \| 1 after 1.3 ms |
| `CREATE_NO_WINDOW` | creator \| 2 | new host \| 1 after 10 ms |
| `DETACHED_PROCESS` | creator \| 2 | `0x1` after 1.3 ms |
| `CREATE_NEW_CONSOLE` | creator \| 2 | new host \| 1 after 31 ms |
| under `CreatePseudoConsole` | creator \| 2 | new host \| 1 after 9 ms |
| 32-bit `SysWOW64\cmd.exe` (inherit, no window, detached) | creator \| 2 | as the 64-bit ones |
| `PROC_THREAD_ATTRIBUTE_PARENT_PROCESS` naming another child (detached, no window) | **creator** \| 2, while the recorded parent is the named one | `0x1`, or new host \| 1 |

Also observed:

- `ping` under a detached `cmd` got a console of its own: `host | 1`.
- An orphan (`cmd /c start /b cmd /c ping`, the middle `cmd` gone) kept `host | 1`, the host it was on.
- The probe's own value over `FreeConsole` and `AttachConsole`: `host | 1`, `0x1`, `other host | 1`, `0x1`, `host | 1`. Both calls rewrite it at once; no stale host stayed.
- Six OpenConsole hosts were running; their clients read `host | 1` like conhost's.
- A child given a named parent and no creation flags never joined and exited, in both passes; it is left out of the table (its value is under "The bits").

### Probe: processes already running

**this PC**, first pass: 320 listed, 177 readable, 143 could not be opened.

| `value % 4` | masked pid | Count |
|---|---|---|
| 1 | a running conhost | 22 |
| 1 | a running OpenConsole | 13 |
| 1 | 0 (no console) | 8 |
| 0 | the recorded parent, running | 31 |
| 0 | the recorded parent, gone | 4 |
| 2 | the recorded parent, running | 92 |
| 2 | another running pid (an `svchost.exe`) | 7 |
| 3 | | 0 |

A later pass read image subsystems by full path (a different snapshot): 64 console images, all with bit 0 set; 137 GUI images, none with it (35 with `value % 4 == 0`, 102 with 2).

- With bit 0 set, the masked pid was 0 or a running conhost or OpenConsole, never anything else.
- With bit 0 clear, the masked pid was the recorded parent, or an `svchost.exe` in packaged or brokered apps.
- Some GUI processes' masked pid named **no running process** (`AdobeCollabSync.exe`, `chrome.exe`, `explorer.exe`, `iCUE.exe` had at least one each). Windows can give that number to a new process, a console host included.

### Third probe: a program that attaches to another console

**this PC** (build 10.0.26300, 2026-12-24). Two programs built by the probe with `Add-Type` from one source: a Windows-subsystem one (PE subsystem 2) and a console one (3). The target console was a hidden `cmd /c ping` the probe started. Its `cmd` read `0x9039`, the pid of its conhost (36920) `| 1`; that conhost read `0x87ee`, the `cmd`'s pid `| 2`. Each row was read about half a second after the program logged the step, and `GetConsoleProcessList` in the program confirmed whether it was on the console.

| Program | Step | Value | Reads as | On the console |
|---|---|---|---|---|
| GUI, started by the probe (pid 39276) | before the attach | `0x996c` | creator \| 0 | no |
| | after `AttachConsole(cmd pid)` | `0x9039` | target host \| 1 | yes, 3 processes |
| | after `FreeConsole` | `0x1` | no console | no |
| console, `CREATE_NO_WINDOW` | at start | `0x824d` | own host \| 1 | its own |
| | after `FreeConsole` | `0x1` | no console | not read |
| | after `AttachConsole(cmd pid)` | `0x9039` | target host \| 1 | yes, 3 processes |
| | after `FreeConsole` | `0x1` | no console | no |
| GUI, started by a hidden `cmd` (pid 34252, value `0x8a21`) | before the attach | `0x85cc` | creator \| 0 | no |
| | after `AttachConsole(ATTACH_PARENT_PROCESS)` | `0x8a21` | that `cmd`'s host \| 1 | yes, 2 processes |
| | after `FreeConsole` | `0x1` | no console | no |

The `cmd`'s value did not change when a program attached. **For the fail-closed property: a GUI program that attaches with `AttachConsole` gets `host | 1` like a console program, so honouring bit 0 still counts it.**

### The builder's case

Its log (`loopB-3-3.log`) shows host 24828 and an `AdobeCollabSync.exe` whose recorded parent is also 24828, counted as sharing the console. The log has no raw value, so its flag bits are not on record. The case is consistent with the findings: a GUI program's value is its creator's pid with bit 0 clear, the creator had exited, and the new console host got that pid. The reuse itself was not reproduced here.

## What this means for `console_host`

**The condition.** The number is a console host's pid when the query succeeds, `value & 1 != 0` and `value & !3 != 0`. In every other case the process has no console host that the value names, and `console_host` should return `None`: bit 0 clear (the number is a creator), or a masked zero (no console). Bit 1 takes no part.

Today `console_host` returns the creator's pid as a host for every GUI program and for every console program still starting.

**Can honouring bit 0 miss a process that really shares the tab's console?** Not for any process whose value was written when it joined: every join seen here wrote `host | 1`. With bit 0 clear the number is a creator's pid, so it equals the tab's host pid only by pid reuse (the false match above), or if the host itself created the process, which was not seen. The cases where a sharer could go uncounted are missed **today too**, because the value does not name the host:

- A process between creation and its join reads `creator | 2`. It is not yet on the console. Whether there is a moment after the join and before the write was not measured.
- Native code can connect to a console without setting the value (NtUtils has that mode, `coPreserve`), leaving the creator's pid.
- A process can set its own value ("`NtCurrentProcess` only"), so it is no guard against a hostile program of the same user; ADR 0007 already leaves that open.
- A process that can't be opened is not counted (143 of 320 here).

A **GUI** program's `AttachConsole` writes bit 0 as a console program's does (third probe), so it is counted with the condition above.

**What follows from returning `None` more often.** If the tab's shell has not joined yet, `others_on_console` is `None` and the write is refused (`typing.rs`), where today the shell's creator is taken for its host. `same_console` is `None`, which `on_tabs_console` already handles. Inference, not tested: the wait in `console_host_tells_a_process_on_another_console` for `console_host(ping).is_some()` can pass today before `ping` has joined, and would wait for the join with the condition above.

## Unknown

- What bit 1 means, and why GUI processes differ in it.
- A GUI program's value after `AllocConsole` (a console of its own, not the tab's).
- Windows 10, and Windows 11 builds other than 26300: the same field is documented, the behaviour was not probed.
- The kernel or `kernelbase` code that writes the value, and whether a gap exists between join and write.

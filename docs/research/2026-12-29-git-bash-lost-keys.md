# Git Bash: keys that come in the wrong order, and a key that is lost (#741, #757, #648)

- Date: 2026-12-29, 21:13 to 22:45 local time. Diagnosis only: nothing in the product or the tests is changed.
- Base: `bc56dbeb`. PC: Windows 11 Pro 10.0.26300, 32 logical processors, CPU under 15 % whenever it was looked at.
- **Proven** below means a run here showed it. **Source** means read in the cited code. **Guess** is a guess.

## In short

These are three different faults. StackADE's core writes every key, in order, in each of them. #648 does depend on the form of its launch line.

| Issue | What happens | Which layer | Can a person meet it? |
| --- | --- | --- | --- |
| #741 | The Enter **overtakes** the line. An empty line runs, and the whole line then stands at the next prompt. | Git Bash's runtime (`msys-2.0.dll`) opens the gap. The bundled ConPTY defeats its repair. | Hardly as in the tests. While typing ahead, yes: letters swap in 1 to 2 of 100 lines. |
| #757 | The first key after a resize is **lost**. | Git Bash's runtime alone. | Yes, often: about half of the first resizes at a prompt. |
| #648 | The shell ends with the harness after Ctrl+C. | How `bash -c` reacts to a program that Ctrl+C stopped. | Yes: always with a second Ctrl+C, about 1 in 95 with one. |

The cursor question (`ESC[6n`) causes none of them.

## What was used

| Part | Versions |
| --- | --- |
| ConPTY, bundled | 1.25.260930003 |
| ConPTY, Windows's own | conhost 10.0.26100.10248 |
| ConPTY, newer | 1.25.261218001 and 1.26.261218002-preview, the newest on NuGet, SHA-512 checked |
| Git for Windows, installed | 2.55.0.windows.3, runtime 3.6.9 (`b4195d69`), bash 5.3.15 |
| Git for Windows, newest stable | 2.56.1.windows.2, runtime 3.6.12 (`d25c02bd`), unpacked in a scratch folder, SHA-256 checked |

- **The minimal program:** a pseudoconsole made by a Python script, with the flags portable-pty sets. It answers the cursor question, logs every byte with its time, and has nothing of StackADE in it. A second script attaches to the same console and only looks at its input queue (`PeekConsoleInput`), so it shows what stands there and in which order.
- **The real tests:** `harness_file`, with temporary logging of every byte in and out in `session.rs`, taken out again.
- The scripts and logs are in `C:\dev\livecheck-scratch\diag-741`.

## #741: the Enter overtakes the line

### In the tests

Three runs of the whole file failed 3 of 3, with four failed tests. All four byte logs show the same thing. One of them, in ms after the terminal's start:

| Time | |
| --- | --- |
| 1022 | the line is written |
| 1334 | the Enter is written |
| 1626 | Git Bash's first prompt |
| 1781 | an empty line runs |
| 1875 | the second prompt |
| 1959 | the whole line appears at it, and nothing follows |

So the Enter is not lost, late or taken for another key, and the program is not slow: it was never started. The line is typed **before** the shell's prompt, though the test waits 1 s so that it comes after it. ConPTY asks two questions at the start, the cursor's place and the terminal's kind (`ESC[c`), and holds the shell back up to 1 s for the second. A window's terminal answers it; the core, alone in a test, doesn't. So the shell starts at about 1 s, just as the test begins to type.

The runs vary: later the same evening the whole file passed 2 of 2, and the Git Bash tests alone 3 of 3.

### In the minimal program

A line of 329 characters is written 1.0 s after the start, as in the tests, and its Enter some time later:

| Enter after the line | Reversed |
| --- | --- |
| 60 ms | 1 of 10 |
| 120 ms | 10 of 10, and 4 of 10 in a later round |
| 180 ms | 3 of 10 |
| 240 ms and more | 0 of 30 |
| 300 ms, another round | 2 of 40 |

The input queue in a reversed run:

1. The line stands in the queue as 676 records: each key down and up.
2. 46 ms later the queue is empty. A thread of the runtime (`cons_master_thread`) has taken everything out to look for Ctrl+C and the like.
3. The Enter arrives in the empty queue.
4. The thread writes the line back, **behind** the Enter: 330 records.

How long the line is out of the queue (5 runs each, except where noted):

| Runtime | 30 characters | 330 | 1000 |
| --- | --- | --- | --- |
| Installed (3.6.9) | 7 to 13 ms | 59 to 64 ms | 175 to 181 ms |
| Newest (3.6.12) | 0.1 to 0.4 ms | 0.8 to 1.0 ms | 2.0 to 2.7 ms |

### Which layer

Both, together:

- **The runtime opens the gap**, with either ConPTY.
- **The runtime also repairs the order, and the bundled ConPTY defeats that.** With Windows's own ConPTY the Enter lands in front too, and 0.2 ms later the order is right again. The bundled ConPTY drops the key-up records when they are written back (660 become 330). The runtime then finds fewer records than it wrote, takes it that someone else has read them, and leaves the order as it is (source: `console.cc`, "Someone has read input without acquiring input_mutex").

With the shell starting at once and the line written 30 ms later:

| ConPTY | Reversed |
| --- | --- |
| Bundled | 13 of 45 |
| Windows's own | 0 of 45, with the Enter seen landing in the gap |
| 1.25.261218001 (line at 1.0 s, Enter 120 ms later) | 10 of 10 |
| 1.26.261218002-preview (the same) | 9 of 10 |

Cygwin's own developers describe this trait of `OpenConsole.exe` in their commit `ea25ba7ba` (2026-04-19). Their fix applies only where msys2 made the pseudoconsole itself (`inside_pcon`), so it doesn't reach StackADE or Windows Terminal, and it isn't in 3.6.12 (source).

With the newest Git the test's case came up 0 of 80 times. The gap is 60 times shorter, not closed.

## #757: the first key after a resize

`echo large` typed key by key, 0.5 s after the first resize at a prompt:

| Reader | ConPTY | First key lost |
| --- | --- | --- |
| Git Bash as StackADE starts it (`bin\bash.exe -l`), installed | bundled | 11 of 20 |
| `usr\bin\bash.exe`, installed | bundled | 36 of 48 |
| `usr\bin\bash.exe`, installed | Windows's own | 14 of 30 |
| `usr\bin\bash.exe`, installed | 1.25.261218001 | 6 of 10 |
| `usr\bin\bash.exe`, installed | 1.26.261218002-preview | 5 of 10 |
| Git Bash, newest Git | bundled | 4 of 20 |
| PowerShell, Command Prompt | bundled | 0 of 8 each |

- **The wait doesn't matter:** 5 of 8 at 20 ms, 6 of 8 at 1 s, 5 of 8 at 3 s. Later resizes in the same terminal lose a key less often (2 of 42).
- **Not the cursor question:** Windows's own ConPTY never asks it, and the key is lost all the same.
- **Not ConPTY:** a native program that reads the same console gets every key (8 of 8 bundled, 10 of 10 Windows's own).
- **Not bash:** a Perl script on Git Bash's runtime, with no bash, loses it too (6 of 8).

**The cause.** A read of the runtime sees the resize record, lets go of its lock to raise the resize signal, and then removes "its" record. If the runtime's other thread has taken that record out meanwhile, the read waits for the next one and removes that: the person's first key.

- **Probe:** a harmless record put in the queue after the resize is eaten in the key's place. Keys lost: 0 of 80 with it, 16 of 80 without.
- **Known upstream.** Two open issues say the same, msys2/msys2-runtime#409 and #414, the second with a trace of the calls. git-for-windows/msys2-runtime#158, opened 2026-12-28 and not merged, fixes it by removing the record before the lock is let go. Its author reports 197 of 600 lost before and 0 of 600 after. That fix was not run here.

## Can a person meet #741?

**StackADE types no line with an Enter.** Launch and restart hand the line over as a program argument, and what StackADE fills in arrives without one. So only a person's own typing or pasting counts.

| What a person does | Wrong |
| --- | --- |
| Opens a Git Bash tab, waits for the prompt, pastes a line and presses Enter 20 or 120 ms later | 0 of 40 |
| Pastes a line before the prompt is there, and presses Enter while Git Bash starts | possible, in a gap of about 60 ms that is over some 0.2 s after the tab opens |
| Types the next line at 80 ms per key while a Windows program ends, installed Git | 1 of 80 (`hecho abcdefgijklmnop`) |
| The same, newest Git | 1 of 60 (`iecho abcdefghjklmnop`) |
| The same, installed Git with Windows's own ConPTY | 0 of 40 |
| The same while `sleep` ends, which is Git Bash's own | 0 of 20 |
| Pastes the line then, Enter 150 ms later | 0 of 30 on each Git |
| The same typing in Windows PowerShell | 0 of 20 |

The typing-ahead case is known: microsoft/terminal#17825 (open since 2024) and git-for-windows/git#5632 (closed as fixed) show the same swapped letters. On a slower or loaded PC the gap is longer (guess).

## #648: another cause

In the failing case every key arrives, in order. What varies is whether bash takes the batch file as stopped by Ctrl+C. A launch runs as `bash -lc "<line>; exec bash"`, and a bash like that ends together with a program that Ctrl+C stopped.

| Case, under such a line | Shell gone |
| --- | --- |
| One Ctrl+C, Y, Enter (installed Git) | 1 of 95, with CI's exact screen |
| The same, newest Git | 1 of 15 |
| A second Ctrl+C, 50 ms after the first or at cmd's question | 40 of 40 |
| A program instead of a batch file | 20 of 20, as the test expects |
| `trap : INT;` in front of the line: a second Ctrl+C, and a program | 0 of 24 |

Normally cmd ends with 255, and bash goes on. Why one Ctrl+C sometimes counts as two is not known. The other direction (the shell stays where it should end) was not seen.

## Options

| Option | What it costs | What it leaves |
| --- | --- | --- |
| **A. The tests type once the shell's prompt is drawn**, in `type_line` and `lookup_of_the_shell`, in place of a fixed second | A small change in one test file. No check is weaker: the tests are about the line, not about typing ahead. | The person's cases |
| **B. Update Git for Windows** on the PC to 2.56.1.2 | The owner's own step | #757 less often (4 of 20 against 11 of 20). Letters still swap when typing ahead. |
| **C. Wait for upstream's fix of #757** (PR #158), then update Git | Time; not in our hands | #741's letters, unless upstream is told that its repair misses terminals like StackADE. That report is public text, so it is the owner's. |
| D. A newer ConPTY | A version bump | Everything: neither newer version helps |
| E. Windows's own ConPTY for Git Bash tabs | About 4 times slower on floods of short lines (`docs/spikes/S2-conpty.md`), and two ConPTYs to test | #757 |
| F. StackADE sends a Shift key-up after each resize, the workaround msys2#414 ships | **Doesn't work with the bundled ConPTY:** 29 of 60 still lost, since it drops that record too (0 of 20 with Windows's own). From then on a lone Escape isn't delivered until the next key (0 of 5 arrived). | Everything, and a broken Escape |
| G. The core answers ConPTY's second question when no window does | Who answers it is a decision like #750's. A tab no window shows would start 1 s sooner. | The person's cases. It also brought out the PowerShell loss below in the tests. |
| **H. `trap : INT;` in Git Bash's launch line** (#648) | Changes behaviour: the shell then stays after Ctrl+C for every harness, as it does in PowerShell. The tests' expectation changes with it. | Nothing seen |

**Recommended:** A now, B when it suits the owner, and C for the rest. #757 and the swapped letters stay open as faults of Git for Windows. H is a separate decision, for #648.

## Seen beside it, not looked into

**Windows PowerShell loses a first key too.** With the bundled ConPTY and its second question answered, as a real window does, a line written 0.5 s after the prompt came without its first letter 5 of 45 times. Written 3 s after it: 0 of 15. Question unanswered: 0 of 45. Windows's own ConPTY: 0 of 35. Two PowerShell tests of `harness_file` failed that way in both whole runs with the question answered. PowerShell 7 was not tried in the minimal program. It deserves an issue of its own.

## What stays unknown

- Whether the failure is gone from the real tests with option A. The minimal program says so (0 of 40); the tests weren't changed. The run meant to show it, with the shell starting at once, had no Git Bash failure in 2 whole runs, but the 2 beside it without the change had none either.
- Why one Ctrl+C sometimes ends the shell (#648).
- How often a person meets #757 in StackADE itself: the counts are from the minimal program, and #757 saw it 4 times in the app.
- Whether PR #158 fixes #757 here.

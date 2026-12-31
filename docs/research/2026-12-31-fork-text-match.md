# Fork from here: finding the message from the text on screen, with no mod

- Date: 2026-12-31. For issue #726. Claude Code only.
- Question: how reliably can StackADE find the message of a Claude Code conversation from text on the terminal's screen (the highlighted text, or the clicked line), by looking it up in the conversation's file?
- Version: Claude Code 2.1.358, Windows 11 Pro 26300, Haiku (**this PC**). Newer than the parser's tested range (`TESTED` in `transcript.rs` ends at 2.1.309).
- Marks: **observed** = a session or the measuring script showed it; **read** = from StackADE's source; **inferred** = my reasoning, not tried.
- Answers way E of `2026-12-31-fork-spot-probe.md` ("Unknown, not probed"). Its other findings stand, except as said under "While Claude is working".

## Answer

**Reliably, if StackADE matches the whole on-screen block, not the selected text alone.** Use the highlight or click only to find the block (the `❯` or `●` marker above it and the rows under it), match the block against the followed branch of the file, and check the blocks next to it. Answer only when exactly one message is left.

On 36,198 highlights and clicks in message rows: **no wrong message**, and "not sure" (none or several) 0.3% to 2.8% of the time (**observed**). The text alone picked a wrong message rarely (9 times) but could not decide for most single words and 1 line in 6.

The limits of that zero:

- The rules were adjusted on the same screens they were then measured on. Before the adjustments the block rule also gave no wrong answer, but said "not sure" for 23% to 33% of samples.
- Screens whose message is **not in the file** (stale text) still gave a wrong message in 0.2% to 2.1% of samples. See below.
- Two conversations, one model, a probe's own terminal emulator. Not tried in StackADE or xterm.js.

## Method (observed)

- Interactive sessions under a headless ConPTY, 40 rows live, `CLAUDE_CONFIG_DIR` = the signed-in test profile, `--setting-sources project,local`, `TERM=xterm-256color`, `FORCE_HYPERLINK=1` (what StackADE sets; read).
- Two conversations (about 11 and 17 exchanges): headings, bold, inline code, lists, tables, code fences, long paragraphs, links, one- and several-line prompts, `Read` and `Bash` calls, one sentence repeated in many messages, five "reply with just: Done." in a row, one `/rewind`, one `/compact`.
- Screens: each conversation resumed at 100 and 60 columns, fullscreen (900 rows, so everything is drawn) and classic, folded and with ctrl+o. 18 screens. Viewports were simulated as random 30-row windows; 8 real 30-row scrolled screens as a check.
- Which message each block truly is: by order on screen against order in the file. Checked: every block's text lies in its message, except ctrl+o's `Read N lines` rows, which are Claude Code's own words.
- A matcher in Python. Probe files: `%TEMP%\claude\s\567758631259\scratchpad\fork-match\`.

Samples: every word, each half of a row, each row (the same query as a clicked line; Claude Code wraps by itself, so a logical line is a row), and runs of 2, 3 and 5 rows.

## The counts (observed)

**Text alone** (followed branch, letters and digits only):

| Highlight | n | Right | Wrong | Several | None |
| --- | --- | --- | --- | --- | --- |
| One word | 21,231 | 7,021 (33%) | 7 | 14,203 (67%) | 0 |
| Half a line | 4,894 | 3,955 (81%) | 2 | 930 (19%) | 7 |
| One line or a click | 2,795 | 2,312 (83%) | 0 | 474 (17%) | 9 |
| Several lines | 7,278 | 7,159 (98%) | 0 | 100 (1%) | 19 |

**The recommended rule** (block plus neighbours, 30-row viewport):

| Highlight | n | Right | Wrong | Several | None |
| --- | --- | --- | --- | --- | --- |
| One word | 21,231 | 20,978 (98.8%) | 0 | 147 | 106 |
| Half a line | 4,894 | 4,758 (97.2%) | 0 | 54 | 82 |
| One line or a click | 2,795 | 2,724 (97.5%) | 0 | 58 | 13 |
| Several lines | 7,278 | 7,259 (99.7%) | 0 | 1 | 18 |

**Rows that belong to no message** (759: the header box, duration lines, folded tool rows, the compaction summary), text alone: 75 (10%) still named a message. They matched a tool call through a folder path, or text in the compaction summary that quotes earlier messages. The rule answers "not sure" for a row under no message marker, by construction.

**A highlight across two blocks** (460), text alone: 38 named one message that was not the later one. So treat it as "not sure", or take the block where the highlight ends (inferred).

A naive search of the selection in the stored Markdown found 4% of multi-line highlights and 65% of lines.

## Wrong answers, by cause (observed)

1. **Claude Code draws words the file does not hold**, and another message has them: `Read 4 lines` under a tool call, and the nested list markers `a.` / `ii.` for a stored `1.`. All 9 wrong answers of "text alone". None with the block rule.
2. **A message that is not in the file** (simulated by removing the true message from the candidates; the case of a screen left from another conversation, another branch or a `/clear`):

| Highlight | Text alone | Block | Block plus neighbour check |
| --- | --- | --- | --- |
| Line | 3% to 8% wrong | 1.3% to 2.6% | 0.2% to 2.1% |
| Word | 12% to 18% | 0.6% to 0.7% | 0.2% to 0.6% |

   What is left is mostly identical twins ("Done.", "reply with just: Done.") and blocks cut by the viewport's edge. Text cannot tell twins apart when the true one is missing.
3. **The pinned prompt header** (row 0 while scrolled, `❯ ... …`) reads as a prompt block and takes the rows under it. On the 8 real scrolled screens: kept, 27 of 92 lines were "not sure"; dropped, 65 of 65 lines right and 676 of 684 words, the rest "not sure". No wrong answer either way.

## What makes it surer (observed)

One line, rules adjusted:

| Step | Right | Several |
| --- | --- | --- |
| Text alone, all of the file | 83% | 17% |
| Only the followed branch | 83% | 17% |
| Plus the whole block and its marker (`❯` prompt, `●` reply or call) | 94% | 6% |
| Plus the blocks above and below | 98% | 2% |

- **Followed branch:** changes the counts little here (one abandoned turn), but it is what stops a fork from a rewound message. Follow `parentUuid` back from the last line, `logicalParentUuid` across a compaction, **and add the `tool_result` of every call on that path**: with two parallel calls, the first result is not on the parent chain.
- **Order:** candidates that are equal in text ("Done.") are told apart by their neighbours. Five equal turns in a row cannot be, when the viewport shows only that run; that is most of the "several" left.

The adjustments that took "none" from 22-33% to under 2%, each a place where the screen differs from the file:

- A wide table is drawn as `header: value` rows when it does not fit, at 60 columns and at 100. Split screen rows at `│` and at `: `.
- Drop list markers on both sides.
- Match both the raw text and the rendered one: a reply inside a ` ```markdown ` fence is drawn raw; outside it, a link is drawn as its text only and an image as `alt (url)`.
- Skip `⎿ Read N lines`, `+N lines (ctrl+o to expand)` and the `Jump to bottom (ctrl+end) ↓` overlay, which covers the middle of a row.

## The rule for the builder (inferred from the above)

1. Read the rows from xterm, not the highlight's string alone: the clicked row, or the highlight's rows.
2. Find the block: up to the nearest row starting with `❯` or `●` (or the `⎿` result), down to the next marker, `✻` line, folded tool row or the input box. No marker on screen: any role, the visible rows only. In fullscreen xterm holds the viewport only.
3. Drop row 0 if it starts with `❯ ` and ends with `…`.
4. Reduce both sides to lower-case letters and digits. A block equal to a whole message wins; else the messages that hold at least 80% of its characters, best score only; each must also hold the selection.
5. Several left: keep those whose neighbouring messages match the neighbouring blocks (up to 3 each way). Then require every visible neighbour (2 each way) to agree, else "not sure".
6. Answer only when **exactly one** message is left. Otherwise open the list of messages (the fallback in #726) with the candidates marked. "Not sure" also: a highlight over two blocks; a row under no marker (folded `Read 2 files`, `✻`, banner, compaction summary).
7. Show the found message's first words in the menu entry, so a wrong one is seen before the fork.
8. Cut after a tool **result**, not its call (`2026-12-31-fork-claude-probe.md`).

Two things about the file (observed): a pasted prompt is stored wrapped in `<pasted_content id="...">`, which `prompt_text` does not strip (read); a `Read` result is stored with `N<tab>` before each line.

## While Claude is working

- **The file is a moment behind the screen** (observed, 20 ms polling, 2 turns): a reply was on screen 0.1 to 0.4 s before the file held it, the line of a running call 0.2 s. A 150 ms poll in another session saw 0.15 to 0.3 s. So on "none" during a turn, read the file again after a moment.
- **After that it is there**: while a `sleep` ran, its call was already in the file, the result not.
- **A running tool row is drawn differently**: the call's description with a timer (`● Sleeping 12 seconds then printing awake · 4s`, `⎿ $ sleep 12 && echo awake (5s)`), not `Bash(...)`. The spinner, its tip and the timers are in no message.
- No half-written reply was seen: each block appeared whole, as the earlier spot probe saw. That probe's "in the file a few ms before the first draw" did not hold for the file on disk here; it timed Claude Code's `session.append` event.

## Also seen (observed)

- After `/compact` and a new resume, the **fullscreen** screen still shows the whole history; the **classic** one only what followed the compaction. So match against the whole followed branch, not only the lines after the boundary.
- After `/rewind` in the classic screen, the abandoned turn was not left in the scrollback.

## Not tested

`Edit` and `Write` diffs (likely the largest difference from the file), subagent rows, `!` shell commands, images, a permission prompt on screen, a group of several kinds of tool, thinking text, other languages and wide characters beyond one line of Japanese, other models, the live xterm.js buffer.

## Left in the test profile

No setting changed, nothing deleted. A trust entry and history lines for the probe's project folder, and under `projects\...-fork-match-proj\` two conversations (`5cd4836a-ccc2-4d96-9c3d-d945a298943f`, `874d85e3-e0c9-4f57-869d-0cc3bfdaf7bb` with its own folder) and a `memory` folder. No process of the probe is left running.

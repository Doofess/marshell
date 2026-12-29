# Exit screen and picture zoom live check (#740, #743)

- Date: 2026-12-29, 08:01 to 08:16 local time.
- Build: `fix-exit-screen-740` at 204a3ffb under `pnpm tauri dev` on Windows 11 Pro (10.0.26300). `target\debug\fake-agent.exe` built from the same head.
- Home: the scratch homes `live-check.ps1 start` sets, in the session scratchpad's `lc-740-1`, with CDP on port 9333. Onboarding: all three providers "Skip: use limited status".
- Data: in the scratch `proj` folder, `big.txt` (10.5 MB, a colour code on every character, for `less`), PNGs made by a script (`big` 3000x2000, `tall` 400x3000, `wide` 4000x300, `small` 200x150, pixel values encoding their position), and `links.md`.
- How it was driven: the `webview` MCP server (keys, clicks, screenshots, emulated viewport and forced colors); `evaluate_script` for state; a reload `initScript` that recorded the pty socket's reset frames. The MCP server has no wheel, drag or click-at-a-point, so a script sent CDP `Input.dispatchMouseEvent` to the same page for those. Some off-centre clicks and the terminal's wheel were synthetic DOM events. No desktop input. `navigator.clipboard.writeText` was replaced in the page before the region was added, so the clipboard was not written.

## Results

| Check | Result |
| --- | --- |
| #740 1. Full-screen program, more than 8 MB, page reloaded, Enter | Pass. A reset frame came (992 bytes, holds `ESC[?1049h`, no `ESC[?1049l`), buffer `alternate`, "drawn by the program". After Enter: buffer `normal`, the drawing gone, "earlier line 23" to "60", the command and prompt, "from before", "resume line", new prompt. `echo` typed afterwards printed "typing works 42". |
| #740 2. The same, terminal made shorter before the reload (42 rows to 24, emulated viewport) | Pass. Reset with `ESC[?1049h`, buffer `alternate`. After Enter: "second line 41" to "60", the command and prompt, "from before", "resume line", new prompt. |
| #740 3. `less` (Git for Windows, 704) paged to the end of `big.txt` | Pass. 38.5 MB of output, reset with `ESC[?1049h`, buffer `alternate` at "(END)". `q`: buffer `normal`, "third line 60" and the prompt, nothing of `less` left. `vim` not tried. |
| #740 4. Ordinary tab, `flood 9500000` and five more lines, reloaded | Pass. Reset without `ESC[?1049h`; the x lines, "tail line 1" to "5" and the prompt are right. After 100 more lines the wheel scrolled up and back down (synthetic wheel events). Nothing above the redrawn screen is left to scroll to (finding 4). |
| #740 fault shown on the base | Not done: it needs a second Rust build. |
| #743 A click zooms, the next zooms back | Pass, real CDP clicks both ways. Zoomed is 3000x2000. |
| #743 A picture already at its own size goes to 2x | Pass. `small.png` 200x150 to 400x300. |
| #743 Fitted as before, nothing stretched | Pass. All four keep their ratio (within rounding) and sit inside the pane; `small.png` stays 200x150. |
| #743 The clicked spot stays put | Pass. Off by 0.5 px at most at four points with whole-pixel clicks, and at a real click off centre. At a corner the scroll stops at its end and the corner stays in view. |
| #743 Wheel and keys scroll | Pass. CDP wheel moved both axes; arrows moved 40 px; PageDown, Home and End worked. |
| #743 Cursors | Pass. `zoom-in` fitted, `zoom-out` zoomed, `default` while marking. |
| #743 Tab, Enter, Space | Pass. Tab reaches the picture after the pane body; Enter and Space toggle it; Enter keeps the middle. |
| #743 A visible focus ring, also in forced colors | **Fail.** Fitted: no ring at all, dark or forced colors. Zoomed: only on the right and bottom edges (findings 1 and 2). |
| #743 Accessibility tree | Pass. button "Zoom big.png", `pressed` when zoomed, `aria-pressed="false"` when fitted. |
| #743 Another file, or a change on disk, opens fitted | Pass. Each file opened from the tree was fitted; overwriting `big.png` while zoomed reloaded it fitted. |
| #743 Region marked while zoomed | Pass. A drag from picture pixel (744, 917) to (944, 1017) drew the box exactly there; the saved crop is 200x100 with 0 of 20000 pixels different from the source. R centres its box in the part on screen. |
| #743 A drag never zooms | Pass, fitted and zoomed. A 3 px movement counts as a click. |
| #743 App shortcuts, R, Esc, Alt+arrows | Pass. Ctrl+Shift+K opened the palette and Esc returned to the picture; Ctrl+Shift+D hid Files; R started a region and Esc cancelled it; Esc on the picture went to the terminal; Alt+Left after following a link went back, Alt+Right returned to the picture, fitted. |
| Console | Pass: no CSP violation and no uncaught error, only the issue "A form field element should have an id or name attribute". |

## Findings

1. **The fitted picture has no visible focus ring.** The button's computed outline is `solid 2px` with offset `-2px` and `:focus-visible` matches, but no pixel of the ring's colour is in the screenshot (`focus-ring-fitted.png`, `forced-colors-fitted.png`). The likely cause: `.preview__imagebox[data-fit="true"] .preview__image` is `position: absolute` and paints over the outline of `.preview__zoom:focus-visible` (`src/features/preview/Preview.css`). A keyboard user can't see that the picture has focus. Not fixed.
2. **The zoomed picture covers the pane's focus ring at the top and left.** The ring drawn on `.preview__body` shows on the right and bottom edges only. In forced colors that ring computes white, the colour of the pane's borders, not the highlight colour the button's own ring gets, and only the bottom edge could be told apart from the scrollbar. Not fixed.
3. **A zoomed picture slightly narrower than the pane scrolls sideways.** `small.png` at 400 px in a 415 px pane has a scroll width of 424 (the body's padding). Cosmetic. Not fixed.
4. **A redrawn terminal holds the visible screen only.** After a reload with more than 8 MB of output, the lines above the screen are gone. The fix doesn't change this.
5. **R on a zoomed picture draws a box larger than the pane** (1200x500 px in a 403 px wide pane for `big.png`), since its size is a share of the picture. Its side edges are out of view until moved or resized. Not fixed.

## Second part: the zoom fixes, and #745 reproduced

- Date: 2026-12-29, from about 08:25 local time.
- Build: the same branch at 6334e1c6, scratch `lc-740-2`, driven as above. The terminals were made taller by raising the emulated viewport from 1600x600 to 1600x900, which the Sidebar Shell's height follows. Terminal sizes and replay times came from logpoints in `TerminalView.tsx` and the xterm buffer.

### #743 after 6334e1c6

| Check | Result |
| --- | --- |
| Focus ring on all four edges, fitted and zoomed and scrolled to the middle, dark and forced colors | Pass, by pixels on every edge: the theme's focus colour, and `rgb(26,235,255)` in forced colors. |
| A zoomed small picture doesn't scroll sideways | Pass. `small.png` at 400x300: scroll width 415 in 415. |
| R on zoomed `big.png` | Pass. A 166x200 px box wholly in view; the saved crop is 166x200 with 0 of 33200 pixels different from the source. |
| R on a fitted picture | Pass. 40% by 25%, at 30% across and 38% down, as before. |
| Click zooms and zooms back, spot stays, wheel scrolls, drag doesn't zoom | Pass. Real CDP events; the spot was off by under 0.5 px; drags fitted and zoomed changed nothing. |

Findings 1, 2, 3 and 5 above are fixed.

### #745: reproduced

Each run printed 45 numbered lines and two short `echo` commands in the Sidebar Shell at 36 columns by 8 rows, then made it taller (36x14). While the terminal stayed mounted, every line was right.

| Then | Replayed at | What was wrong |
| --- | --- | --- |
| Fold and open | 36x14 | Lines 41 to 45, both commands and their output: overwritten or gone (`line 41 of the list         echo short-two2 of the list         echo sho`). The buffer had 48 rows, not 58. A third command typed afterwards printed over the prompt's own row. |
| Sidebar to the rail and back | 36x14 | The same: lines 41 to 45 and both commands. A further command again printed over the prompt. |
| "Open as a terminal" | 183x49 | Lines 7 to 10 wrong (lines 7 and 8 overwritten by the two commands' text, `short-two the list`, then the prompt where lines 9 and 10 were). After one more command, lines 7 to 12. |

- The grid is already fitted when the replay starts (36x14 for the remade Sidebar Shell, 183x49 for the opened terminal), not 80x24. The new Sidebar Shell that appears after "open as a terminal" also got its first output at 36x14.
- Screenshots: `745-fold-open.png`, `745-after-command.png`, `745-rail.png`, `745-open-as-terminal.png`.

### An ordinary tab

A tab that was never the Sidebar Shell, the same lines at 183x49: selecting another tab and back, opening and closing the side pane (89 and 183 columns), and maximizing the Files panel and back left all 45 lines and both commands intact, with nothing overlapping.

One thing seen there: after the side pane opened, the live prompt's line, where the cursor was, was cut at `...\lc-740-2\home` (the rest, `\StackADE\proj>`, was gone) and stayed cut after the terminal was wide again (`745-ordinary-tab.png`). Not followed up.

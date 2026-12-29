/**
 * A full-screen program's text stays where it is when the terminal loses rows.
 *
 * When rows go, xterm 6.0 keeps the cursor's row on the screen: it drops empty rows below the cursor, and once the cursor is
 * on the last row it drops rows from the top instead. For a shell that is right, the top rows scroll into the history. A
 * full-screen program (the alternate screen: Codex, vim, less) has no history and draws from the top, and many park the
 * cursor on the last row, so everything moves up a row and comes back when the program repaints, about three frames later:
 * the text jumps while a window edge moves. Before a fit that loses rows, the terminal moves that screen's cursor onto the
 * new last row, where xterm puts it anyway, so xterm drops the rows from the bottom (PLAN §9, 6q-0 decision 10;
 * docs/research/2026-11-09-resize-fixes-live-check.md).
 *
 * And its rows stay right when the terminal lost rows before the program started (#753). That screen holds as many lines as the
 * terminal has rows, no more, but xterm 6.0 lowers that maximum only while the screen has lines, and it has none while no
 * full-screen program runs. A program started later then builds up hidden rows as it scrolls, and once the terminal grows its
 * rows go wrong, or xterm throws while it parses and shows nothing more. So the maximum is set after every resize.
 *
 * The shell's screen under the program is kept right too, on Windows (#751). ConPTY gives it the last size alone, once the program
 * is left. xterm gives it every size, and told that it runs in ConPTY it brings no row back when one is larger. So a terminal that
 * lost rows and got them again meanwhile would have the shell's prompt far above the place where the next key is drawn.
 *
 * The cursors and the lines are xterm's private `_core._bufferService.buffers`, `.alt.y`, `.normal.lines` and so on, which any
 * xterm release can rename. `keepFullScreenTop`, `limitEmptyFullScreen` and `keepShellRows` answer false then, the terminal fits as
 * xterm does alone, and topAnchor.test.ts, which runs the installed xterm, fails on the upgrade.
 */

type Size = { cols: number; rows: number };
type Shell = { y: number; ybase: number; ydisp: number };
type Private = {
  rows?: number;
  options?: { windowsPty?: { backend?: string } };
  buffer?: { active?: { type?: string }; onBufferChange?: (heard: () => void) => { dispose(): void } };
  _core?: {
    _bufferService?: {
      buffers?: {
        alt?: { y?: unknown; lines?: { length?: unknown; maxLength?: unknown } };
        normal?: { [K in keyof Shell]?: unknown } & { lines?: { pop?: unknown } };
      };
    };
  };
};
/** The shell's screen, when everything `keepShellRows` changes is still there. */
const isShell = (screen: unknown): screen is Shell & { lines: { pop(): unknown } } => {
  const s = screen as { [K in keyof Shell]?: unknown } & { lines?: { pop?: unknown } } | undefined;
  return typeof s?.y === "number" && typeof s.ybase === "number" && typeof s.ydisp === "number" && typeof s.lines?.pop === "function";
};

/**
 * Call just before a resize to `next`. Answers false only when the anchor was needed and xterm's private cursor is gone.
 * A shell's screen, a resize that loses no rows and a size that can't be measured are left alone.
 */
export function keepFullScreenTop(term: unknown, next: Size | undefined): boolean {
  const t = term as Private | null;
  if (!next || !Number.isFinite(next.cols) || !(next.rows >= 1) || typeof t?.rows !== "number" || next.rows >= t.rows) return true;
  if (t.buffer?.active?.type !== "alternate") return true;
  const screen = t._core?._bufferService?.buffers?.alt;
  if (!screen || typeof screen.y !== "number") return false;
  if (screen.y > next.rows - 1) screen.y = next.rows - 1;
  return true;
}

/**
 * Call just after a resize. While no full-screen program runs, its empty screen gets the maximum that goes with the rows; xterm
 * does it itself for one that has lines. Answers false when xterm's private lines are gone.
 */
export function limitEmptyFullScreen(term: unknown): boolean {
  const t = term as Private | null;
  const lines = t?._core?._bufferService?.buffers?.alt?.lines;
  if (!lines || typeof t?.rows !== "number" || typeof lines.length !== "number" || typeof lines.maxLength !== "number") return false;
  // Reflect.set answers false where an assignment would throw, for an xterm that no longer lets the maximum be set.
  return lines.length > 0 || Reflect.set(lines, "maxLength", t.rows);
}

/** For each terminal, the shell's rows that went into the history under the full-screen program that runs now. */
const wentUnder = new WeakMap<object, number>();

/**
 * Call just before a resize, and what it answers just after. While a full-screen program runs on Windows, the shell's screen under
 * it gets rows back as far as they went since the program started. It answers false when xterm's private lines are gone.
 */
export function keepShellRows(term: unknown): () => boolean {
  const t = term as Private | null;
  // Without `windowsPty` (windowsPty.ts) xterm brings the rows back by itself.
  if (t?.buffer?.active?.type !== "alternate" || t.options?.windowsPty?.backend === undefined) return () => true;
  const { rows = 0, buffer } = t;
  const shell = t._core?._bufferService?.buffers?.normal;
  if (!isShell(shell)) return () => false;
  const cursor = shell.y;
  return () => {
    const next = t.rows ?? 0;
    if (next < rows) {
      // Those below the cursor are empty and just go; each one more takes the top one.
      const went = cursor - (next - 1);
      if (went <= 0) return true;
      if (!wentUnder.has(t)) {
        // The next screen that is shown is the shell's, or a new terminal's.
        const left = buffer.onBufferChange?.(() => {
          wentUnder.delete(t);
          left?.dispose();
        });
      }
      wentUnder.set(t, (wentUnder.get(t) ?? 0) + went);
    } else if (next > rows) {
      const went = wentUnder.get(t) ?? 0;
      // xterm has added as many empty rows below the cursor.
      const back = Math.min(went, next - rows, shell.ybase, next - 1 - shell.y);
      if (back <= 0) return true;
      for (let i = 0; i < back; i++) shell.lines.pop();
      shell.ybase -= back;
      shell.ydisp = Math.max(shell.ydisp - back, 0);
      shell.y += back;
      wentUnder.set(t, went - back);
    }
    return true;
  };
}

/** Runs `resize`, which takes the terminal to `next`, and keeps a full-screen program's screen and the shell's under it right. */
function topAnchored(term: unknown, next: Size | undefined, resize: () => void, missing: () => void): void {
  const anchored = keepFullScreenTop(term, next);
  const giveBack = keepShellRows(term);
  resize();
  const given = giveBack();
  const limited = limitEmptyFullScreen(term);
  if (!anchored || !given || !limited) missing();
}

/**
 * A fit that keeps a full-screen program's screen right. The fit addon measures again inside its own fit, so only a full-screen
 * program pays for the second measurement; a shell is fitted as before.
 */
export function topAnchoredFit(term: unknown, fit: { proposeDimensions(): Size | undefined; fit(): void }, missing: () => void = reportMissingAnchor): () => void {
  return () => {
    const fullScreen = (term as Private | null)?.buffer?.active?.type === "alternate";
    topAnchored(term, fullScreen ? fit.proposeDimensions() : undefined, () => fit.fit(), missing);
  };
}

/** A resize to a known size (sizedReplay.ts), with the same care for a full-screen program's screen. */
export function topAnchoredResize(term: { resize(cols: number, rows: number): void }, next: Size, missing: () => void = reportMissingAnchor): void {
  topAnchored(term, next, () => term.resize(next.cols, next.rows), missing);
}

let reported = false;

/** Says, once per page load, that a private cursor or the private lines are gone. */
export function reportMissingAnchor(log: (message: string) => void = console.error): void {
  if (reported) return;
  reported = true;
  log(
    "StackADE: xterm no longer has BufferService.buffers.alt.y or its lines, or those of the shell's screen; a full-screen program's text may jump while the terminal loses rows, its rows may go wrong after the terminal grows, and the prompt may be out of place once it is left.",
  );
}

/** For tests: forget that something missing was reported. */
export function resetMissingAnchorReport(): void {
  reported = false;
}

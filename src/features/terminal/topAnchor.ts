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
 * The cursor and the lines are xterm's private `_core._bufferService.buffers.alt.y` and `.lines`, which any xterm release can
 * rename. `keepFullScreenTop` and `limitEmptyFullScreen` answer false then, the terminal fits as xterm does alone, and
 * topAnchor.test.ts, which runs the installed xterm, fails on the upgrade.
 */

type Size = { cols: number; rows: number };
type Private = {
  rows?: number;
  buffer?: { active?: { type?: string } };
  _core?: { _bufferService?: { buffers?: { alt?: { y?: unknown; lines?: { length?: unknown; maxLength?: unknown } } } } };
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

/**
 * A fit that keeps a full-screen program's screen right: anchored first, for the size the fit addon is about to set, and limited
 * after. The addon measures again inside its own fit, so only a full-screen program pays for the second measurement; a shell is
 * fitted as before.
 */
export function topAnchoredFit(term: unknown, fit: { proposeDimensions(): Size | undefined; fit(): void }, missing: () => void = reportMissingAnchor): () => void {
  return () => {
    const fullScreen = (term as Private | null)?.buffer?.active?.type === "alternate";
    const anchored = !fullScreen || keepFullScreenTop(term, fit.proposeDimensions());
    fit.fit();
    const limited = limitEmptyFullScreen(term);
    if (!anchored || !limited) missing();
  };
}

/** A resize to a known size (sizedReplay.ts), with the same care for a full-screen program's screen. */
export function topAnchoredResize(term: { resize(cols: number, rows: number): void }, next: Size, missing: () => void = reportMissingAnchor): void {
  const anchored = keepFullScreenTop(term, next);
  term.resize(next.cols, next.rows);
  const limited = limitEmptyFullScreen(term);
  if (!anchored || !limited) missing();
}

let reported = false;

/** Says, once per page load, that the private cursor or the private lines are gone. */
export function reportMissingAnchor(log: (message: string) => void = console.error): void {
  if (reported) return;
  reported = true;
  log(
    "StackADE: xterm no longer has BufferService.buffers.alt.y or its lines; a full-screen program's text may jump while the terminal loses rows, and its rows may go wrong after the terminal grows.",
  );
}

/** For tests: forget that something missing was reported. */
export function resetMissingAnchorReport(): void {
  reported = false;
}

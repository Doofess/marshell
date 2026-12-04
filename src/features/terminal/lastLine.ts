/** What `atLastLine` reads of an xterm buffer (`term.buffer.active`). */
export type LastLineBuffer = { readonly type: "normal" | "alternate"; readonly viewportY: number; readonly baseY: number };

/**
 * Whether a terminal shows its last line: its viewport is at the bottom of its buffer, or it is on the alternate screen, which has
 * no history to scroll (spec #284, "Last line"). A terminal scrolled up in its history doesn't count as seen.
 */
export const atLastLine = (b: LastLineBuffer): boolean => b.type === "alternate" || b.viewportY >= b.baseY;

type Listen = (fn: () => void) => { dispose(): void };

/** What `trackLastLine` reads of an xterm `Terminal`. */
export type LastLineTerminal = {
  readonly buffer: { readonly active: LastLineBuffer; onBufferChange: Listen };
  onScroll: Listen;
  onResize: Listen;
  onWriteParsed: Listen;
};

/**
 * Follows whether a terminal shows its last line and calls `onChange` each time that flips. xterm's scroll event covers a person
 * scrolling and output scrolling the viewport; the buffer switch covers the alternate screen; a parsed write covers a reset or a
 * clear; a resize covers the reflow.
 */
export function trackLastLine(term: LastLineTerminal, onChange: (atLast: boolean) => void): { current(): boolean; dispose(): void } {
  let last = atLastLine(term.buffer.active);
  const check = () => {
    const now = atLastLine(term.buffer.active);
    if (now === last) return;
    last = now;
    onChange(now);
  };
  const subs = [term.onScroll(check), term.buffer.onBufferChange(check), term.onResize(check), term.onWriteParsed(check)];
  return {
    current: () => last,
    dispose: () => subs.forEach((s) => s.dispose()),
  };
}

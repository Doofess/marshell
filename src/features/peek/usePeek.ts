import { spokenLabel } from "../sidebar/labels";
import { useRef, useState } from "react";

/** The height Peek is kept inside the window for, and the gap it keeps from the window's edge. */
export const PEEK_HEIGHT = 320;
const EDGE = 8;

export const peekName = (row: { project: string; name: string; twin?: { index: number; of: number } }) => `Peek: ${spokenLabel(row)}`;

/** The top edge for a popover `height` tall that wants to start at `top`, kept inside a window `viewH` tall. */
export const clampTop = (top: number, viewH: number, height: number) => Math.max(EDGE, Math.min(top, viewH - height - EDGE));

/**
 * The row menu's Peek item: the row takes focus first, so focus is never left on the page while the screen is read (a read that
 * hangs, or no reader, leaves the user on the row, where Esc still works); Peek takes focus from the row when it shows.
 */
export function peekFromMenu(rowEl: HTMLElement | null | undefined, canRead: boolean, open: (el: HTMLElement) => void) {
  if (!rowEl) return;
  rowEl.focus();
  if (canRead) open(rowEl);
}

/**
 * What a row is given for Peek (its Space key): nothing when the window has no reader, or when `canPeek` says this row's screen
 * can't be read (an ended tab), so Space does nothing there, as the row menu has no Peek item. Without `canPeek`, every row can.
 */
export function rowPeek(
  readScreen: ((id: string) => Promise<string[]>) | undefined,
  canPeek: ((id: string) => boolean) | undefined,
  id: string,
  open: (id: string, el: HTMLElement) => void,
): { onOpen: (el: HTMLElement) => void } | undefined {
  if (!readScreen || canPeek?.(id) === false) return undefined;
  return { onOpen: (el) => open(id, el) };
}

export type PeekState = {
  id: string;
  rows: string[] | null;
  failed: boolean;
  at: { x: number; y: number };
};

/**
 * Which session's Peek is open and what it read. It opens from Space on a focused row or from the row menu's Peek item, never from
 * a hover, so it has no timers. `read` gives a session's last rows.
 */
export function usePeek(read: ((id: string) => Promise<string[]>) | undefined) {
  const [state, setState] = useState<PeekState | null>(null);
  const seq = useRef(0);
  const readRef = useRef(read);
  readRef.current = read;

  /** Opens Peek for a session, beside its row element `el`. */
  const open = (id: string, el: HTMLElement) => {
    const reader = readRef.current;
    if (!reader) return;
    const box = el.getBoundingClientRect();
    const at = { x: box.right + EDGE, y: clampTop(box.top, window.innerHeight, PEEK_HEIGHT) };
    const mine = ++seq.current;
    setState({ id, rows: null, failed: false, at });
    reader(id).then(
      (rows) => mine === seq.current && setState((s) => (s ? { ...s, rows } : s)),
      () => mine === seq.current && setState((s) => (s ? { ...s, failed: true } : s)),
    );
  };

  const close = () => {
    seq.current++;
    setState(null);
  };

  return { state, open, close };
}

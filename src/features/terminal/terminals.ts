import type { OutputBuffer } from "../preview/outputPaths";

/** What a live terminal gives the rest of the app: its output buffer, whether it shows its last line (lastLine.ts), and a way to go there. */
export type TerminalHandle = {
  buffer(): OutputBuffer;
  atLastLine(): boolean;
  scrollToLastLine(): void;
};

/**
 * Each live terminal, by tab id, for what reads a terminal from outside its view: quick open's "Seen in output", the on-screen report
 * (whether the terminal shows its last line), and Next unread's arrival (scroll it there).
 */
const terminals = new Map<string, TerminalHandle>();
const listeners = new Set<(tab: string) => void>();
const notify = (tab: string) => listeners.forEach((fn) => fn(tab));

/**
 * Registers a terminal. `changed` tells subscribers its last-line state flipped; `unregister` removes it. Both do nothing once a
 * newer terminal for the tab has taken the place, so an older one going away never speaks for the newer.
 */
export function registerTerminal(tab: string, handle: TerminalHandle): { changed(): void; unregister(): void } {
  terminals.set(tab, handle);
  notify(tab);
  const current = () => terminals.get(tab) === handle;
  return {
    changed: () => {
      if (current()) notify(tab);
    },
    unregister: () => {
      if (!current()) return;
      terminals.delete(tab);
      notify(tab);
    },
  };
}

export const terminalBuffer = (tab: string): OutputBuffer | null => terminals.get(tab)?.buffer() ?? null;

/** Whether the tab's terminal shows its last line (the bottom of its buffer, or the alternate screen), or null when the tab has no terminal. */
export const terminalAtLastLine = (tab: string): boolean | null => terminals.get(tab)?.atLastLine() ?? null;

/**
 * Hears the tab whose last-line state may have changed: a terminal registered, flipped, or went away. Read the new state with
 * `terminalAtLastLine`; the pair fits `useSyncExternalStore`. Returns the way to stop listening.
 */
export function subscribeLastLine(listener: (tab: string) => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/**
 * Scrolls the tab's terminal to its last line; false when the tab has no terminal. xterm may scroll on a later frame, so the new
 * state arrives through `subscribeLastLine`, not by reading `terminalAtLastLine` straight after.
 */
export function scrollToLastLine(tab: string): boolean {
  const handle = terminals.get(tab);
  if (!handle) return false;
  handle.scrollToLastLine();
  return true;
}

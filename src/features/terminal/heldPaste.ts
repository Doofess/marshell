import type { Terminal } from "@xterm/xterm";

// Several lines pasted at PowerShell's own prompt wait on its input line for the person's Enter (#603). PowerShell never asks for
// bracketed paste, so xterm's own paste would send each line break as Enter and run the lines.

/**
 * Shift+Enter as a press and a release in ConPTY's win32-input-mode (virtual key; scan code; character; down; shift state;
 * repeat), which no plain VT key says. PSReadLine adds a line on it. A program that isn't PSReadLine reads an Enter, so a wrong
 * or late offer is no worse than the ordinary paste.
 */
const SHIFT_ENTER = "\x1b[13;28;13;1;16;1_\x1b[13;28;13;0;16;1_";

/** The shell's own prompt and command marks, with the nonce of its tab (marshell.ps1). */
const MARK = /^([ACD]);(?:.*;)?([0-9a-f]{32})$/;
/** marshell.ps1's word that PSReadLine reads the keys from here on and Shift+Enter adds a line. */
const OFFER = /^P;MarshellAddLine=1;([0-9a-f]{32})$/;

/** Whether the shell's line editor reads now and takes several lines; `reset` when the core sends the screen anew, without its marks. */
export type HeldLines = { ready(): boolean; reset(): void; dispose(): void };

/** Follows the shell's offer to hold lines: from the offer until the line it read ends, by a command's start (C) or the next prompt (D). */
export function trackHeldLines(term: Pick<Terminal, "parser" | "modes">): HeldLines {
  // The first mark in the output is the tab's own shell's, before any program it runs. Guard: a mark with another nonce is a
  // remote shell's or a printed file's, and says nothing about what is in front here.
  let nonce: string | null = null;
  let offered = false;
  // Bracketed paste was already on when PSReadLine began to read: a killed program left it on, since PSReadLine never asks for it.
  let leftOn = false;
  const osc = term.parser.registerOscHandler(633, (data) => {
    const mark = MARK.exec(data);
    if (mark) {
      nonce ??= mark[2]!;
      // An A alone changes nothing: a prompt drawn again while the line is read (Ctrl+L) sends no D.
      if (mark[2] === nonce && mark[1] !== "A") offered = false;
    } else if (nonce !== null && OFFER.exec(data)?.[1] === nonce) {
      offered = true;
      leftOn = term.modes.bracketedPasteMode;
    }
    // Other handlers still see the sequence.
    return false;
  });
  return {
    // Bracketed paste asked for since the offer is a program's that a key of the prompt started (fzf): it gets its brackets.
    ready: () => offered && (leftOn || !term.modes.bracketedPasteMode),
    reset: () => {
      nonce = null;
      offered = false;
    },
    dispose: () => osc.dispose(),
  };
}

/**
 * The keys that put `text` on PSReadLine's line. A tab is four spaces, as in PSReadLine's own paste: a typed Tab completes a word.
 * Guard: every other control character is dropped, since each would be a key and could run a line (an Enter record, Ctrl+O).
 */
const heldKeys = (text: string): string =>
  text
    .replace(/\t/g, "    ")
    .replace(/[\x00-\x09\x0b\x0c\x0e-\x1f\x7f-\x9f]/g, "")
    .replace(/\r\n?|\n/g, SHIFT_ENTER);

type PasteEvent = { clipboardData: Pick<DataTransfer, "getData"> | null; preventDefault(): void; stopPropagation(): void };

/**
 * Takes a paste of several lines where the shell holds them: true when xterm must not hear it. Every other paste is left as it is.
 * Sent as typing is, so a paused tab blocks it and an administrator tab gets it on its own path. It adds no Enter.
 */
export function takeHeldPaste(e: PasteEvent, term: Pick<Terminal, "input">, lines: HeldLines): boolean {
  const text = e.clipboardData?.getData("text/plain") ?? "";
  if (!/[\r\n]/.test(text) || !lines.ready()) return false;
  e.preventDefault();
  e.stopPropagation();
  term.input(heldKeys(text));
  return true;
}

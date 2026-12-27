import type { Terminal } from "@xterm/xterm";

// Several lines pasted at PowerShell's own prompt wait on its input line for the person's Enter (#603). PowerShell never asks for
// bracketed paste, so xterm's own paste would send each line break as Enter and run the lines.

/**
 * The line break of a held paste: U+FDD0, a noncharacter no text has, which marshell.ps1 binds to PSReadLine's "add a line".
 * Guard: never a key's escape sequence. ConPTY gives no program a lone Esc again once it has read a win32 key record, and it cuts
 * any other sequence that falls on the edge of a 4096-byte read into an Esc, which empties the line, and text. One character
 * arrives whole. A program that isn't at PSReadLine's prompt, which only a wrong or late offer sends it to, gets the lines as one,
 * with this character between them, and no Enter.
 */
const ADD_LINE = String.fromCharCode(0xfdd0);

/** The core closes a terminal's socket on a longer message (`MAX_MESSAGE` in crates/core/src/server/pty_ws.rs); its first byte is the kind. */
const MAX_INPUT_BYTES = 2 ** 20 - 1;

/** The shell's own prompt and command marks, with the nonce of its tab (marshell.ps1). */
const MARK = /^([ACD]);(?:.*;)?([0-9a-f]{32})$/;
/** marshell.ps1's word that PSReadLine reads the keys from here on and ADD_LINE adds a line. */
const OFFER = /^P;MarshellAddLine=1;([0-9a-f]{32})$/;

/** Whether the shell's line editor reads now and takes several lines; `reset` when the core sends the screen anew, without its marks. */
export type HeldLines = { ready(): boolean; reset(): void; dispose(): void };

/** Follows the shell's offer to hold lines: from the offer until the line it read ends, by a command's start (C) or the next prompt (D). */
export function trackHeldLines(term: Pick<Terminal, "parser" | "modes">): HeldLines {
  // The first mark in the output is the tab's own shell's, before any program it runs. Guard: a mark with another nonce is a
  // remote shell's or a printed file's, and says nothing about what is in front here. Known limit: where no shell has marked
  // anything yet (cmd, a harness the tab was launched as, a window reloaded after 8 MB of output), a program's mark is first.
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
    // The nonce stays: a terminal shows one shell from start to exit, and a program's mark may be the first after the reset.
    reset: () => {
      offered = false;
    },
    dispose: () => osc.dispose(),
  };
}

/**
 * The keys that put `text` on PSReadLine's line. A tab is four spaces, as in PSReadLine's own paste: a typed Tab completes a word.
 * Guard: every other control character is dropped, since each would be a key and could run a line (an Enter record, Ctrl+O), and so is an
 * ADD_LINE of the text's own, which would add a line it doesn't have.
 */
const heldKeys = (text: string): string =>
  text
    .replace(/\t/g, "    ")
    .replace(/[\x00-\x09\x0b\x0c\x0e-\x1f\x7f-\x9f\ufdd0]/g, "")
    .replace(/\r\n?|\n/g, ADD_LINE);

type PasteEvent = { clipboardData: Pick<DataTransfer, "getData"> | null; preventDefault(): void; stopPropagation(): void };

/** Sends several lines where the shell holds them: false, and nothing sent, for every paste that is xterm's own. */
function holdText(text: string, term: Pick<Terminal, "input">, lines: HeldLines): boolean {
  if (!/[\r\n]/.test(text) || !lines.ready()) return false;
  const keys = heldKeys(text);
  // Guard: a longer message closes the terminal's connection, and today's paste, one byte a line break, may still fit.
  if (new TextEncoder().encode(keys).length > MAX_INPUT_BYTES) return false;
  term.input(keys);
  return true;
}

/**
 * Takes a paste of several lines where the shell holds them: true when xterm must not hear it. Every other paste is left as it is.
 * Sent as typing is, so a paused tab blocks it and an administrator tab gets it on its own path. It adds no Enter.
 */
export function takeHeldPaste(e: PasteEvent, term: Pick<Terminal, "input">, lines: HeldLines): boolean {
  if (!holdText(e.clipboardData?.getData("text/plain") ?? "", term, lines)) return false;
  e.preventDefault();
  e.stopPropagation();
  return true;
}

/** Pastes `text` as Ctrl+V does, for a paste the browser gives no event for (rightClickPaste.ts). */
export function pasteText(text: string, term: Pick<Terminal, "input" | "paste">, lines: HeldLines): void {
  if (!holdText(text, term, lines)) term.paste(text);
}

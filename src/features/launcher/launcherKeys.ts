import type { Os } from "../../lib/keymap";
import { pickByLetter } from "./filter";
/** Where the launcher's highlighted option is being moved: the folder field (a text input), or the shell, agent or mode dropdown. */
export type OpenList = "shells" | "agents" | "modes" | "folder";

/**
 * The keys that move the highlighted option. In the folder field Left and Right belong to the caret, so a typo in the
 * query can be fixed; only the shell, agent and mode dropdowns, which have no caret, use all four arrows.
 */
export function listNavKeys(open: OpenList | null): readonly string[] {
  if (open === "shells" || open === "agents" || open === "modes") return ["ArrowDown", "ArrowUp", "ArrowRight", "ArrowLeft"];
  if (open === "folder") return ["ArrowDown", "ArrowUp"];
  return [];
}

/** The next highlighted index for an arrow key, wrapping, and recovering from a stale index. */
export function stepActive(index: number, key: string, size: number): number {
  if (size <= 0) return 0;
  const step = key === "ArrowDown" || key === "ArrowRight" ? 1 : -1;
  const from = Number.isFinite(index) ? Math.min(Math.max(0, Math.floor(index)), size - 1) : 0;
  return (from + step + size) % size;
}

/** Which of the launcher's four dropdowns is open: the folder field when `query` is not null, the shell, agent or mode list. At most one is. */
export type OpenLists = { query: string | null; shellsOpen: boolean; agentsOpen: boolean; modesOpen: boolean };

/** Opens or closes the shell, agent or mode list. The launcher shows one list at a time, so opening one closes the others. */
export function openList(lists: OpenLists, which: "shells" | "agents" | "modes", open: boolean): OpenLists {
  return {
    query: open ? null : lists.query,
    shellsOpen: which === "shells" ? open : open ? false : lists.shellsOpen,
    agentsOpen: which === "agents" ? open : open ? false : lists.agentsOpen,
    modesOpen: which === "modes" ? open : open ? false : lists.modesOpen,
  };
}

/**
 * The mode list can be left open when its chip goes (a shell's answer drops the agent); it would reopen by itself with the next
 * agent. Closes it while there is no mode chip to open; the same object when nothing changes.
 */
export function settleLists(lists: OpenLists, modeChip: boolean): OpenLists {
  return lists.modesOpen && !modeChip ? { ...lists, modesOpen: false } : lists;
}

/** Sets the folder field's text, null to close it. Opening it closes the other lists, which would otherwise come back after a pick. */
export function openFolder(lists: OpenLists, query: string | null): OpenLists {
  return query === null ? { ...lists, query } : { query, shellsOpen: false, agentsOpen: false, modesOpen: false };
}

/**
 * Closing the folder field swaps an input for a button, so the browser drops focus on the page and the sheet's keys (Esc, Enter)
 * stop arriving. True when the folder chip should take focus back: the field just closed and nothing real has focus.
 */
export function focusFellOut({ wasOpen, isOpen, activeIsBody }: { wasOpen: boolean; isOpen: boolean; activeIsBody: boolean }): boolean {
  return wasOpen && !isOpen && activeIsBody;
}

/** The open list, if any: the one Esc closes, and the one Alt+N closes before it moves to Name (its Enter and arrows would act on a list left behind). */
export function listToClose({ folderOpen, shellsOpen, agentsOpen, modesOpen }: { folderOpen: boolean; shellsOpen: boolean; agentsOpen: boolean; modesOpen: boolean }): OpenList | null {
  return folderOpen ? "folder" : shellsOpen ? "shells" : agentsOpen ? "agents" : modesOpen ? "modes" : null;
}

/**
 * Alt+Down opens a chip's dropdown. Enter and Space open it through the button's own click, so they are not handled here; Alt+Down
 * is the key a button leaves alone. Not while the dropdown is already open, where Down moves inside it.
 */
export function opensDropdown(e: { key: string; altKey: boolean; ctrlKey: boolean; metaKey: boolean; shiftKey: boolean }, open: boolean): boolean {
  return !open && e.key === "ArrowDown" && e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey;
}

/** A press outside the open dropdown's host (the chip and its menu) closes it without picking; a press inside it is the chip's or an option's own. */
export function pressOutside(target: unknown, host: { contains(n: unknown): boolean } | null): boolean {
  return host !== null && target !== null && !host.contains(target);
}

/**
 * Focus that moves to a control outside the open dropdown's host (Tab out of it) closes the dropdown, so it never stays open under
 * another control. Focus with no target (the window lost it, or the control was swapped away) closes nothing.
 */
export function focusLeftDrop(related: unknown, host: { contains(n: unknown): boolean } | null): boolean {
  return pressOutside(related, host);
}

/**
 * The open dropdown a key belongs to: the one open, when the key came from inside its host. A key from another control (Enter on
 * Start, with the dropdown left open) is that control's own, so no dropdown is claiming the arrows and Enter.
 */
export function openFor(open: OpenList | null, target: unknown, host: { contains(n: unknown): boolean } | null): OpenList | null {
  return open !== null && pressOutside(target, host) ? null : open;
}

/**
 * The chip whose dropdown just closed takes the focus back when it fell to the page (or to the sheet), so Esc and Enter keep
 * working. Null when focus is on something real, when another dropdown opened in its place, or when none had been open.
 */
export function focusReturn(was: OpenList | null, now: OpenList | null, activeIsBody: boolean): OpenList | null {
  return was !== null && now === null && focusFellOut({ wasOpen: true, isOpen: false, activeIsBody }) ? was : null;
}

/** How long a closing dropdown stays drawn while it shrinks back into its chip: the `--dur-exit` token (tokens.css). */
export const EXIT_MS = 140;

/** Reduced motion closes the dropdown at once: nothing shrinks, so nothing is waited for. */
export function exitDelay(reduced: boolean): number {
  return reduced ? 0 : EXIT_MS;
}

/**
 * Which dropdown is drawn: the open one, or, while it shrinks back into its chip, the one `last` remembers. `last` is the dropdown
 * drawn before, cleared `exitDelay` after the close; with reduced motion nothing shrinks, so a closed dropdown is not drawn at all.
 */
export function menuPresence(open: OpenList | null, last: OpenList | null, reduced: boolean): { shown: OpenList | null; closing: boolean } {
  if (open !== null) return { shown: open, closing: false };
  if (reduced || last === null) return { shown: null, closing: false };
  return { shown: last, closing: true };
}

/** What Esc does, and a press on the dimmed window around the sheet: the confirm view goes back, an open list closes, else the launcher closes. */
export function escapeStep({ confirm, open }: { confirm: boolean; open: OpenList | null }): "back" | OpenList | "close" {
  return confirm ? "back" : (open ?? "close");
}

/**
 * A press on the dimmed window around the sheet: Esc, for the main button only, and not while a start is in flight (a stray press
 * would hide the launcher where that start's failure is shown). preventDefault keeps the focus off the page body meanwhile.
 */
export function backdropPress(e: { button: number; preventDefault: () => void }, busy: boolean, escape: () => void) {
  if (e.button !== 0) return;
  e.preventDefault();
  if (!busy) escape();
}

/**
 * The sheet holds the focus while nothing in it can (the lists still loading, Start disabled): once the prompt is there, or Start is
 * enabled, the focus moves on to it, so typing and Enter work. A sheet that doesn't hold the focus moves nothing.
 */
export function sheetHandoff({ onSheet, prompt, canStart }: { onSheet: boolean; prompt: boolean; canStart: boolean }): "prompt" | "start" | null {
  if (!onSheet) return null;
  return prompt ? "prompt" : canStart ? "start" : null;
}

/**
 * The sheet can hold the focus, so a press on a blank spot in it moves the focus there from the control it was on, and typing would
 * go nowhere. The control the focus left, inside the sheet, gets it back; focus that came from outside (the opening) stays.
 */
export function sheetRefocus<T>(target: unknown, sheet: { contains(n: unknown): boolean }, related: T | null): T | null {
  return target === sheet && related !== null && related !== sheet && sheet.contains(related) ? related : null;
}

/** The letter a focused chip picks by. A held Alt, Ctrl or Meta makes the key a shortcut (Alt+N, Alt+A), never a pick; Shift is a capital. */
export function chipLetter(e: { key: string; altKey: boolean; ctrlKey: boolean; metaKey: boolean }): string | null {
  return e.altKey || e.ctrlKey || e.metaKey ? null : e.key;
}

/**
 * What a letter does on a chip: the choice it picks, and, while the chip's dropdown is open, the row to highlight, which follows the
 * choice so the active row and `aria-activedescendant` never name another option than the one chosen. Null when no label matches.
 * `pick` is false in an open list: the letter is still browsing it, and only Enter or a click settles the choice, so focus stays put.
 */
export function letterPick(labels: string[], current: number, key: string, open: boolean): { choose: number; active: number | null; pick: boolean } | null {
  const choose = pickByLetter(labels, key, current);
  return choose < 0 ? null : { choose, active: open ? choose : null, pick: !open };
}

/** Alt+A, by its physical key so it sits in the same place on every layout: toggles the Administrator chip from anywhere in the sheet. */
export function adminKey(e: { code: string; altKey: boolean; ctrlKey: boolean; metaKey: boolean; shiftKey: boolean }): boolean {
  return e.code === "KeyA" && e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey;
}

/** Alt+A is the chip's key only while the chip works; when it is off (macOS, Linux, a CLI that can't run elevated) the key is left alone, as Option+A is a letter on a Mac. */
export function adminKeyClaimed(e: { code: string; altKey: boolean; ctrlKey: boolean; metaKey: boolean; shiftKey: boolean }, enabled: boolean): boolean {
  return enabled && adminKey(e);
}

/** Alt+N, by its physical key: moves to the Name field from anywhere in the sheet. */
export function nameKey(e: { code: string; altKey: boolean; ctrlKey: boolean; metaKey: boolean; shiftKey: boolean }): boolean {
  return e.code === "KeyN" && e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey;
}

/** Alt+N is the Name field's key except on a Mac, where Option+N is the dead key for a tilde (as Option+A is left alone for the Administrator chip). Tab still reaches the field. */
export function nameKeyClaimed(e: Parameters<typeof nameKey>[0], os: Os): boolean {
  return os !== "mac" && nameKey(e);
}

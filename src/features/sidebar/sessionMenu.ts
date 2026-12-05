import type { MenuItem } from "../../components/ContextMenu/menuKeys";
import { PAUSE_UNAVAILABLE, REOPEN_AS_ADMIN } from "../../lib/adminCopy";
import { MODES } from "../modes/sessionModes";
import { commandById, shortcutLabel, type Os } from "../../lib/keymap";
import { modeLabel } from "../window/SessionHeader";
import type { Mode } from "./types";

export type SessionMenuFacts = {
  /** An agent session has a mode to restart in; a plain shell has none. */
  agent: boolean;
  /** Restarting in another mode will not replace an ended agent's live shell. */
  modeChangeable: boolean;
  resumable: boolean;
  task: boolean;
  /** Running and not paused. */
  pausable: boolean;
  paused: boolean;
  /** The session's banners and sounds are muted. */
  muted: boolean;
  /** A Claude Code session: the only agent whose points can be bookmarked for now. */
  bookmarkable: boolean;
  /** The row has a setup note whose output tab still exists. */
  setupOutput: boolean;
  /** Running as administrator: Resume reads "Reopen as administrator". */
  elevated?: boolean;
  /** A running session that cannot be paused (administrator): Pause is listed disabled, with the reason. */
  pauseUnavailable?: boolean;
  /** The terminal is unread: Mark read is offered. */
  unread?: boolean;
  /** The terminal is read and has a finished turn, and its status isn't limited: Mark unread is offered. */
  markableUnread?: boolean;
  /** The window can read the terminal's screen: Peek is offered. */
  peekable?: boolean;
};

/** The label an Ended elevated row's Resume takes (the button, the row menu and the palette); undefined keeps "Resume". */
export const resumeLabel = (elevated: boolean | undefined): string | undefined => (elevated ? REOPEN_AS_ADMIN : undefined);

/** The items a session row's menu shows. Items that don't apply are left out, never disabled. */
export function sessionMenuItems(facts: SessionMenuFacts, os: Os): MenuItem[] {
  const shortcut = (id: string) => shortcutLabel(commandById(id).binding!, os);
  const items: MenuItem[] = [{ id: "rename", label: "Rename", shortcut: shortcut("rename") }];
  // Space on the focused row opens it too; it is not a keymap command, so its hint is written out.
  if (facts.peekable) items.push({ id: "peek", label: "Peek", shortcut: "Space" });
  // As mail has it: the one that applies, never both.
  if (facts.unread) items.push({ id: "mark-read", label: "Mark read" });
  else if (facts.markableUnread) items.push({ id: "mark-unread", label: "Mark unread" });
  if (facts.resumable) items.push({ id: "resume", label: resumeLabel(facts.elevated) ?? "Resume" });
  // On every agent session, running or not (slice 6h1 decision 11): a running one answers "End the session first." instead of opening.
  if (facts.agent) items.push({ id: "copy-resume", label: "Copy resume command" }, { id: "open-outside", label: "Open in system terminal" });
  if (facts.agent && facts.modeChangeable) items.push({ id: "mode", label: "Mode ▸" });
  if (facts.pausable) items.push({ id: "pause", label: "Pause" });
  if (facts.pauseUnavailable) items.push({ id: "pause", label: "Pause", disabled: PAUSE_UNAVAILABLE });
  if (facts.paused) items.push({ id: "continue", label: "Continue" });
  if (facts.bookmarkable) items.push({ id: "bookmark", label: "Bookmark", shortcut: shortcut("bookmark") });
  items.push(facts.muted ? { id: "unmute", label: "Unmute notifications" } : { id: "mute", label: "Mute notifications" });
  if (facts.setupOutput) items.push({ id: "setup-output", label: "Open setup output" });
  if (facts.task) items.push({ id: "review-task", label: "Review changes", shortcut: shortcut("review-task") });
  items.push({ separator: true }, { id: "close", label: "Close", shortcut: shortcut("close") });
  return items;
}

/**
 * The second menu Mode ▸ opens: the modes the agent offers (the five for an adapter), the one the session started in marked
 * "(current)". The current one stays in the list (the places of the others don't move) and the window leaves it out of the run.
 */
export function modeMenuItems(current: Mode | undefined, offered: readonly Mode[] = MODES): MenuItem[] {
  return MODES.filter((m) => offered.includes(m)).map((m) => ({ id: `mode-${m}`, label: m === current ? `${modeLabel(m)} (current)` : modeLabel(m) }));
}

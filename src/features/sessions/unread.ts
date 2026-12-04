import type { Endpoint } from "../../generated/Endpoint";
import type { SessionInfo } from "../../generated/SessionInfo";
import type { ShellPanelTurns } from "../../generated/ShellPanelTurns";
import type { Turns } from "../../generated/Turns";
import { sessions } from "../../lib/api/sessions";
import { nextUnread } from "../lane/laneLayout";
import type { RowModel } from "../sidebar/types";
import { LIMITED_NOTE } from "./toRow";

/** What the announcer says for Next unread with nowhere to go, and for each Mark command's result (spec #284's copy table). */
export const NOTHING_UNREAD = "Nothing unread";
export const MARKED_ALL_READ = "All terminals marked read.";
export const markedUnread = (name: string): string => `${name} marked unread.`;
export const markedRead = (name: string): string => `${name} marked read.`;
export const COULDNT_MARK_ALL_READ = "Couldn't mark the terminals read.";
export const couldntMark = (name: string, what: "unread" | "read"): string => `Couldn't mark ${name} ${what}.`;

/** A terminal is unread while the core has an oldest unread turn for it. */
export const turnsUnread = (turns: Turns | null | undefined): boolean => turns?.oldest_unread_ms != null;
export const isUnread = (info: Pick<SessionInfo, "turns"> | undefined): boolean => turnsUnread(info?.turns);

/**
 * Whether the row's status is limited: the app is guessing it from output or a prompt's text, not hearing it from the CLI. The
 * row mapper marks that three ways: the glyph "limited", `note` starting "Status limited" (the pty fallback and a limited
 * Needs you), and the core's own `statusNote`.
 */
const limited = (row: Pick<RowModel, "status" | "statusNote" | "note"> | undefined): boolean =>
  row?.status === "limited" || row?.statusNote !== undefined || row?.note?.startsWith(LIMITED_NOTE) === true;

/**
 * Whether Mark unread applies: the terminal has a finished turn, every finished turn has been seen, and its status isn't limited.
 * A plain shell and an agent with no finished turn have no turns to turn back; a limited status is a guess, not the CLI's report.
 */
export function canMarkUnread(info: Pick<SessionInfo, "turns"> | undefined, row: Pick<RowModel, "status" | "statusNote" | "note"> | undefined): boolean {
  return (info?.turns?.finished ?? 0) > 0 && !isUnread(info) && !limited(row);
}

/** Whether any terminal is unread: the list's, and the shell panel's, which is no row but has turns of its own. */
export const anyUnread = (infos: ReadonlyArray<Pick<SessionInfo, "turns">>, shellPanel: ShellPanelTurns | null | undefined): boolean =>
  infos.some(isUnread) || turnsUnread(shellPanel?.turns);

/** The calls Next unread's arrival makes, so the order can be tested: select, focus, then scroll (#286's review). */
export type Arrival = {
  select(tab: string): void;
  /** Runs `then` once the selection has been drawn (the window's next tick), so the focus lands on the terminal that was picked. */
  settle(then: () => void): void;
  focus(): void;
  scrollToLastLine(tab: string): void;
  announce(text: string): void;
  /**
   * Says the terminal's name and its phrase (a switch says only the name). The switch's own announcement stays silent when the terminal is already
   * the selected one (From History), so every arrival says it here, and it is said again even when it repeats the last words.
   */
  arrive(tab: string): void;
};

/**
 * Next unread: goes to the oldest unread terminal of the list (not the one on screen, never the shell panel's) and says
 * "Nothing unread" when there is nowhere to go. The terminal is selected and given the keyboard first, then scrolled to its last
 * line, so the turn is seen. Every arrival says the terminal's name and its phrase, the one already selected included. Returns the tab it went to.
 */
export function goToNextUnread(list: ReadonlyArray<Pick<SessionInfo, "tab_id" | "turns">>, onScreen: string | null, to: Arrival): string | null {
  const next = nextUnread(list, onScreen);
  if (next === null) {
    to.announce(NOTHING_UNREAD);
    return null;
  }
  to.select(next);
  to.arrive(next);
  to.settle(() => {
    to.focus();
    to.scrollToLastLine(next);
  });
  return next;
}

type MarkApi = Pick<typeof sessions, "markUnread" | "markRead" | "markAllRead">;

/**
 * Mark unread or Mark read for one terminal, and Mark all terminals read: asks the core, then announces the result in the copy
 * table's words. A refusal and a failed call say the same "Couldn't mark ...", never the core's own reason.
 */
export async function runMark(
  what: "unread" | "read" | "all",
  target: { endpoint: Endpoint; tab: string; name: string },
  announce: (text: string) => void,
  api: MarkApi = sessions,
): Promise<void> {
  try {
    if (what === "all") {
      await api.markAllRead(target.endpoint);
      return announce(MARKED_ALL_READ);
    }
    const r = what === "unread" ? await api.markUnread(target.endpoint, target.tab) : await api.markRead(target.endpoint, target.tab);
    if (!r.ok) return announce(couldntMark(target.name, what));
    announce(what === "unread" ? markedUnread(target.name) : markedRead(target.name));
  } catch {
    announce(what === "all" ? COULDNT_MARK_ALL_READ : couldntMark(target.name, what));
  }
}

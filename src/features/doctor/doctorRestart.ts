import type { SessionInfo } from "../../generated/SessionInfo";
import type { SessionMode } from "../../generated/SessionMode";
import { lastSegment } from "../sessions/toRow";
import { terminalLabel } from "../sidebar/labels";
import { listNames } from "./report";

export type RestartGo = { tabId: string; label: string; mode: SessionMode; elevated: boolean };

/**
 * Which of the fix's tab ids "Restart them" restarts, each in its current mode. A tab that is no longer open is dropped, silently:
 * its session is gone. A session mid-turn (`midTurn`), one whose restart needs the administrator acknowledgement, and one with no mode
 * to come back in are skipped, and named by project and name for the receipt.
 */
export function planRestarts(tabIds: readonly string[], infos: readonly SessionInfo[], working: (tabId: string) => boolean, needsAck: (info: SessionInfo) => boolean): { go: RestartGo[]; skipped: string[] } {
  const go: RestartGo[] = [];
  const skipped: string[] = [];
  for (const tabId of tabIds) {
    const info = infos.find((i) => i.tab_id === tabId);
    if (!info) continue;
    const label = terminalLabel({ project: lastSegment(info.project), name: info.name });
    if (info.agent === null || info.mode === null || working(tabId) || needsAck(info)) skipped.push(label);
    else go.push({ tabId, label, mode: info.mode, elevated: info.elevated === true });
  }
  return { go, skipped };
}

/** Whether a session's row status says a turn is under way: working, or waiting on the person's approval or answer. */
export const midTurn = (status: string | undefined): boolean => status === "working" || status === "needs-permission" || status === "needs-question";

/** What the receipt says about terminals that were left for the person to restart. */
export function skippedReceipt(names: readonly string[]): string | null {
  if (names.length === 0) return null;
  return names.length === 1 ? `${names[0]} wasn't restarted. Restart it from its terminal.` : `${listNames(names)} weren't restarted. Restart them from their terminals.`;
}

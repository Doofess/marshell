import type { Endpoint } from "../../generated/Endpoint";
import type { HistoryEntry } from "../../generated/HistoryEntry";
import type { HistoryPatch } from "../../generated/HistoryPatch";
import { ApiError } from "../../lib/api/client";
import { history, type Resumed } from "../../lib/api/history";
import type { StartSize } from "../../lib/api/sessions";

/** What a conversation with no title is called. */
export const UNTITLED = "Untitled conversation";

type Target = { agent: string; session_id: string };

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** What a failed request says: the core's words, or the error's. */
export function failureText(e: unknown): string {
  if (e instanceof ApiError) return e.message.trim() || `The core answered ${e.status}.`;
  return e instanceof Error && e.message ? e.message : String(e);
}

/** What a change the core accepted is announced as. A name is announced as the core saved it (`saved` is the entry it returned), since it may have cleared or cut what was typed. */
export function actionAnnouncement(p: HistoryPatch, saved: Pick<HistoryEntry, "named" | "title">): string {
  if (p.name !== undefined) return saved.named && saved.title !== "" ? `Renamed to “${saved.title}”.` : "Name cleared.";
  if (p.pinned !== undefined) return p.pinned ? "Pinned." : "Unpinned.";
  if (p.archived !== undefined) return p.archived ? "Archived." : "Unarchived.";
  return "Tags saved.";
}

/** Where a started conversation goes: the new tab, the core's note when something else than it ran as was started, or the reason it didn't start. */
type StartedTo = { onResumed: (tabId: string) => void; onNote: (text: string) => void; refuse: (text: string) => void };

/** The tab first, then the note: going to the tab closes History, and the note must still be on screen. */
function settle(r: Resumed, to: StartedTo): void {
  if (!r.ok) return to.refuse(r.reason);
  to.onResumed(r.tabId);
  if (r.note !== undefined) to.onNote(r.note);
}

/** Opens the conversation again in a new tab. A refusal or a failure goes to `refuse` in words. */
export async function resumeConversation(endpoint: Endpoint, target: Target, size: StartSize, to: StartedTo): Promise<void> {
  try {
    settle(await history.resume(endpoint, target.agent, target.session_id, size), to);
  } catch (e) {
    to.refuse(`Couldn't resume: ${failureText(e)}`);
  }
}

/** Starts a new Claude conversation from this one in a new tab. A refusal or a failure goes to `refuse` in words. */
export async function forkConversation(endpoint: Endpoint, target: Target, size: StartSize, to: StartedTo): Promise<void> {
  try {
    settle(await history.fork(endpoint, target.agent, target.session_id, size), to);
  } catch (e) {
    to.refuse(`Couldn't fork: ${message(e)}`);
  }
}

/**
 * Deletes Marshell's copy. Once it is gone the conversation closes, focus goes to the list and the list is loaded again; a refusal
 * (running in a tab, copy in progress) or a failure leaves it open and goes to `refuse`.
 */
export async function deleteConversation(
  endpoint: Endpoint,
  target: Target,
  title: string,
  to: { announce: (text: string) => void; closed: () => void; focusList: () => void; refresh: () => void; refuse: (text: string) => void },
): Promise<void> {
  try {
    const r = await history.remove(endpoint, target.agent, target.session_id);
    if (!r.ok) return to.refuse(r.reason);
    to.closed();
    to.focusList();
    to.refresh();
    to.announce(`Deleted Marshell's copy of “${title}”.`);
  } catch (e) {
    to.refuse(`Couldn't delete: ${message(e)}`);
  }
}

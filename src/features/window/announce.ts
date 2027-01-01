import { shouldAnnounce, type AnnounceKind, type AnnounceMode } from "../../components/a11y/announce-policy";
import { plainWait, spokenLabel, statusLabel } from "../sidebar/labels";
import { needsYou } from "../sidebar/pulse";
import { inSentence } from "../sessions/phraseCase";
import type { RowModel } from "../sidebar/types";

/** Which kind of event a status is, for the policy ("only what needs you"). Progress and "working" are never announced. */
export function kindOf(status: RowModel["status"]): AnnounceKind {
  switch (status) {
    case "needs-permission":
      return "request";
    case "needs-question":
      return "question";
    case "error":
      return "stopped";
    case "ended":
      return "ended";
    case "done-unseen":
    case "done-seen":
      return "done";
    default:
      return "progress";
  }
}

/** Codex CLI's two startup questions (#795): permissions, and said in their own words. */
const STARTUP = new Set(["Asks to Trust This Folder", "Hooks Need Review"]);

/** A wait whose announcement is the row's own words: a command's end (#801), a sign-in, or a startup question. */
const saysItsWords = (row: RowModel): boolean => needsYou(row.status) && (plainWait(row) || STARTUP.has(row.phrase));

/**
 * What a screen reader should hear about a session, in the words the prompt line shows. A session that is working, idle or
 * done has nothing to say: only the states that need the user, or stop the session, are worth an interruption.
 */
export function sessionAnnouncement(row: RowModel | null): string {
  if (!row) return "";
  if (saysItsWords(row)) return `${row.name}, ${inSentence(row.phrase)}`;
  if (row.status === "needs-permission") return `${row.name} is waiting for your approval`;
  if (row.status === "needs-question") return `${row.name} has a question`;
  if (row.status === "error") return `${row.name} has stopped`;
  if (row.status === "ended") return `${row.name} has ended`;
  return "";
}

/** What the terminal needs, named as it is away from its row ("billing · pwsh is waiting…"), or "" when it needs nothing. */
function placedNeed(row: RowModel): string {
  const needs = sessionAnnouncement(row);
  if (!needs) return "";
  // A repeated name is read with its place, then the need: "billing · pwsh, 2 of 3, is waiting for your approval".
  const rest = needs.slice(row.name.length);
  if (row.twin) return `${spokenLabel(row)}${rest.startsWith(",") ? "" : ","}${rest}`;
  // The need already names the terminal; the project goes in front of it when there is one.
  return row.project ? `${row.project} · ${needs}` : needs;
}

/** Focus moved to this terminal (or to none): its name, then what it needs if it needs anything. */
export function switchAnnouncement(row: RowModel | null): string {
  if (!row) return "No terminal selected";
  return placedNeed(row) || spokenLabel(row);
}

/**
 * Next unread arrived at this terminal: what a switch says (its name, or what it needs), then the phrase the row shows. Only this
 * arrival says the phrase; an ordinary switch says what `switchAnnouncement` does.
 */
export function arrivalAnnouncement(row: RowModel): string {
  // A wait said in the row's own words has had its phrase.
  const phrase = saysItsWords(row) ? "" : inSentence(row.phrase).replace(/`/g, "");
  return phrase ? `${switchAnnouncement(row)}. ${phrase}` : switchAnnouncement(row);
}

/** "Read the focused session's status": the state and the phrase the row shows. */
export function statusSentence(row: RowModel | null): string {
  if (!row) return "No terminal selected";
  // A recognised harness has no status to read: its name and phrase only.
  const phrase = inSentence(row.phrase);
  return row.status === "none" ? `${spokenLabel(row)}. ${phrase}`.trim() : `${spokenLabel(row)}: ${statusLabel(row.status, plainWait(row))}. ${phrase}`;
}

/** A request can arrive in a session that is not the focused one; when the count of sessions that need you rises, say so. */
export function laneAnnouncement(prev: number | null, count: number): string {
  if (prev === null || count <= prev) return "";
  return count === 1 ? "1 terminal needs you" : `${count} terminals need you`;
}

export type Announced = { key: string; text: string };

/**
 * The window has ONE live region, for the focused session. It announces a change (focus moved, or the focused session
 * started waiting, stopped or ended), never the first render, never progress, and never the same thing twice: an unchanged
 * session returns the previous value itself.
 */
/** A notice for the window's announcer. `navigation` marks the cursor's receipts ("Selected billing · api"). */
export type Notice = { id: number; text: string; navigation?: boolean };

/**
 * A sentence that waits its turn at the window's announcer, for the ear only. A newer one under the same `key` replaces
 * it while it waits. `turn` is asked as it is about to be said: false drops it, true and it starts now. `atOnce` is for a
 * sentence the person's press asked for: it starts now, ahead of what waits, in place of the one waiting under `key`.
 */
export type SayInTurn = (key: string, text: string, turn: () => boolean, atOnce?: boolean) => void;

/** True when a navigation receipt not yet heard arrives with a switch: the receipt already says where focus went. */
export function coveredByNotice(notice: Notice | null | undefined, heardId: number | undefined): boolean {
  return notice?.navigation === true && notice.id !== heardId;
}

export function nextAnnouncement(prev: Announced | null, row: RowModel | null, mode: AnnounceMode = "needs-you"): Announced {
  const state = sessionAnnouncement(row);
  const key = `${row?.id ?? "none"}|${state}`;
  if (prev === null) return { key, text: "" };
  if (prev.key === key) return prev;
  const switched = prev.key.split("|")[0] !== (row?.id ?? "none");
  const kind: AnnounceKind = switched ? (row ? "switched" : "none-selected") : kindOf(row?.status ?? "idle");
  if (!shouldAnnounce(kind, mode)) return { key, text: "" };
  return { key, text: switched ? switchAnnouncement(row) : row ? placedNeed(row) : "" };
}

/**
 * One render of the focused row: the new value to keep, and what to say now. An unchanged session says nothing: its
 * previous text was said when it was new, and saying it again after another notice (a working/idle flip) repeats it.
 */
export function announcementStep(prev: Announced | null, row: RowModel | null, mode: AnnounceMode = "needs-you"): { said: Announced; text: string } {
  const said = nextAnnouncement(prev, row, mode);
  return { said, text: said === prev ? "" : said.text };
}

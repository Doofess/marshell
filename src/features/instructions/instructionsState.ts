import type { AnnounceKind } from "../../components/a11y/announce-policy";
import type { ConfigPreview } from "../../generated/ConfigPreview";
import type { DocScope } from "../../generated/DocScope";
import type { LibraryDoc } from "../../generated/LibraryDoc";
import type { LibraryView } from "../../generated/LibraryView";
import type { ProjectInfo } from "../../generated/ProjectInfo";
import type { StartDir } from "../pane/place";
import { pickProject } from "../settings/projectsDoc";
import type { FormErrors } from "./DocForm";
import type { OpenDoc } from "./DocList";
import { type Draft, draftOf, isDirty, newDraft } from "./instructionsModel";

/** What the person asked for while the draft had unsaved edits; it waits for the answer. */
export type Next = { kind: "open"; scope: DocScope; name: string } | { kind: "new"; scope: DocScope; found: string[] } | { kind: "project"; path: string } | { kind: "close" };

/** The sheet before copies change; `deletes` is the doc a Delete… sheet removes, and is left out of any other. */
export type Review = { title: string; preview: ConfigPreview; busy: boolean; conflict: boolean; deletes?: OpenDoc };

export type State = {
  project: string | null;
  view: LibraryView | null;
  open: OpenDoc | null;
  draft: Draft | null;
  /** The open doc as the view has it, or as it was last read while its folder can't be read; null for a new or a gone one. */
  lastRead: LibraryDoc | null;
  errors: FormErrors;
  busy: boolean;
  /** The bar's line; a `snapshot` is what Undo puts back. */
  status: { text: string; snapshot?: string } | null;
  /** Why the last preview or apply was refused; a view asked after request `at` takes it away, since it may not hold any more. */
  refused: { text: string; at: number } | null;
  asking: Next | null;
  conflict: string | null;
  closed: boolean;
  review: Review | null;
  /** Counts the times the draft's text was replaced from outside the editor; the editor's key, so it remounts on the new text. */
  textRev: number;
  /** Counts the docs the page opened; an answer asked for an earlier one leaves the draft alone. */
  docRev: number;
  /** The number of the request the view came from; an answer to an earlier request is older than the view, and is dropped. */
  at: number;
};

/**
 * `at` numbers the page's requests: a read takes its number when it is asked, and a save when it is answered, since a read
 * asked before that may hold the library as it was. `docRev` is the state's when the request was sent.
 */
export type Action =
  /** A view of the library, read for `project`; one read for another project than the page's is dropped. */
  | { type: "viewLoaded"; view: LibraryView; project: string | null; at: number }
  | { type: "open"; scope: DocScope; name: string }
  | { type: "newDoc"; scope: DocScope }
  | { type: "pickProject"; path: string }
  | { type: "closeAsked" }
  | { type: "discard" }
  | { type: "cancel" }
  | { type: "edit"; draft: Draft }
  | { type: "saveStarted" }
  /** `sent` is the draft as it was when it was saved: any other draft since then holds later typing. */
  | { type: "saved"; view: LibraryView; name: string; project: string | null; at: number; docRev: number; sent: Draft | null }
  | { type: "saveRefused"; message: string; docRev: number }
  | { type: "saveConflict"; docRev: number }
  | { type: "reloaded"; view: LibraryView; project: string | null; at: number; docRev: number }
  | { type: "reviewShown"; title: string; preview: ConfigPreview; deletes?: OpenDoc }
  | { type: "reviewBusy" }
  | { type: "reviewConflict" }
  | { type: "reviewCancelled" }
  /** A preview or an apply was refused; `at` is the page's latest request then. */
  | { type: "refused"; text: string; at: number }
  /** `deleted` is `deletedDoc` when Apply was pressed, the very object: opening or saving a doc makes a new one. */
  | { type: "applied"; snapshot: string; deleted: OpenDoc | null }
  | { type: "undone" };

/** The first project is the one `folder` picks (`pickProject`), when it is a known project; the picker changes it. */
export function initialState(projects: ProjectInfo[], folder: StartDir): State {
  const { selected } = pickProject(projects, folder);
  const known = selected !== null && projects.some((p) => p.path === selected);
  return { project: known ? selected : null, view: null, open: null, draft: null, lastRead: null, errors: {}, busy: false, status: null, refused: null, asking: null, conflict: null, closed: false, review: null, textRev: 0, docRev: 0, at: 0 };
}

export const conflictLine = (name: string) => `${name} changed on disk since you opened it.`;

/** What the announcer says when the core refuses an undo because files changed since the change it would undo. */
export function undoRefusedAnnouncement(paths: readonly string[]): { text: string; kind: AnnounceKind } {
  const files = paths.length === 0 ? "a file" : paths.length === 1 ? paths[0]! : `${paths.slice(0, -1).join(", ")} and ${paths[paths.length - 1]}`;
  return { text: `Nothing was undone: ${files} changed since the fix, so undo would overwrite ${paths.length > 1 ? "them" : "it"}.`, kind: "action-result" };
}

/** The review sheet's title for each preview the page shows. */
export type Sheet = { kind: "review" } | { kind: "delete"; name: string } | { kind: "copy"; takeCopy: boolean };
export function sheetTitle(sheet: Sheet): string {
  if (sheet.kind === "review") return "Update the copies";
  if (sheet.kind === "delete") return `Delete ${sheet.name} and its copies`;
  return sheet.takeCopy ? "Use this copy's text" : "Put the doc's text back";
}

export const findDoc = (view: LibraryView | null, open: OpenDoc | null): LibraryDoc | null => {
  if (view === null || open === null) return null;
  const docs = open.scope === "user" ? view.user_docs : view.project_docs;
  return docs.find((d) => d.doc.name.toLowerCase() === open.name.toLowerCase())?.doc ?? null;
};

/** Unsaved edits. A draft whose doc is gone (`lastRead`) always counts: nothing on disk has its text, emptied or not. */
export const isDirtyNow = (s: State): boolean => s.draft !== null && ((s.open !== null && s.lastRead === null) || isDirty(s.draft, s.lastRead));

/** Why the open doc's folder wasn't read. The view then lists none of its docs, which says nothing about their files. */
const unreadNote = (s: State): string | null => (s.open === null ? null : (s.open.scope === "user" ? s.view?.user_note : s.view?.project_note) ?? null);

/** The line over an open doc whose folder can't be read; null while it can. */
export const unreadLine = (s: State): string | null => (s.draft === null ? null : unreadNote(s));

/** Whether the open doc's file is gone. */
const isGone = (s: State): boolean => s.open !== null && s.draft !== null && s.view !== null && findDoc(s.view, s.open) === null && unreadNote(s) === null;

/** The line over an open doc whose file is gone; null while the file is there. */
export const goneLine = (s: State): string | null => (isGone(s) ? `${s.open!.name}'s file is no longer there. Your edits are still here, and Save writes the file again.` : null);

/**
 * The draft as Save sends it. One whose file is gone goes as a new doc: the core refuses an edit of a doc it can't find.
 * `fresh` is a view just read, for "Save over it": its hash takes the place of the one the draft was read with.
 */
export function draftToSave(s: State, fresh?: LibraryView): Draft | null {
  if (s.draft === null) return null;
  const now = fresh === undefined ? s : { ...s, view: fresh };
  if (isGone(now)) return { ...s.draft, oldName: null, hash: null };
  return fresh === undefined ? s.draft : { ...s.draft, hash: findDoc(fresh, s.open)?.hash ?? s.draft.hash };
}

/** The open doc the sheet on screen deletes, for `applied`; null for any other sheet, or when another doc is open by now. */
export const deletedDoc = (s: State): OpenDoc | null => {
  const d = s.review?.deletes;
  return d !== undefined && s.open !== null && s.open.scope === d.scope && s.open.name.toLowerCase() === d.name.toLowerCase() ? s.open : null;
};

/** Whether Save has anything to send: a new draft always (the core says what it lacks), an open doc only once edited. */
export const saveNeeded = (s: State): boolean => s.open === null || isDirtyNow(s);

/** The field a refused save's sentence belongs under, by what it says; any other sentence sits by the buttons. */
export function fieldOf(message: string): keyof FormErrors {
  if (/^(A doc needs a name|A name |Another doc|A file named )/.test(message)) return "name";
  if (/^A description/.test(message)) return "description";
  if (/\bglob/i.test(message)) return "globs";
  return "save";
}

const clear = { errors: {}, conflict: null, busy: false, refused: null } as const;

function proceed(s: State, next: Next): State {
  const docRev = s.docRev + 1;
  switch (next.kind) {
    case "open": {
      const d = findDoc(s.view, { scope: next.scope, name: next.name });
      return { ...s, ...clear, docRev, asking: null, open: { scope: next.scope, name: d?.name ?? next.name }, draft: d === null ? null : draftOf(d) };
    }
    case "new":
      return { ...s, ...clear, docRev, asking: null, open: null, draft: newDraft(next.scope, next.found) };
    case "project":
      return { ...s, ...clear, docRev, asking: null, project: next.path, view: null, open: null, draft: null, status: null };
    case "close":
      return { ...s, asking: null, closed: true };
  }
}

const ask = (s: State, next: Next): State => (isDirtyNow(s) ? { ...s, asking: next } : proceed(s, next));

/** The refused change's reason beside a view read as request `at`: one asked before the refusal leaves it on the page. */
const refusedStill = (s: State, at: number): State["refused"] => (s.refused !== null && at > s.refused.at ? null : s.refused);

function step(s: State, a: Action): State {
  switch (a.type) {
    case "viewLoaded": {
      // An answer for a project the page has left (or not yet reached) would show another project's docs under this one.
      // An answer older than the view would bring back what a save, a rename or a new file has changed since.
      if (a.project !== s.project || a.at < s.at) return s;
      // A draft with no edits follows the fresh doc; one with edits is left alone.
      const fresh = findDoc(a.view, s.open);
      const follow = s.draft !== null && fresh !== null && !isDirtyNow(s);
      // The open doc is gone from the fresh view (deleted here or outside): nothing is open any more, unless the draft holds
      // unsaved edits, which are then the only copy of what was typed (#845), or its folder can't be read, so the file is
      // there for all the page knows (#848).
      const next = { ...s, view: a.view, at: a.at, draft: follow ? draftOf(fresh) : s.draft, refused: refusedStill(s, a.at) };
      if (s.open !== null && fresh === null && !isDirtyNow(s) && unreadLine(next) === null) return { ...next, open: null, draft: null };
      // A save refused while the folder couldn't be read was refused for that, which is over.
      if (unreadNote(s) !== null && unreadNote(next) === null) next.errors = { ...s.errors, save: undefined };
      // With the file gone there is nothing on disk to reload or save over.
      return isGone(next) ? { ...next, conflict: null } : next;
    }
    case "open":
      return ask(s, { kind: "open", scope: a.scope, name: a.name });
    case "newDoc":
      return ask(s, { kind: "new", scope: a.scope, found: s.view?.found ?? [] });
    case "pickProject":
      return ask(s, { kind: "project", path: a.path });
    case "closeAsked":
      return ask(s, { kind: "close" });
    case "discard":
      return s.asking === null ? s : proceed(s, s.asking);
    case "cancel":
      return { ...s, asking: null };
    case "edit":
      return { ...s, draft: a.draft };
    case "saveStarted":
      return { ...s, busy: true, errors: {}, conflict: null };
    case "saved": {
      if (a.project !== s.project) return s;
      const status = { text: `Saved ${a.name}.` };
      // The page went on to another doc while the save ran: only the view is news to it.
      if (a.docRev !== s.docRev) return { ...step(s, { type: "viewLoaded", view: a.view, project: a.project, at: a.at }), status };
      // A saved doc is found under the name the draft had when it was saved; the page's view is the core's, after the save.
      const open: OpenDoc = { scope: a.sent?.scope ?? "user", name: a.name };
      const d = findDoc(a.view, open);
      // What was typed while the save ran stays, as an edit of the file just written.
      const later = s.draft !== null && (s.draft !== a.sent || d === null);
      const draft = later ? { ...s.draft!, oldName: d?.name ?? a.name, hash: d?.hash ?? s.draft!.hash } : d === null ? null : draftOf(d);
      return { ...s, ...clear, view: a.view, at: a.at, open, draft, status };
    }
    case "saveRefused":
      return a.docRev !== s.docRev ? s : { ...s, busy: false, errors: { [fieldOf(a.message)]: a.message } };
    case "saveConflict":
      return a.docRev !== s.docRev ? s : { ...s, busy: false, conflict: conflictLine(s.draft?.name ?? s.open?.name ?? "The doc") };
    case "reloaded": {
      if (a.project !== s.project || a.at < s.at) return s;
      // Reload gives up the edits of the doc it was asked for, never those of one opened since.
      if (a.docRev !== s.docRev) return step(s, { type: "viewLoaded", view: a.view, project: a.project, at: a.at });
      const d = findDoc(a.view, s.open);
      return { ...s, view: a.view, at: a.at, draft: d === null ? s.draft : draftOf(d), conflict: null, errors: {}, refused: refusedStill(s, a.at) };
    }
    case "reviewShown":
      return { ...s, refused: null, review: { title: a.title, preview: a.preview, busy: false, conflict: false, deletes: a.deletes } };
    case "reviewBusy":
      return s.review === null ? s : { ...s, review: { ...s.review, busy: true } };
    case "reviewConflict":
      return s.review === null ? s : { ...s, review: { ...s.review, busy: false, conflict: true } };
    case "reviewCancelled":
      return { ...s, review: null };
    case "refused":
      return { ...s, refused: { text: a.text, at: a.at } };
    case "applied": {
      const next = { ...s, review: null, refused: null, status: { text: "Copies updated.", snapshot: a.snapshot } };
      // The person deleted this doc, so it closes with its unsaved edits: only a file that goes without them keeps its doc open.
      return a.deleted !== null && s.open === a.deleted ? { ...next, ...clear, docRev: s.docRev + 1, open: null, draft: null } : next;
    }
    case "undone":
      return { ...s, status: { text: "Put back." } };
  }
}

/** `n` with its open doc as last read: a view that couldn't read the folder leaves the one `s` had for the same open doc. */
function withLastRead(s: State, n: State): State {
  const lastRead = findDoc(n.view, n.open) ?? (n.open === s.open && unreadNote(n) !== null ? s.lastRead : null);
  return lastRead === n.lastRead ? n : { ...n, lastRead };
}

/** An edit comes from the form (the editor's own typing too) and never remounts the editor; any other action that changes the draft's text does. */
export function instructionsReducer(s: State, a: Action): State {
  const n = withLastRead(s, step(s, a));
  if (a.type === "edit" || n.draft === null || n.draft.body === s.draft?.body) return n;
  return { ...n, textRev: s.textRev + 1 };
}

/** Ctrl+S saves only with no sheet or unsaved-edits question open over the page. */
export const saveKeyActs = (s: State): boolean => s.review === null && s.asking === null;

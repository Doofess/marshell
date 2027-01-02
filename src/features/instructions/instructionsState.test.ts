import { describe, expect, it } from "vitest";
import type { ConfigPreview } from "../../generated/ConfigPreview";
import type { LibraryDoc } from "../../generated/LibraryDoc";
import type { LibraryView } from "../../generated/LibraryView";
import type { ProjectInfo } from "../../generated/ProjectInfo";
import { draftOf } from "./instructionsModel";
import { type Action, conflictLine, deletedDoc, draftToSave, fieldOf, goneLine, initialState, instructionsReducer, isDirtyNow, saveKeyActs, saveNeeded, sheetTitle, type State, undoRefusedAnnouncement, unreadLine } from "./instructionsState";

const doc = (name: string, body = "text\n"): LibraryDoc => ({ name, scope: "user", path: `~/${name}.md`, description: "d", clis: ["claude"], globs: [], enabled: true, body, hash: "h1" });
const view = (...docs: LibraryDoc[]): LibraryView => ({ user_docs: docs.map((d) => ({ doc: d, rows: [] })), project_docs: [], user_orphans: [], project_orphans: [], out_of_date: 0, changed_outside: 0, found: ["claude"] });
const projects: ProjectInfo[] = [{ path: "C:/dev/app", name: "app", branch: null, last_used_ms: 1 }];
const opened = (): State => {
  let s = initialState(projects, "C:/dev/app");
  s = instructionsReducer(s, { type: "viewLoaded", view: view(doc("Api"), doc("Web")), project: "C:/dev/app", at: 1 });
  return instructionsReducer(s, { type: "open", scope: "user", name: "Api" });
};
const typed = (s: State, body: string): State => instructionsReducer(s, { type: "edit", draft: { ...s.draft!, body } });
const dirty = (s: State): State => typed(s, "changed\n");
/** The answer to a save sent from `from`, as the page's `at`-th request. */
const savedFrom = (from: State, v: LibraryView, name: string, at = 2): Action => ({ type: "saved", view: v, name, project: from.project, at, docRev: from.docRev, sent: from.draft });

describe("the Instructions page's reducer", () => {
  it("starts on the project holding the folder, and on none for an unknown folder", () => {
    expect(initialState(projects, "C:/dev/app/src").project).toBe("C:/dev/app");
    expect(initialState(projects, "C:/elsewhere").project).toBeNull();
  });
  it("starts on the project the core named, and on none where it names none or StackADE doesn't know it (#652)", () => {
    const two: ProjectInfo[] = [...projects, { path: "C:/dev/b", name: "b", branch: null, last_used_ms: 0 }];
    expect(initialState(two, { project: "C:\\dev\\b" }).project).toBe("C:/dev/b");
    expect(initialState(two, null).project).toBeNull();
    // Inside a listed project but not that project: its instructions are another project's.
    expect(initialState(two, { project: "C:/dev/app/inner" }).project).toBeNull();
    expect(initialState(two, undefined).project).toBe("C:/dev/app");
  });
  it("drops a view read for another project than the page's, so a slow first read can't hide the project's docs", () => {
    // The page reads the view before the projects are known (no project), then again on the first project; slice 8a's live
    // check saw the first answer come in last and leave the project showing "No docs yet".
    const s = initialState(projects, "C:/dev/app");
    expect(instructionsReducer(s, { type: "viewLoaded", view: view(doc("Api")), project: null, at: 1 }).view).toBeNull();
    expect(instructionsReducer(s, { type: "viewLoaded", view: view(doc("Api")), project: "C:/dev/app", at: 1 }).view).not.toBeNull();
    const open = opened();
    const stale = instructionsReducer(open, { type: "reloaded", view: view(), project: null, at: 1, docRev: open.docRev });
    expect(stale.view).toBe(open.view);
    expect(stale.open).toEqual(open.open);
  });
  it("opens a doc into a draft", () => {
    const s = opened();
    expect(s.open).toEqual({ scope: "user", name: "Api" });
    expect(s.draft).toEqual(draftOf(doc("Api")));
    expect(isDirtyNow(s)).toBe(false);
  });
  it("asks before opening another doc over unsaved edits, and doesn't switch", () => {
    const s = instructionsReducer(dirty(opened()), { type: "open", scope: "user", name: "Web" });
    expect(s.asking).toEqual({ kind: "open", scope: "user", name: "Web" });
    expect(s.open?.name).toBe("Api");
    expect(s.draft?.body).toBe("changed\n");
  });
  it("opens at once when nothing is unsaved", () => {
    const s = instructionsReducer(opened(), { type: "open", scope: "user", name: "Web" });
    expect(s.asking).toBeNull();
    expect(s.open?.name).toBe("Web");
  });
  it("discard goes on to the doc asked for, and cancel stays", () => {
    const asked = instructionsReducer(dirty(opened()), { type: "open", scope: "user", name: "Web" });
    const gone = instructionsReducer(asked, { type: "discard" });
    expect(gone.asking).toBeNull();
    expect(gone.open?.name).toBe("Web");
    expect(gone.draft).toEqual(draftOf(doc("Web")));
    const stay = instructionsReducer(asked, { type: "cancel" });
    expect(stay.asking).toBeNull();
    expect(stay.open?.name).toBe("Api");
    expect(stay.draft?.body).toBe("changed\n");
  });
  it("closing over unsaved edits asks, and discard closes", () => {
    const asked = instructionsReducer(dirty(opened()), { type: "closeAsked" });
    expect(asked.asking).toEqual({ kind: "close" });
    expect(asked.closed).toBe(false);
    expect(instructionsReducer(asked, { type: "discard" }).closed).toBe(true);
  });
  it("a save conflict sets the conflict line", () => {
    const edited = dirty(opened());
    const s = instructionsReducer(instructionsReducer(edited, { type: "saveStarted" }), { type: "saveConflict", docRev: edited.docRev });
    expect(s.conflict).toBe("Api changed on disk since you opened it.");
    expect(conflictLine("Api")).toBe("Api changed on disk since you opened it.");
    expect(s.busy).toBe(false);
  });
  it("a saved doc takes the view's copy, names itself and says so", () => {
    const saved = { ...doc("Api", "changed\n"), hash: "h2" };
    const edited = dirty(opened());
    const s = instructionsReducer(edited, savedFrom(edited, view(saved, doc("Web")), "Api"));
    expect(s.status).toEqual({ text: "Saved Api." });
    expect(s.draft).toEqual(draftOf(saved));
    expect(isDirtyNow(s)).toBe(false);
  });
  it("a refused save puts its sentence under the field it names", () => {
    expect(fieldOf("A doc needs a name.")).toBe("name");
    expect(fieldOf("Another doc here is named Api.")).toBe("name");
    expect(fieldOf("A description is one line.")).toBe("description");
    expect(fieldOf("/x: a glob is relative to the project, so it can't start with /.")).toBe("globs");
    expect(fieldOf("A file named globals.md is already there.")).toBe("name");
    expect(fieldOf("Something else.")).toBe("save");
    const s = instructionsReducer(opened(), { type: "saveRefused", message: "A doc needs a name.", docRev: opened().docRev });
    expect(s.errors).toEqual({ name: "A doc needs a name." });
  });
  it("an apply sets the Undo status and closes the sheet, and an undo says it put the copies back", () => {
    const preview = { changeset_id: "c", files: [] } as unknown as ConfigPreview;
    let s = instructionsReducer(opened(), { type: "reviewShown", title: "Review", preview });
    expect(s.review?.preview).toBe(preview);
    s = instructionsReducer(s, { type: "applied", snapshot: "snap1", deleted: null });
    expect(s.review).toBeNull();
    expect(s.status).toEqual({ text: "Copies updated.", snapshot: "snap1" });
    s = instructionsReducer(s, { type: "undone" });
    expect(s.status).toEqual({ text: "Put back." });
  });
  it("a conflict on apply keeps the sheet and says so", () => {
    const preview = { changeset_id: "c", files: [] } as unknown as ConfigPreview;
    const s = instructionsReducer(instructionsReducer(opened(), { type: "reviewShown", title: "Review", preview }), { type: "reviewConflict" });
    expect(s.review?.conflict).toBe(true);
  });
});

// #845: a refresh closed the open doc when its file was gone, and dropped what was typed.
describe("an open doc whose file is gone from a fresh view", () => {
  const without = (s: State): State => instructionsReducer(s, { type: "viewLoaded", view: view(doc("Web")), project: "C:/dev/app", at: 1 });
  it("stays open with its unsaved edits", () => {
    const s = without(dirty(opened()));
    expect(s.open).toEqual({ scope: "user", name: "Api" });
    expect(s.draft?.body).toBe("changed\n");
    expect(s.view?.user_docs.map((d) => d.doc.name)).toEqual(["Web"]);
  });
  it("asks before it closes or gives way to another doc, even once every field is emptied", () => {
    const s = without(dirty(opened()));
    expect(instructionsReducer(s, { type: "closeAsked" }).asking).toEqual({ kind: "close" });
    expect(instructionsReducer(s, { type: "open", scope: "user", name: "Web" }).asking).toEqual({ kind: "open", scope: "user", name: "Web" });
    const emptied = instructionsReducer(s, { type: "edit", draft: { ...s.draft!, name: "", description: "", globsText: "", body: "" } });
    expect(isDirtyNow(emptied)).toBe(true);
    expect(without(emptied).open?.name).toBe("Api");
  });
  it("says so, and is saved as a new file", () => {
    const s = without(dirty(opened()));
    expect(goneLine(dirty(opened()))).toBeNull();
    expect(goneLine(s)).toBe("Api's file is no longer there. Your edits are still here, and Save writes the file again.");
    expect(draftToSave(s)).toEqual({ ...s.draft, oldName: null, hash: null });
  });
  it("is saved as an edit again once the file is back, with the hash it was read with", () => {
    const back = instructionsReducer(without(dirty(opened())), { type: "viewLoaded", view: view(doc("Api"), doc("Web")), project: "C:/dev/app", at: 1 });
    expect(goneLine(back)).toBeNull();
    expect(back.draft?.body).toBe("changed\n");
    expect(draftToSave(back)).toMatchObject({ oldName: "Api", hash: "h1" });
  });
  it("drops the conflict line, since there is nothing on disk left to clash with", () => {
    const s = dirty(opened());
    expect(without(instructionsReducer(s, { type: "saveConflict", docRev: s.docRev })).conflict).toBeNull();
  });
  it("keeps the edits, and doesn't call the file gone, when the project can't be read", () => {
    const api: LibraryDoc = { ...doc("Api"), scope: "project" };
    let s = initialState(projects, "C:/dev/app");
    s = instructionsReducer(s, { type: "viewLoaded", view: { ...view(), project_docs: [{ doc: api, rows: [] }] }, project: "C:/dev/app", at: 1 });
    s = dirty(instructionsReducer(s, { type: "open", scope: "project", name: "Api" }));
    s = instructionsReducer(s, { type: "viewLoaded", view: { ...view(), project_note: "Ubuntu isn't running, so this project's docs can't be read." }, project: "C:/dev/app", at: 1 });
    expect(s.draft?.body).toBe("changed\n");
    expect(goneLine(s)).toBeNull();
    expect(draftToSave(s)).toMatchObject({ oldName: "Api", hash: "h1" });
  });
  it("is saved over what a fresh read found: its hash, or a new file when the read no longer holds it", () => {
    const s = dirty(opened());
    expect(draftToSave(s, view({ ...doc("Api"), hash: "h2" }))).toMatchObject({ oldName: "Api", hash: "h2" });
    expect(draftToSave(s, view())).toMatchObject({ oldName: null, hash: null });
  });
  it("closes when nothing is unsaved", () => {
    const s = without(opened());
    expect(s.open).toBeNull();
    expect(s.draft).toBeNull();
  });
});

// #848: a folder that can't be read lists no docs, which says nothing about the open one's file.
describe.each(["user", "project"] as const)("an open doc of a %s folder that can't be read", (scope) => {
  const app = "C:/dev/app";
  const note = "StackADE can't read the folder: access to it is denied.";
  const of = (...docs: LibraryDoc[]): LibraryView => {
    const rows = docs.map((d) => ({ doc: { ...d, scope }, rows: [] }));
    return { ...view(), ...(scope === "user" ? { user_docs: rows } : { project_docs: rows }) };
  };
  const unreadView: LibraryView = { ...view(), ...(scope === "user" ? { user_note: note } : { project_note: note }) };
  const load = (s: State, v: LibraryView, at = 1): State => instructionsReducer(s, { type: "viewLoaded", view: v, project: app, at });
  const openDoc = (): State => instructionsReducer(load(initialState(projects, app), of(doc("Api"), doc("Web"))), { type: "open", scope, name: "Api" });

  it("keeps its unsaved edits under the reason, and is never called gone", () => {
    const s = load(dirty(openDoc()), unreadView);
    expect(s.draft?.body).toBe("changed\n");
    expect(unreadLine(s)).toBe(note);
    expect(goneLine(s)).toBeNull();
    expect(unreadLine(openDoc())).toBeNull();
  });
  it("is saved as the edit it is, never as a new file, over a fresh read too", () => {
    const s = load(dirty(openDoc()), unreadView);
    expect(draftToSave(s)).toMatchObject({ body: "changed\n", oldName: "Api", hash: "h1" });
    expect(draftToSave(dirty(openDoc()), unreadView)).toMatchObject({ oldName: "Api", hash: "h1" });
  });
  it("stays open with nothing unsaved, and closes without asking", () => {
    const s = load(openDoc(), unreadView);
    expect(s.open).toEqual({ scope, name: "Api" });
    expect(s.draft).toEqual(draftOf({ ...doc("Api"), scope }));
    expect(unreadLine(s)).toBe(note);
    expect(isDirtyNow(s)).toBe(false);
    expect(saveNeeded(s)).toBe(false);
    expect(instructionsReducer(s, { type: "closeAsked" }).closed).toBe(true);
    expect(load(s, unreadView).open?.name).toBe("Api");
  });
  it("asks before it closes once it is edited there", () => {
    const s = dirty(load(openDoc(), unreadView));
    expect(isDirtyNow(s)).toBe(true);
    expect(instructionsReducer(s, { type: "closeAsked" }).asking).toEqual({ kind: "close" });
  });
  it("goes on as before once the folder is read again", () => {
    const edited = load(load(dirty(openDoc()), unreadView), of(doc("Api")));
    expect(unreadLine(edited)).toBeNull();
    expect(edited.draft?.body).toBe("changed\n");
    expect(draftToSave(edited)).toMatchObject({ oldName: "Api", hash: "h1" });
    // With nothing unsaved it follows the file, and closes when the file is gone by then.
    const clean = load(openDoc(), unreadView);
    expect(load(clean, of({ ...doc("Api", "teammate\n"), hash: "h2" })).draft?.body).toBe("teammate\n");
    expect(load(clean, of(doc("Web"))).open).toBeNull();
    // An edited one whose file is gone by then is gone as any other.
    expect(goneLine(load(load(dirty(openDoc()), unreadView), of(doc("Web"))))).not.toBeNull();
  });
  it("drops a refused save's reason once the folder is read again, and not before", () => {
    const s = load(dirty(openDoc()), unreadView);
    const refused = instructionsReducer(s, { type: "saveRefused", message: note, docRev: s.docRev });
    expect(load(refused, unreadView).errors).toEqual({ save: note });
    expect(load(refused, of(doc("Api"))).errors).toEqual({});
  });
  it("leaves a doc of the other folder to its own rules", () => {
    const other = scope === "user" ? "project" : "user";
    const both: LibraryView = { ...view(doc("Mine")), project_docs: [{ doc: { ...doc("Mine"), scope: "project" }, rows: [] }] };
    const s = load(dirty(instructionsReducer(load(initialState(projects, app), both), { type: "open", scope: other, name: "Mine" })), unreadView);
    expect(unreadLine(s)).toBeNull();
    expect(goneLine(s)).not.toBeNull();
  });
});

// #845: only a file that goes without the person keeps its doc open; the one they delete here closes.
describe("the person's own Delete…", () => {
  const app = "C:/dev/app";
  const preview = { changeset_id: "c", files: [] } as unknown as ConfigPreview;
  /** The delete's sheet for `name`, with Apply pressed. */
  const applying = (s: State, name = "Api"): State => instructionsReducer(instructionsReducer(s, { type: "reviewShown", title: `Delete ${name} and its copies`, preview, deletes: { scope: "user", name } }), { type: "reviewBusy" });
  const refreshed = (s: State, ...docs: LibraryDoc[]): State => instructionsReducer(s, { type: "viewLoaded", view: view(...docs), project: app, at: 2 });

  it("closes the doc once applied, with its unsaved edits", () => {
    const s = applying(dirty(opened()));
    const r = refreshed(instructionsReducer(s, { type: "applied", snapshot: "snap1", deleted: deletedDoc(s) }), doc("Web"));
    expect(r.open).toBeNull();
    expect(r.draft).toBeNull();
    expect(goneLine(r)).toBeNull();
    expect(r.status).toEqual({ text: "Copies updated.", snapshot: "snap1" });
  });
  it("keeps the draft when it is refused or fails", () => {
    const s = applying(dirty(opened()));
    for (const type of ["reviewConflict", "reviewCancelled"] as const) {
      const r = refreshed(instructionsReducer(s, { type }), doc("Api"), doc("Web"));
      expect(r.open?.name).toBe("Api");
      expect(r.draft?.body).toBe("changed\n");
    }
  });
  it("leaves a doc opened while it was being applied", () => {
    const s = applying(dirty(opened()));
    const web = typed(instructionsReducer(instructionsReducer(instructionsReducer(s, { type: "reviewCancelled" }), { type: "open", scope: "user", name: "Web" }), { type: "discard" }), "typed in Web\n");
    const r = refreshed(instructionsReducer(web, { type: "applied", snapshot: "snap1", deleted: deletedDoc(s) }), doc("Web"));
    expect(r.open?.name).toBe("Web");
    expect(r.draft?.body).toBe("typed in Web\n");
  });
  it("leaves a doc opened before its sheet came up", () => {
    const web = dirty(instructionsReducer(opened(), { type: "open", scope: "user", name: "Web" }));
    const s = applying(web, "Api");
    const r = refreshed(instructionsReducer(s, { type: "applied", snapshot: "snap1", deleted: deletedDoc(s) }), doc("Web"));
    expect(r.open?.name).toBe("Web");
    expect(r.draft?.body).toBe("changed\n");
  });
  it("is undone as before: the doc is listed again, and isn't opened", () => {
    const s = applying(dirty(opened()));
    const gone = refreshed(instructionsReducer(s, { type: "applied", snapshot: "snap1", deleted: deletedDoc(s) }), doc("Web"));
    const back = refreshed(instructionsReducer(gone, { type: "undone" }), doc("Api"), doc("Web"));
    expect(back.view?.user_docs.map((d) => d.doc.name)).toEqual(["Api", "Web"]);
    expect(back.open).toBeNull();
    expect(back.status).toEqual({ text: "Put back." });
  });
  it("is no part of a Review: a file gone while one is applied keeps its doc open", () => {
    const s = instructionsReducer(dirty(opened()), { type: "reviewShown", title: "Update the copies", preview });
    const r = refreshed(instructionsReducer(s, { type: "applied", snapshot: "snap1", deleted: deletedDoc(s) }), doc("Web"));
    expect(r.draft?.body).toBe("changed\n");
  });
});

// #848: the reason was only read out.
describe("a refused preview", () => {
  const text = "Couldn't prepare the change: another program holds the file.";
  const refuse = (s: State, at = 3): State => instructionsReducer(s, { type: "refused", text, at });
  const seen = (s: State, at: number): State => instructionsReducer(s, { type: "viewLoaded", view: view(doc("Api"), doc("Web")), project: "C:/dev/app", at });

  it("leaves its reason on the page, and the draft and the Undo as they are", () => {
    const before = instructionsReducer(dirty(opened()), { type: "applied", snapshot: "snap1", deleted: null });
    const s = refuse(before);
    expect(s.refused?.text).toBe(text);
    expect(s.draft).toBe(before.draft);
    expect(s.status?.snapshot).toBe("snap1");
  });
  it("keeps it over the answer to a read asked before, and drops it on one asked after", () => {
    expect(seen(refuse(opened()), 3).refused?.text).toBe(text);
    expect(seen(refuse(opened()), 4).refused).toBeNull();
    const s = refuse(opened());
    const reloaded = (at: number): State => instructionsReducer(s, { type: "reloaded", view: view(doc("Api")), project: s.project, at, docRev: s.docRev });
    expect(reloaded(3).refused?.text).toBe(text);
    expect(reloaded(4).refused).toBeNull();
  });
  it("drops it once a preview shows, another doc opens, a save lands or copies change", () => {
    const s = refuse(opened());
    const preview = { changeset_id: "c", files: [] } as unknown as ConfigPreview;
    expect(instructionsReducer(s, { type: "reviewShown", title: "Review", preview }).refused).toBeNull();
    expect(instructionsReducer(s, { type: "open", scope: "user", name: "Web" }).refused).toBeNull();
    expect(instructionsReducer(s, savedFrom(s, view(doc("Api"), doc("Web")), "Api", 4)).refused).toBeNull();
    expect(instructionsReducer(s, { type: "applied", snapshot: "snap2", deleted: null }).refused).toBeNull();
  });
});

// #845: an answer can come in after what the person did next; `at` numbers the page's requests in the order they were asked.
describe("a late answer", () => {
  const app = "C:/dev/app";
  const old = view(doc("Api"), doc("Web"));
  const afterSave = (from: State, name: string, v: LibraryView): State => instructionsReducer(instructionsReducer(from, { type: "saveStarted" }), savedFrom(from, v, name, 3));

  it("to a refresh asked before a save doesn't put the old text back", () => {
    const s = afterSave(dirty(opened()), "Api", view({ ...doc("Api", "changed\n"), hash: "h2" }, doc("Web")));
    expect(instructionsReducer(s, { type: "viewLoaded", view: old, project: app, at: 2 })).toBe(s);
  });
  it("to a refresh asked before a rename doesn't close the renamed doc", () => {
    const edited = opened();
    const renamed = instructionsReducer(edited, { type: "edit", draft: { ...edited.draft!, name: "Rest" } });
    const s = afterSave(renamed, "Rest", view({ ...doc("Rest"), hash: "h2" }, doc("Web")));
    expect(instructionsReducer(s, { type: "viewLoaded", view: old, project: app, at: 2 }).open?.name).toBe("Rest");
  });
  it("to a refresh asked before a new file was saved doesn't close it", () => {
    const blank = instructionsReducer(opened(), { type: "newDoc", scope: "user" });
    const named = instructionsReducer(blank, { type: "edit", draft: { ...blank.draft!, name: "New", body: "n\n" } });
    const s = afterSave(named, "New", view(doc("Api"), doc("New", "n\n"), doc("Web")));
    expect(instructionsReducer(s, { type: "viewLoaded", view: old, project: app, at: 2 }).open?.name).toBe("New");
  });
  it("to a refresh asked after the save is taken", () => {
    const s = afterSave(dirty(opened()), "Api", view(doc("Api", "changed\n"), doc("Web")));
    const r = instructionsReducer(s, { type: "viewLoaded", view: view(doc("Api", "teammate\n")), project: app, at: 4 });
    expect(r.draft?.body).toBe("teammate\n");
  });
  it("to an older refresh doesn't take the place of a newer one's", () => {
    const s = instructionsReducer(opened(), { type: "viewLoaded", view: view(doc("Api"), doc("Fresh")), project: app, at: 5 });
    expect(instructionsReducer(s, { type: "viewLoaded", view: old, project: app, at: 4 })).toBe(s);
  });
  it("to Reload asked before a save, or for a doc left since, doesn't replace the draft", () => {
    const s = afterSave(dirty(opened()), "Api", view(doc("Api", "changed\n"), doc("Web")));
    const again = typed(s, "more\n");
    expect(instructionsReducer(again, { type: "reloaded", view: old, project: app, at: 2, docRev: again.docRev })).toBe(again);
    const before = opened();
    const web = typed(instructionsReducer(before, { type: "open", scope: "user", name: "Web" }), "typed in Web\n");
    expect(instructionsReducer(web, { type: "reloaded", view: old, project: app, at: 2, docRev: before.docRev }).draft?.body).toBe("typed in Web\n");
  });
  it("to a save keeps what was typed while it ran, as an edit of the saved file", () => {
    const sent = dirty(opened());
    const s = instructionsReducer(typed(instructionsReducer(sent, { type: "saveStarted" }), "changed more\n"), savedFrom(sent, view({ ...doc("Api", "changed\n"), hash: "h2" }, doc("Web")), "Api"));
    expect(s.draft).toMatchObject({ body: "changed more\n", oldName: "Api", hash: "h2" });
    expect(isDirtyNow(s)).toBe(true);
    expect(s.busy).toBe(false);
  });
  it("to a save leaves the doc opened since as it is, and still lists the saved one", () => {
    const sent = dirty(opened());
    const left = instructionsReducer(instructionsReducer(instructionsReducer(sent, { type: "saveStarted" }), { type: "open", scope: "user", name: "Web" }), { type: "discard" });
    const web = typed(left, "typed in Web\n");
    const s = instructionsReducer(web, savedFrom(sent, view(doc("Api", "changed\n"), doc("Web")), "Api"));
    expect(s.open?.name).toBe("Web");
    expect(s.draft?.body).toBe("typed in Web\n");
    expect(s.view?.user_docs[0]?.doc.body).toBe("changed\n");
    expect(s.status).toEqual({ text: "Saved Api." });
  });
  it("to a save sent from a project the page has left changes nothing on it", () => {
    const sent = dirty(opened());
    const other = instructionsReducer(instructionsReducer(sent, { type: "pickProject", path: "C:/dev/b" }), { type: "discard" });
    const s = instructionsReducer(other, savedFrom(sent, old, "Api"));
    expect(s.view).toBeNull();
    expect(s.open).toBeNull();
  });
  it("to a save that failed puts no error and no conflict on the doc opened since", () => {
    const sent = dirty(opened());
    const web = instructionsReducer(instructionsReducer(sent, { type: "open", scope: "user", name: "Web" }), { type: "discard" });
    expect(instructionsReducer(web, { type: "saveConflict", docRev: sent.docRev })).toBe(web);
    expect(instructionsReducer(web, { type: "saveRefused", message: "A doc needs a name.", docRev: sent.docRev })).toBe(web);
  });
});

describe("the review sheet's titles", () => {
  it("are the plan's", () => {
    expect(sheetTitle({ kind: "review" })).toBe("Update the copies");
    expect(sheetTitle({ kind: "delete", name: "SECURITY" })).toBe("Delete SECURITY and its copies");
    expect(sheetTitle({ kind: "copy", takeCopy: false })).toBe("Put the doc's text back");
    expect(sheetTitle({ kind: "copy", takeCopy: true })).toBe("Use this copy's text");
  });
});

describe("the editor's text revision", () => {
  it("bumps when a reload brings the disk's text, and the draft holds the disk body and hash", () => {
    const s = dirty(opened());
    const disk = { ...doc("Api", "teammate\n"), hash: "h2" };
    const r = instructionsReducer(s, { type: "reloaded", view: view(disk, doc("Web")), project: "C:/dev/app", at: 1, docRev: s.docRev });
    expect(r.textRev).toBe(s.textRev + 1);
    expect(r.draft?.body).toBe("teammate\n");
    expect(r.draft?.hash).toBe("h2");
  });
  it("bumps when a view that a clean draft follows has a changed body", () => {
    const s = opened();
    const r = instructionsReducer(s, { type: "viewLoaded", view: view({ ...doc("Api", "adopted\n"), hash: "h2" }, doc("Web")), project: "C:/dev/app", at: 1 });
    expect(r.draft?.body).toBe("adopted\n");
    expect(r.textRev).toBe(s.textRev + 1);
  });
  it("doesn't bump on an edit, so the editor stays under the cursor", () => {
    const s = opened();
    expect(dirty(s).textRev).toBe(s.textRev);
  });
  it("doesn't bump when a save's view holds the body the draft already has", () => {
    const s = dirty(opened());
    const r = instructionsReducer(s, savedFrom(s, view(doc("Api", "changed\n"), doc("Web")), "Api"));
    expect(r.textRev).toBe(s.textRev);
  });
  it("bumps when a typed new draft is discarded for New", () => {
    let s = instructionsReducer(opened(), { type: "newDoc", scope: "user" });
    s = instructionsReducer(s, { type: "edit", draft: { ...s.draft!, body: "typed\n" } });
    const asked = instructionsReducer(s, { type: "newDoc", scope: "user" });
    expect(asked.asking).not.toBeNull();
    const r = instructionsReducer(asked, { type: "discard" });
    expect(r.textRev).toBe(s.textRev + 1);
  });
});
describe("Save", () => {
  it("is needed for an edited doc or a new draft, and not for an open doc with no edit", () => {
    const s = opened();
    expect(saveNeeded(s)).toBe(false);
    expect(saveNeeded(dirty(s))).toBe(true);
    const fresh = instructionsReducer(instructionsReducer(s, { type: "newDoc", scope: "user" }), { type: "discard" });
    expect(fresh.open).toBeNull();
    expect(saveNeeded(fresh)).toBe(true);
  });
  it("puts the reserved-name sentence under the name", () => {
    expect(fieldOf("A name can't be nul: Windows keeps it for a device.")).toBe("name");
  });
});
// Found in the 7a final review: a refused undo only withdrew the button, so a screen reader said nothing.
describe("undoRefusedAnnouncement", () => {
  it("says nothing was undone and names the changed files, as an action result", () => {
    expect(undoRefusedAnnouncement(["C:\\u\\.claude\\settings.json"])).toEqual({
      text: "Nothing was undone: C:\\u\\.claude\\settings.json changed since the fix, so undo would overwrite it.",
      kind: "action-result",
    });
    expect(undoRefusedAnnouncement(["a.json", "b.json", "c.json"]).text).toBe("Nothing was undone: a.json, b.json and c.json changed since the fix, so undo would overwrite them.");
    expect(undoRefusedAnnouncement([]).text).toBe("Nothing was undone: a file changed since the fix, so undo would overwrite it.");
  });
});
describe("Ctrl+S", () => {
  it("acts only when no sheet and no unsaved-edits question is open", () => {
    const s = opened();
    expect(saveKeyActs(s)).toBe(true);
    expect(saveKeyActs({ ...s, asking: { kind: "close" } })).toBe(false);
    expect(saveKeyActs({ ...s, review: { title: "t", preview: {} as ConfigPreview, busy: false, conflict: false } })).toBe(false);
  });
});

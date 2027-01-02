import { useCallback, useEffect, useReducer, useRef, useState } from "react";
import type { ConfigPreview } from "../../generated/ConfigPreview";
import type { CopyRow } from "../../generated/CopyRow";
import type { Endpoint } from "../../generated/Endpoint";
import type { LibraryView } from "../../generated/LibraryView";
import type { ProjectInfo } from "../../generated/ProjectInfo";
import { applyPreview, undoSnapshot } from "../../lib/api/agents";
import { ApiError } from "../../lib/api/client";
import { libraryView, previewCopyFix, previewDelete, reviewCopies, saveDoc } from "../../lib/api/instructions";
import { projects as projectsApi } from "../../lib/api/projects";
import { findCommand } from "../../lib/bindings";
import { osOfPlatform } from "../../lib/keymap";
import { useDialogFocus } from "../../lib/useDialogFocus";
import { useCoverPage } from "../browser/pageCover";
import { SaveDialog, type SaveChoice } from "../editor/SaveDialog";
import { isSaveKey } from "../editor/TextTab";
import type { EditorPrefs } from "../editor/editorPrefs";
import type { StartDir } from "../pane/place";
import { CopiesReview } from "./CopiesReview";
import type { OpenDoc } from "./DocList";
import { InstructionsPage } from "./InstructionsPage";
import { copyFixOf, toSave } from "./instructionsModel";
import { conflictLine, deletedDoc, draftToSave, fieldOf, findDoc, goneLine, initialState, instructionsReducer, isDirtyNow, saveKeyActs, saveNeeded, sheetTitle, undoRefusedAnnouncement, unreadLine } from "./instructionsState";
import "./instructionsSheet.css";
import "./LiveInstructions.css";

const message = (e: unknown) => (e instanceof ApiError ? e.message : e instanceof Error ? e.message : String(e));

export type LiveInstructionsProps = {
  endpoint: Endpoint | null;
  /** Where the focused tab or the shell panel is (`startDirOf`): it picks the first project. */
  folder: StartDir;
  prefs: EditorPrefs;
  announce: (text: string) => void;
  onClose: () => void;
};

/**
 * The Instructions page over the live window. `instructionsReducer` keeps its state; this makes the calls: the view, saves,
 * and the previews and applies of Review, Delete… and the copy fixes (each step reads the view again).
 */
export function LiveInstructions({ endpoint, folder, prefs, announce, onClose }: LiveInstructionsProps) {
  const [s, dispatch] = useReducer(instructionsReducer, undefined, () => initialState([], folder));
  const [projects, setProjects] = useState<ProjectInfo[]>([]);
  const root = useRef<HTMLDivElement>(null);
  // How to read the open sheet's preview again (Reload).
  const replan = useRef<(() => Promise<ConfigPreview>) | null>(null);
  const latest = useRef(s);
  latest.current = s;
  const sheetOpen = useRef(false);
  sheetOpen.current = s.review !== null || s.asking !== null;
  const os = endpoint ? osOfPlatform(endpoint.platform) : "windows";
  useCoverPage();

  const requestClose = () => {
    if (isDirtyNow(latest.current)) dispatch({ type: "closeAsked" });
    else onClose();
  };
  useDialogFocus(root, root, () => {
    if (!sheetOpen.current) requestClose();
  });
  useEffect(() => {
    if (s.closed) onClose();
  }, [s.closed, onClose]);

  // The known projects; the first project is the one the folder picks (`initialState`), once they are read.
  useEffect(() => {
    if (!endpoint) return;
    let live = true;
    projectsApi.list(endpoint).then(
      (list) => {
        if (!live) return;
        setProjects(list);
        const first = initialState(list, folder).project;
        if (first !== null && latest.current.project === null) dispatch({ type: "pickProject", path: first });
      },
      () => {},
    );
    return () => {
      live = false;
    };
    // The folder is the one the page opened with.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [endpoint]);

  // Numbers the page's requests (`Action`'s `at`): a read's answer older than what the page shows is dropped.
  const asked = useRef(0);
  /** The view, with the project it was read for: the reducer drops an answer for a project the page has left. */
  const readView = useCallback(async () => {
    if (!endpoint) return null;
    const project = latest.current.project;
    const at = ++asked.current;
    try {
      return { view: await libraryView(endpoint, project), project, at };
    } catch (e) {
      announce(`Couldn't read the instruction library: ${message(e)}`);
      return null;
    }
  }, [endpoint, announce]);
  const refresh = useCallback(async () => {
    const read = await readView();
    if (read !== null) dispatch({ type: "viewLoaded", ...read });
  }, [readView]);
  useEffect(() => {
    void refresh();
    // Read again when the project changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [endpoint, s.project]);

  // The line over a doc whose file is gone, or whose folder can't be read, is said once, when it shows. While a save runs
  // it waits: a view read after the save's write and answered before the save would call a renamed file gone.
  const gone = goneLine(s);
  const unread = unreadLine(s);
  const line = gone ?? unread;
  const lineSaid = useRef<string | null>(null);
  useEffect(() => {
    if (line === null) lineSaid.current = null;
    else if (lineSaid.current !== line && !s.busy) {
      lineSaid.current = line;
      announce(line);
    }
  }, [line, s.busy, announce]);

  /** Saves the draft; `fresh` is a view just read, whose hash it is saved over ("Save over it"). True when it is saved. */
  const save = async (fresh?: LibraryView): Promise<boolean> => {
    const cur = latest.current;
    const d = draftToSave(cur, fresh);
    if (!endpoint || d === null || cur.busy) return false;
    // Ctrl+S on a doc with no edit has nothing to write, and the core would refuse it as "Nothing changes."
    if (!saveNeeded(cur)) return true;
    const name = d.name.trim();
    const { project, docRev } = cur;
    dispatch({ type: "saveStarted" });
    try {
      const r = await saveDoc(endpoint, toSave(d, project));
      if (r.ok) {
        dispatch({ type: "saved", view: r.saved.view, name, project, at: ++asked.current, docRev, sent: cur.draft });
        announce(`Saved ${name}.`);
        // The save's view is another project's than the page's by now, which may list the docs as they were before the save.
        if (latest.current.project !== project) void refresh();
        return true;
      }
      if (r.conflict) {
        dispatch({ type: "saveConflict", docRev });
        announce(conflictLine(name));
      } else {
        dispatch({ type: "saveRefused", message: r.message, docRev });
        announce(r.message);
        // The file may be gone since the page read it ("No doc of that name here."): a fresh view says so, and Save then writes it anew.
        if (d.oldName !== null && fieldOf(r.message) === "save") void refresh();
      }
    } catch (e) {
      dispatch({ type: "saveRefused", message: message(e), docRev });
      announce(message(e));
    }
    return false;
  };

  const reload = async () => {
    const { docRev } = latest.current;
    const read = await readView();
    if (read !== null) dispatch({ type: "reloaded", ...read, docRev });
  };
  const saveOver = async () => {
    const { docRev } = latest.current;
    const read = await readView();
    // "Save over it" was pressed for the doc open then, never for one opened while the view was read.
    if (read === null || latest.current.docRev !== docRev) return;
    await save(read.view);
  };

  const answer = async (choice: SaveChoice) => {
    if (choice === "cancel") return dispatch({ type: "cancel" });
    if (choice === "save" && !(await save())) return dispatch({ type: "cancel" });
    dispatch({ type: "discard" });
  };

  /** Says why a preview or an apply was refused, and leaves it on the page (or in the sheet over it). */
  const refuse = (text: string) => {
    dispatch({ type: "refused", text, at: asked.current });
    announce(text);
  };
  // A preview of copies: shown in the sheet, which Reload re-reads with the same request.
  const show = async (title: string, plan: () => Promise<ConfigPreview>, deletes?: OpenDoc) => {
    try {
      const preview = await plan();
      replan.current = plan;
      dispatch({ type: "reviewShown", title, preview, deletes });
    } catch (e) {
      refuse(`Couldn't prepare the change: ${message(e)}`);
    }
  };
  const review = () => {
    if (endpoint) void show(sheetTitle({ kind: "review" }), () => reviewCopies(endpoint, latest.current.project));
  };
  const remove = () => {
    const { open, project } = latest.current;
    if (endpoint && open !== null) void show(sheetTitle({ kind: "delete", name: open.name }), () => previewDelete(endpoint, project === null ? { scope: open.scope, name: open.name } : { scope: open.scope, project, name: open.name }), open);
  };
  const copyFix = (row: CopyRow, takeCopy: boolean) => {
    const { view, open, project } = latest.current;
    const doc = findDoc(view, open);
    if (endpoint && doc !== null) void show(sheetTitle({ kind: "copy", takeCopy }), () => previewCopyFix(endpoint, copyFixOf(doc, row, project, takeCopy)));
  };
  const reloadSheet = async () => {
    const plan = replan.current;
    const sheet = latest.current.review;
    if (plan === null || sheet === null) return;
    await show(sheet.title, plan, sheet.deletes);
  };
  const apply = async () => {
    const r = latest.current.review;
    if (!endpoint || r === null || r.busy) return;
    const deleted = deletedDoc(latest.current);
    dispatch({ type: "reviewBusy" });
    try {
      const out = await applyPreview(endpoint, r.preview);
      if (out.ok) {
        dispatch({ type: "applied", snapshot: out.result.snapshot_id, deleted });
        announce("Copies updated.");
        await refresh();
      } else if (out.conflict) dispatch({ type: "reviewConflict" });
      else {
        dispatch({ type: "reviewCancelled" });
        refuse(out.message);
      }
    } catch (e) {
      dispatch({ type: "reviewCancelled" });
      refuse(`Couldn't update the copies: ${message(e)}`);
    }
  };
  const undo = async (snapshot: string) => {
    if (!endpoint) return;
    try {
      const out = await undoSnapshot(endpoint, snapshot);
      if (out.ok) {
        dispatch({ type: "undone" });
        announce("Put back.");
        await refresh();
      } else if ("changed" in out) announce(undoRefusedAnnouncement(out.changed).text);
      else announce(out.message);
    } catch (e) {
      announce(`Couldn't put the copies back: ${message(e)}`);
    }
  };

  // Ctrl+S saves. The editor leaves the key to the page (`appChord`), and it comes up here.
  const appChord = useCallback((e: KeyboardEvent) => isSaveKey(e, os) || findCommand(e, os) !== undefined, [os]);
  const saveKey = (e: React.KeyboardEvent) => {
    if (!isSaveKey(e, os)) return;
    e.preventDefault();
    // A sheet or the unsaved-edits question is open over the page: the doc behind it waits.
    if (saveKeyActs(latest.current)) void save();
  };
  const snapshot = s.status?.snapshot;
  const refused = s.refused?.text ?? null;

  return (
    <div ref={root} className="live-instructions" role="dialog" aria-modal="true" aria-label="Instructions" tabIndex={-1} onKeyDown={saveKey}>
      <InstructionsPage
        view={s.view}
        projects={projects}
        project={s.project}
        open={s.open}
        draft={s.draft}
        gone={gone}
        unread={unread}
        refused={s.review === null ? refused : null}
        errors={s.errors}
        busy={s.busy}
        status={s.status === null ? null : snapshot === undefined ? { text: s.status.text } : { text: s.status.text, undo: () => void undo(snapshot) }}
        prefs={prefs}
        appChord={appChord}
        textRev={s.textRev}
        onPickProject={(path) => dispatch({ type: "pickProject", path })}
        onOpen={(scope, name) => dispatch({ type: "open", scope, name })}
        onNew={(scope) => dispatch({ type: "newDoc", scope })}
        onDraft={(draft) => dispatch({ type: "edit", draft })}
        onSave={() => void save()}
        onDelete={remove}
        onReview={review}
        onCopyFix={copyFix}
        onCheckAgain={() => void refresh()}
        onClose={requestClose}
        editorRef={null}
      />
      {s.conflict !== null && (
        <div className="live-instructions__conflict" role="group" aria-label="Save conflict">
          <p>{s.conflict}</p>
          <button type="button" onClick={() => void reload()}>
            Reload
          </button>
          <button type="button" onClick={() => void saveOver()}>
            Save over it
          </button>
        </div>
      )}
      {s.review !== null && (
        <div className="instructions-sheet-overlay">
          <CopiesReview title={s.review.title} preview={s.review.preview} busy={s.review.busy} conflict={s.review.conflict} refused={refused} onApply={() => void apply()} onCancel={() => dispatch({ type: "reviewCancelled" })} onReload={() => void reloadSheet()} />
        </div>
      )}
      {s.asking !== null && <SaveDialog name={s.draft?.name.trim() || "this doc"} onChoose={(c) => void answer(c)} />}
    </div>
  );
}

import { describe, expect, it, vi } from "vitest";
import { mountHook } from "../../../../test/hooks";
import { useNotes, type NotesOptions } from "./useNotes";

vi.mock("react", async () => ({
  ...(await vi.importActual<object>("react")),
  ...(await import("../../../../test/hooks")).hooks,
  useImperativeHandle: () => {},
}));
vi.mock("../../../editor/editorApi", () => ({
  getPdfDraft: async () => null,
  putPdfDraft: async () => "kept",
  dropDraft: async () => {},
  saveFile: async () => ({ kind: "refused", line: "" }),
  unsaveFile: async () => ({ kind: "refused", line: "" }),
}));

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

/** A PDF tab's notes, with a popup on screen whose ending is counted. */
async function tab() {
  vi.stubGlobal("window", { addEventListener: () => {}, removeEventListener: () => {} });
  vi.stubGlobal("document", { addEventListener: () => {}, removeEventListener: () => {} });
  const told: boolean[] = [];
  const o: NotesOptions = { path: "C:\\w\\a.pdf", name: "a.pdf", hash: "h1", bytes: new ArrayBuffer(1), readOnly: false, blocked: false, onDirty: (_path, dirty) => void told.push(dirty), openCopy: () => {}, focus: () => {} };
  const h = mountHook(() => useNotes(o));
  await settle();
  h.flush();
  const keep = vi.fn(() => false);
  h.current.comment.current = keep;
  return {
    h,
    told,
    keep,
    turnReadOnly() {
      o.readOnly = true;
      h.rerender();
    },
  };
}

describe("the comment popup of a PDF tab (#847)", () => {
  it("is ended before a changed file is loaded", async () => {
    const t = await tab();
    t.h.current.runner.disk("h9", new ArrayBuffer(2));
    expect(t.keep).toHaveBeenCalledOnce();
    t.h.unmount();
  });

  it("is ended when the file turns read-only with nothing unsaved, which takes the note editor off", async () => {
    const t = await tab();
    t.turnReadOnly();
    expect(t.keep).toHaveBeenCalledOnce();
    t.h.unmount();
  });

  it("is left open when a file with unsaved notes turns read-only, since its editor stays", async () => {
    const t = await tab();
    t.h.current.runner.dispatch({ type: "edited" });
    t.turnReadOnly();
    expect(t.keep).not.toHaveBeenCalled();
    t.h.current.runner.discard();
    t.h.unmount();
  });

  it("tells the window of a comment kept as the tab goes, so the tab has its dot", async () => {
    const t = await tab();
    expect(t.told).toEqual([false]);
    // The popup's going comes first, and nothing is drawn after it.
    t.h.current.runner.dispatch({ type: "edited" });
    t.h.unmount();
    expect(t.told).toEqual([false, true]);
  });
});

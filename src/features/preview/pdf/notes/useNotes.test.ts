import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { FileSaved } from "../../../../generated/FileSaved";
import type { SaveResult, UnsaveResult } from "../../../editor/editorApi";
import { draftAsked, handOverForQuit } from "../../../editor/quitSave";
import { escapeLeaves } from "../../Preview";
import { createNotesRunner, notesEscape, onFocusMove } from "./useNotes";

/** A stand-in for an element: `contains` follows the parent chain. */
type Fake = { parent: Fake | null; contains(o: unknown): boolean };
function el(parent: Fake | null = null): Fake {
  const self: Fake = {
    parent,
    contains(o) {
      for (let at = o as Fake | null; at; at = at.parent) if (at === self) return true;
      return false;
    },
  };
  return self;
}
const asEl = (f: Fake | null) => f as unknown as Element | null;

describe("onFocusMove", () => {
  it("the tool is handed to pdf.js only while the keyboard is in the tab", () => {
    const said: boolean[] = [];
    const editor = { setLive: (live: boolean) => void said.push(live) };
    const root = el();
    const page = el(el(root));
    const terminal = el(el());
    onFocusMove(editor, asEl(root), asEl(page), true);
    onFocusMove(editor, asEl(root), asEl(terminal), true);
    onFocusMove(editor, asEl(root), asEl(page), false);
    onFocusMove(editor, asEl(root), null, true);
    onFocusMove(editor, asEl(root), asEl(page), true);
    expect(said).toEqual([true, false, false, false, true]);
  });
});

/** A keydown as the pane's handler sees it, which remembers being default-prevented. */
function key(k: string, mods: Partial<Record<"ctrlKey" | "altKey" | "metaKey" | "shiftKey", boolean>> = {}) {
  const e = {
    key: k,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
    shiftKey: false,
    ...mods,
    defaultPrevented: false,
    preventDefault() {
      e.defaultPrevented = true;
    },
  };
  return e;
}

describe("notesEscape", () => {
  it("escape on the pages goes to the editor first", () => {
    const busy = { escape: () => true };
    const e = key("Escape");
    notesEscape(e, busy);
    expect(escapeLeaves(e, false)).toBe(false);
  });

  it("with nothing selected or typed, Esc goes on to the terminal", () => {
    const idle = { escape: () => false };
    const e = key("Escape");
    notesEscape(e, idle);
    expect(escapeLeaves(e, false)).toBe(true);
    const none = key("Escape");
    notesEscape(none, null);
    expect(escapeLeaves(none, false)).toBe(true);
  });

  it("only a plain Esc asks the editor", () => {
    let asked = 0;
    const editor = { escape: () => (asked++, true) };
    notesEscape(key("Escape", { shiftKey: true }), editor);
    notesEscape(key("Enter"), editor);
    const done = key("Escape");
    done.preventDefault();
    notesEscape(done, editor);
    expect(asked).toBe(0);
  });
});

/** A runner with fakes for the editor and the core, and a log of what reached them in order. */
function rig(o: { log?: string[]; keepComment?: () => boolean; draft?:{ bytes: ArrayBuffer; baseHash: string | null; editedMs: number } | null;editing?: () => boolean; escape?: () => boolean; save?: (path: string, expect: string | null) => SaveResult | Promise<SaveResult>; failSerializes?: number; readOnly?: () => boolean; now?: () => number; unsave?: () => Promise<UnsaveResult>; putting?: () => Promise<void>; dropping?: () => Promise<void>; refusePuts?: number } = {}) {
  // Two tabs on one file share it, for the order their requests reach the core in.
  const log = o.log ?? [];
  let next: ((b: Uint8Array) => void) | null = null;
  let held = false;
  let present = true;
  let failing = o.failSerializes ?? 0;
  let refusing = o.refusePuts ?? 0;
  const editor = {
    save: () => {
      log.push("serialize");
      if (failing > 0 && failing--) return Promise.reject(new TypeError("no layer"));
      if (held) return new Promise<Uint8Array>((r) => (next = r));
      return Promise.resolve(new Uint8Array([7]));
    },
    markSaved: () => void log.push("markSaved"),
    editing: o.editing ?? (() => false),
    escape: o.escape ?? (() => false),
  };
  const loads: Array<{ bytes: ArrayBuffer; dirty: boolean }> = [];
  const said: string[] = [];
  const opened: string[] = [];
  const api = {
    saveFile: async (path: string, bytes: Uint8Array, expect: string | null): Promise<SaveResult> => {
      log.push(`save ${path} ${expect} [${[...bytes]}]`);
      return (await o.save?.(path, expect)) ?? { kind: "saved", saved: { hash: "h2", snapshot: "s1" } as FileSaved };
    },
    unsaveFile: async (_path: string, snapshot: string): Promise<UnsaveResult> => {
      log.push(`unsave ${snapshot}`);
      if (o.unsave) return o.unsave();
      return { kind: "saved", saved: { hash: "h1", snapshot: null } as FileSaved };
    },
    putPdfDraft: async (_path: string, bytes: Uint8Array, base: string | null, at: number) => {
      log.push(`put [${[...bytes]}] ${base} ${at}`);
      await o.putting?.();
      if (refusing > 0 && refusing--) return { refused: "busy" };
      return "kept" as const;
    },
    dropDraft: async () => {
      // As the real one does: the drop counts as a request for the file's draft.
      draftAsked("C:\\w\\a.pdf");
      log.push("drop");
      await o.dropping?.();
    },
    getPdfDraft: async () => o.draft ?? null,
  };
  const r = createNotesRunner(
    { hash: "h1", bytes: new ArrayBuffer(1) },
    { path: "C:\\w\\a.pdf", name: "a.pdf", editor: () => (present ? editor : null), load: (bytes, dirty) => void loads.push({ bytes, dirty }), announce: (t) => void said.push(t), openCopy: (p) => void opened.push(p), api, now: o.now ?? (() => 5), readOnly: o.readOnly, keepComment: o.keepComment },
  );
  // `dropEditor`: the view lets go of the editor right after it calls `unload` (PdfView's cleanup).
  return { r, log, loads, said, opened, hold: () => (held = true), release: (b: Uint8Array) => next?.(b), dropEditor: () => (present = false) };
}
const ticks = async (n = 5) => {
  for (let i = 0; i < n; i++) await Promise.resolve();
};

describe("createNotesRunner", () => {
  afterEach(() => vi.useRealTimers());

  it("an unload flushes the draft before the document is destroyed", async () => {
    const t = rig();
    t.hold();
    t.r.dispatch({ type: "edited" });
    // The draft waits for a quiet spell; the tab goes before it ends.
    const done = t.r.unload().then(() => void t.log.push("destroy"));
    expect(t.log).toEqual(["serialize"]);
    await ticks();
    expect(t.log).toEqual(["serialize"]);
    t.release(new Uint8Array([9]));
    await done;
    await ticks();
    expect(t.log[0]).toBe("serialize");
    expect(t.log).toContain("destroy");
    expect(t.log).toContain("put [9] h1 5");
  });

  it("an unload with no draft waiting destroys at once", async () => {
    const t = rig();
    await t.r.unload();
    expect(t.log).toEqual([]);
  });

  it("a draft waits 1500 ms after the last change", async () => {
    vi.useFakeTimers();
    const t = rig();
    t.r.dispatch({ type: "edited" });
    await vi.advanceTimersByTimeAsync(1000);
    t.r.dispatch({ type: "edited" });
    await vi.advanceTimersByTimeAsync(1499);
    expect(t.log).toEqual([]);
    await vi.advanceTimersByTimeAsync(1);
    expect(t.log).toEqual(["serialize", "put [7] h1 5"]);
  });

  it("a draft that failed to serialize is taken again when the tab goes", async () => {
    vi.useFakeTimers();
    const t = rig({ failSerializes: 1 });
    t.r.dispatch({ type: "edited" });
    await vi.advanceTimersByTimeAsync(1500);
    expect(t.log).toEqual(["serialize"]);
    await t.r.unload();
    await ticks();
    expect(t.log).toEqual(["serialize", "serialize", "put [7] h1 5"]);
  });

  it("a draft that failed to serialize is taken again when the window loses focus", async () => {
    vi.useFakeTimers();
    const t = rig({ failSerializes: 1 });
    t.r.dispatch({ type: "edited" });
    await vi.advanceTimersByTimeAsync(1500);
    t.r.flush();
    await ticks(10);
    expect(t.log).toEqual(["serialize", "serialize", "put [7] h1 5"]);
  });

  it("no draft is taken while a note is being typed: its commit is a change of its own", async () => {
    vi.useFakeTimers();
    let typing = true;
    const t = rig({ editing: () => typing });
    t.r.dispatch({ type: "edited" });
    await vi.advanceTimersByTimeAsync(2000);
    expect(t.log).toEqual([]);
    typing = false;
    t.r.dispatch({ type: "edited" });
    await vi.advanceTimersByTimeAsync(1500);
    expect(t.log).toEqual(["serialize", "put [7] h1 5"]);
  });

  it("Ctrl+S saves the notes and answers once the file is written", async () => {
    const t = rig();
    t.r.dispatch({ type: "edited" });
    const saved = await t.r.save();
    expect(saved).toBe(true);
    expect(t.log).toEqual(["serialize", "save C:\\w\\a.pdf h1 [7]", "markSaved", "drop"]);
    expect(t.r.state().line).toBe("Saved a.pdf.");
    expect(t.said).toEqual(["Saved a.pdf."]);
  });

  it("Undo takes the save back and the notes are unsaved again", async () => {
    const t = rig();
    t.r.dispatch({ type: "edited" });
    await t.r.save();
    t.r.dispatch({ type: "unsave" });
    await ticks(10);
    expect(t.log).toContain("unsave s1");
    expect(t.r.state()).toMatchObject({ dirty: true, line: "a.pdf is back as it was before the save." });
  });

  it("Save as a copy takes the first free name beside the file and opens it", async () => {
    const t = rig({ save: (path) => (path.endsWith("a (notes).pdf") ? { kind: "conflict", hash: "x" } : { kind: "saved", saved: { hash: "c", snapshot: null } as FileSaved }) });
    t.r.dispatch({ type: "edited" });
    t.r.dispatch({ type: "copy" });
    await ticks(20);
    expect(t.log.filter((l) => l.startsWith("save"))).toEqual(["save C:\\w\\a (notes).pdf null [7]", "save C:\\w\\a (notes 2).pdf null [7]"]);
    expect(t.opened).toEqual(["C:\\w\\a (notes 2).pdf"]);
    expect(t.r.state().line).toBe("Saved the notes in a (notes 2).pdf.");
    // The notes are still unsaved in this file.
    expect(t.r.state().dirty).toBe(true);
  });

  it("discard drops the draft and an unload after it keeps nothing", async () => {
    vi.useFakeTimers();
    const t = rig();
    t.r.dispatch({ type: "edited" });
    t.r.discard();
    await t.r.unload();
    await vi.advanceTimersByTimeAsync(2000);
    expect(t.log).toEqual(["drop"]);
  });

  it("a disk read during a save waits for the answer, and the file as it was before the save is old news", async () => {
    const t = rig();
    t.hold();
    t.r.dispatch({ type: "edited" });
    const saved = t.r.save();
    t.r.disk("h1", new ArrayBuffer(2));
    t.release(new Uint8Array([7]));
    await saved;
    await ticks();
    expect(t.r.state()).toMatchObject({ conflict: null, dirty: false, base: { hash: "h2" } });
    expect(t.loads).toEqual([]);
  });

  it("a change by another program during a save shows once the save is answered", async () => {
    const t = rig({ save: () => ({ kind: "conflict", hash: "h9" }) });
    t.hold();
    t.r.dispatch({ type: "edited" });
    const saved = t.r.save();
    t.r.disk("h9", new ArrayBuffer(3));
    t.release(new Uint8Array([7]));
    expect(await saved).toBe(false);
    await ticks();
    expect(t.r.state().conflict).toMatchObject({ hash: "h9" });
    expect(t.r.state().conflict?.bytes?.byteLength).toBe(3);
  });

  it("a tab opens on its draft: the draft's notes show, unsaved", async () => {
    const draft = new ArrayBuffer(4);
    const t = rig({ draft: { bytes: draft, baseHash: "h1", editedMs: 3 } });
    await t.r.open();
    expect(t.loads).toEqual([{ bytes: draft, dirty: true }]);
    expect(t.r.state()).toMatchObject({ dirty: true, fromDraft: true, conflict: null });
  });

  it("a tab with no draft opens on the file", async () => {
    const t = rig();
    await t.r.open();
    expect(t.loads).toEqual([]);
    expect(t.r.state().dirty).toBe(false);
  });
});

describe("final review 6q-6: Ctrl+S on a read-only file", () => {
  it("says the file is read-only and offers Save as a copy, and writes nothing", async () => {
    const t = rig({ readOnly: () => true });
    t.r.dispatch({ type: "edited" });
    expect(await t.r.save()).toBe(false);
    const line = "a.pdf is read-only, so the notes can't be saved into it.";
    expect(t.r.state()).toMatchObject({ dirty: true, saving: false, refusedSave: true, line });
    expect(t.said).toEqual([line]);
    expect(t.log.filter((l) => l.startsWith("save "))).toEqual([]);
  });
  it("says nothing for a read-only file with no unsaved notes", async () => {
    const t = rig({ readOnly: () => true });
    expect(await t.r.save()).toBe(false);
    expect(t.said).toEqual([]);
    expect(t.r.state().line).toBeNull();
  });
});

describe("final review 6q-6: a change made while a draft is being taken", () => {
  const puts = (log: string[]) => log.filter((l) => l.startsWith("put"));
  it("is in the draft the tab takes when it goes", async () => {
    vi.useFakeTimers();
    const t = rig();
    t.hold();
    t.r.dispatch({ type: "edited" });
    await vi.advanceTimersByTimeAsync(1500);
    expect(t.log).toEqual(["serialize"]);
    // A second note while the first draft serializes; the tab goes before its own draft is due.
    t.r.dispatch({ type: "edited" });
    const done = t.r.unload().then(() => void t.log.push("destroy"));
    t.release(new Uint8Array([8]));
    await ticks(10);
    t.release(new Uint8Array([9]));
    await done;
    await ticks(10);
    expect(t.log.filter((l) => l === "serialize")).toHaveLength(2);
    expect(t.log.lastIndexOf("serialize")).toBeLessThan(t.log.indexOf("destroy"));
    expect(puts(t.log).at(-1)).toBe("put [9] h1 5");
  });
  it("is in the draft the window's blur sends", async () => {
    vi.useFakeTimers();
    const t = rig();
    t.hold();
    t.r.dispatch({ type: "edited" });
    await vi.advanceTimersByTimeAsync(1500);
    t.r.dispatch({ type: "edited" });
    t.r.flush();
    t.release(new Uint8Array([8]));
    await ticks(10);
    t.release(new Uint8Array([9]));
    await ticks(10);
    expect(puts(t.log).at(-1)).toBe("put [9] h1 5");
  });
  it("leaves the draft taken before it stamped with the time of the change it holds", async () => {
    vi.useFakeTimers();
    let clock = 5;
    const t = rig({ now: () => clock });
    t.hold();
    t.r.dispatch({ type: "edited" });
    await vi.advanceTimersByTimeAsync(1500);
    clock = 7;
    t.r.dispatch({ type: "edited" });
    t.release(new Uint8Array([8]));
    await ticks(10);
    expect(puts(t.log)[0]).toBe("put [8] h1 5");
  });
});

describe("final review 6q-6: a tab that goes while a save is in flight", () => {
  const later = <T,>() => {
    let resolve: (v: T) => void = () => {};
    const promise = new Promise<T>((r) => (resolve = r));
    return { promise, resolve };
  };
  it("keeps its notes in a draft when the save is then refused", async () => {
    vi.useFakeTimers();
    const answer = later<SaveResult>();
    const t = rig({ save: () => answer.promise });
    t.r.dispatch({ type: "edited" });
    const saved = t.r.save();
    await ticks();
    let gone = false;
    const done = t.r.unload().then(() => {
      gone = true;
      t.log.push("destroy");
    });
    t.dropEditor();
    await ticks(10);
    // The editor waits for the answer: the notes may not be in the file.
    expect(gone).toBe(false);
    answer.resolve({ kind: "refused", line: "a.pdf is in use." });
    await done;
    await ticks(10);
    expect(await saved).toBe(false);
    expect(t.log.lastIndexOf("serialize")).toBeLessThan(t.log.indexOf("destroy"));
    expect(t.log).toContain("put [7] h1 5");
  });
  it("keeps its notes in a draft when an undone save is answered after it went", async () => {
    vi.useFakeTimers();
    const t = rig();
    t.r.dispatch({ type: "edited" });
    await t.r.save();
    t.log.length = 0;
    t.r.dispatch({ type: "unsave" });
    const done = t.r.unload().then(() => void t.log.push("destroy"));
    t.dropEditor();
    await done;
    await ticks(10);
    expect(t.log.lastIndexOf("serialize")).toBeLessThan(t.log.indexOf("destroy"));
    expect(t.log).toContain("put [7] h1 5");
  });
});

describe("PR review 6q-6: a change made during a save", () => {
  it("made while the save serializes, stays unsaved after it and goes on to a draft", async () => {
    vi.useFakeTimers();
    const t = rig();
    t.hold();
    t.r.dispatch({ type: "edited" });
    const saved = t.r.save();
    // pdf.js took the notes when the save began; this change comes after.
    t.r.dispatch({ type: "edited" });
    t.release(new Uint8Array([7]));
    expect(await saved).toBe(false);
    expect(t.r.state()).toMatchObject({ dirty: true, saving: false, line: "Saved a.pdf." });
    expect(t.log).not.toContain("markSaved");
    expect(t.log).not.toContain("drop");
    await vi.advanceTimersByTimeAsync(1500);
    t.release(new Uint8Array([8]));
    await ticks(10);
    expect(t.log.filter((l) => l.startsWith("put")).at(-1)).toBe("put [8] h2 5");
  });
  it("made while the file is written, is kept in a draft when the tab goes before the answer", async () => {
    vi.useFakeTimers();
    let answer: (r: SaveResult) => void = () => {};
    const t = rig({ save: () => new Promise<SaveResult>((r) => (answer = r)) });
    t.r.dispatch({ type: "edited" });
    void t.r.save();
    await ticks();
    t.r.dispatch({ type: "edited" });
    const done = t.r.unload().then(() => void t.log.push("destroy"));
    t.dropEditor();
    answer({ kind: "saved", saved: { hash: "h2", snapshot: "s1" } as FileSaved });
    await done;
    await ticks(10);
    expect(t.log.lastIndexOf("serialize")).toBeLessThan(t.log.indexOf("destroy"));
    expect(t.log).toContain("put [7] h2 5");
  });
});

describe("PR review 6q-6 round 2: a note still being typed", () => {
  it("is kept in a draft when the tab goes after the timer waited for the typing", async () => {
    vi.useFakeTimers();
    const t = rig({ editing: () => true });
    t.r.dispatch({ type: "edited" });
    await vi.advanceTimersByTimeAsync(1500);
    // The timer let the typing go on.
    expect(t.log).toEqual([]);
    const done = t.r.unload().then(() => void t.log.push("destroy"));
    t.dropEditor();
    await done;
    await ticks(10);
    expect(t.log.indexOf("serialize")).toBeLessThan(t.log.indexOf("destroy"));
    expect(t.log).toContain("put [7] h1 5");
  });
  it("is still left to the typing when the window loses focus", async () => {
    vi.useFakeTimers();
    const t = rig({ editing: () => true });
    t.r.dispatch({ type: "edited" });
    await vi.advanceTimersByTimeAsync(1500);
    t.r.flush();
    await ticks(10);
    expect(t.log).toEqual([]);
  });
});

describe("PR review 6q-6 round 3: a disk read held during an Overwrite", () => {
  /** A save over h1 meets a file somebody changed to h9; a save that expects h9 (the Overwrite) is answered by `overwrite`. */
  const changed = (overwrite: SaveResult) => (_path: string, expect: string | null): SaveResult => (expect === "h9" ? overwrite : { kind: "conflict", hash: "h9" });
  const barUp = async (overwrite: SaveResult) => {
    const t = rig({ save: changed(overwrite) });
    t.r.dispatch({ type: "edited" });
    expect(await t.r.save()).toBe(false);
    expect(t.r.state().conflict).toEqual({ hash: "h9", bytes: null });
    t.hold();
    t.r.dispatch({ type: "overwrite" });
    // The poll's read of the changed file comes while the overwrite is in flight.
    t.r.disk("h9", new ArrayBuffer(3));
    t.release(new Uint8Array([7]));
    await ticks(10);
    return t;
  };
  it("is old news once the overwrite replaced that file: the tab keeps what it wrote and its Undo", async () => {
    const t = await barUp({ kind: "saved", saved: { hash: "h2", snapshot: "s1" } as FileSaved });
    expect(t.r.state()).toMatchObject({ saving: false, dirty: false, conflict: null, base: { hash: "h2" }, lastSave: { snapshot: "s1", hash: "h2" } });
    expect(t.loads).toEqual([]);
  });
  it("still brings the changed file's bytes when the overwrite was refused, so Reload has them", async () => {
    const t = await barUp({ kind: "refused", line: "a.pdf is in use." });
    expect(t.r.state()).toMatchObject({ saving: false, dirty: true, base: { hash: "h1" } });
    expect(t.r.state().conflict?.hash).toBe("h9");
    expect(t.r.state().conflict?.bytes?.byteLength).toBe(3);
  });
});

describe("PR review 6q-6 round 3: a copy that is refused while a save is in flight", () => {
  const later = <T,>() => {
    let resolve: (v: T) => void = () => {};
    const promise = new Promise<T>((r) => (resolve = r));
    return { promise, resolve };
  };
  it("says its line and leaves the save to its own answer", async () => {
    const copy = later<SaveResult>();
    const file = later<SaveResult>();
    const t = rig({ save: (path) => (path.endsWith("(notes).pdf") ? copy.promise : file.promise) });
    t.r.dispatch({ type: "edited" });
    t.r.dispatch({ type: "copy" });
    await ticks();
    const saved = t.r.save();
    await ticks();
    expect(t.log.filter((l) => l.startsWith("save"))).toEqual(["save C:\\w\\a (notes).pdf null [7]", "save C:\\w\\a.pdf h1 [7]"]);
    copy.resolve({ kind: "refused", line: "The folder is read-only." });
    await ticks(10);
    // The save is still being written: nothing is settled, and the refusal's line is said.
    expect(t.r.state()).toMatchObject({ saving: true, dirty: false, line: "The folder is read-only." });
    file.resolve({ kind: "saved", saved: { hash: "h2", snapshot: "s1" } as FileSaved });
    expect(await saved).toBe(true);
    expect(t.r.state()).toMatchObject({ saving: false, dirty: false, base: { hash: "h2" } });
    expect(t.log).toContain("markSaved");
  });
  it("a copy whose notes couldn't be written leaves the save to its own answer too", async () => {
    const file = later<SaveResult>();
    // The first serialize is the copy's, and fails; the second is the save's.
    const t = rig({ save: () => file.promise, failSerializes: 1 });
    t.r.dispatch({ type: "edited" });
    t.r.dispatch({ type: "copy" });
    const saved = t.r.save();
    await ticks(10);
    expect(t.r.state()).toMatchObject({ saving: true, dirty: false, line: "The notes couldn't be written into a.pdf." });
    file.resolve({ kind: "saved", saved: { hash: "h2", snapshot: "s1" } as FileSaved });
    expect(await saved).toBe(true);
  });
});

describe("PR review 6q-6 round 4: a note changed before an undo of a save that is then refused", () => {
  const later = <T,>() => {
    let resolve: (v: T) => void = () => {};
    const promise = new Promise<T>((r) => (resolve = r));
    return { promise, resolve };
  };
  for (const [what, answer] of [
    ["the file changed", { kind: "conflict" }],
    ["the file couldn't be written", { kind: "refused", line: "a.pdf is in use." }],
  ] as Array<[string, UnsaveResult]>) {
    it(`is kept in a draft though its first draft came due during the undo (${what})`, async () => {
      vi.useFakeTimers();
      const undo = later<UnsaveResult>();
      const t = rig({ unsave: () => undo.promise });
      t.r.dispatch({ type: "edited" });
      await t.r.save();
      t.r.dispatch({ type: "edited" });
      t.r.dispatch({ type: "unsave" });
      // The draft comes due while the undo is in flight, and is left to the undo's answer.
      await vi.advanceTimersByTimeAsync(1500);
      expect(t.log.filter((l) => l.startsWith("put"))).toEqual([]);
      undo.resolve(answer);
      await vi.advanceTimersByTimeAsync(1500);
      expect(t.r.state()).toMatchObject({ saving: false, dirty: true });
      expect(t.log.filter((l) => l.startsWith("put"))).toEqual(["put [7] h2 5"]);
    });
  }
});

/** A promise the test settles when it likes. */
function later<T = void>() {
  let resolve: (v: T) => void = () => {};
  const promise = new Promise<T>((r) => (resolve = r));
  return { promise, resolve };
}

describe("a PDF tab hands over its notes at a quit (#782)", () => {
  const tabs: Array<{ close(): void; discard(): void }> = [];
  beforeEach(() => vi.useFakeTimers());
  afterEach(async () => {
    for (const r of tabs.splice(0)) {
      r.discard();
      r.close();
    }
    await vi.advanceTimersByTimeAsync(0);
    vi.useRealTimers();
  });

  /** A rig whose tab is open, so it takes part in a quit. */
  async function open(o: Parameters<typeof rig>[0] = {}) {
    const t = rig(o);
    await t.r.open();
    tabs.push(t.r);
    return t;
  }
  /** The quit's hand-over, with no timer run. */
  async function quit() {
    const answered = { done: false };
    void handOverForQuit().then(() => (answered.done = true));
    await vi.advanceTimersByTimeAsync(0);
    return answered;
  }
  const settle = () => vi.advanceTimersByTimeAsync(0);
  const puts = (log: string[]) => log.filter((l) => l.startsWith("put"));
  /** A tab that is left, in PdfView's order: the editor's cleanup calls `unload` and lets the editor go, then the view's calls it again. */
  function leave(t: Awaited<ReturnType<typeof open>>) {
    t.r.close();
    void t.r.unload();
    t.dropEditor();
    void t.r.unload();
  }

  it("answers at once with nothing unsaved", async () => {
    const t = await open();
    expect((await quit()).done).toBe(true);
    expect(t.log).toEqual([]);
  });

  it("takes a waiting draft at once, and waits until it is answered", async () => {
    const put = later();
    const t = await open({ putting: () => put.promise });
    t.r.dispatch({ type: "edited" });
    const answered = await quit();
    expect(t.log).toEqual(["serialize", "put [7] h1 5"]);
    expect(answered.done).toBe(false);
    put.resolve();
    await settle();
    expect(answered.done).toBe(true);
  });

  it("ends a note still being typed and puts it in the draft", async () => {
    let typing = true;
    const t: Awaited<ReturnType<typeof open>> = await open({
      editing: () => typing,
      // As pdf.js does: ending the typing commits the note, which the view tells the runner of.
      escape: () => {
        typing = false;
        t.r.dispatch({ type: "edited" });
        return true;
      },
    });
    expect((await quit()).done).toBe(true);
    expect(puts(t.log)).toEqual(["put [7] h1 5"]);
  });

  it("after Ctrl+S, waits for the save and for the drop of the draft", async () => {
    const save = later<SaveResult>();
    const drop = later();
    const t = await open({ save: () => save.promise, dropping: () => drop.promise });
    t.r.dispatch({ type: "edited" });
    void t.r.save();
    const answered = await quit();
    expect(answered.done).toBe(false);
    save.resolve({ kind: "saved", saved: { hash: "h2", snapshot: "s1" } as FileSaved });
    await settle();
    expect(t.log).toEqual(["serialize", "save C:\\w\\a.pdf h1 [7]", "put [7] h1 5", "markSaved", "drop"]);
    expect(answered.done).toBe(false);
    drop.resolve();
    await settle();
    expect(answered.done).toBe(true);
  });

  const written: SaveResult = { kind: "saved", saved: { hash: "h2", snapshot: null } as FileSaved };

  it("keeps what a save under way sends as a draft too, once, in case the save is answered too late", async () => {
    const save = later<SaveResult>();
    const t = await open({ save: () => save.promise });
    t.r.dispatch({ type: "edited" });
    void t.r.save();
    const answered = await quit();
    expect(puts(t.log)).toEqual(["put [7] h1 5"]);
    expect(answered.done).toBe(false);
    // The app stays after all, and is asked again.
    await quit();
    expect(puts(t.log)).toEqual(["put [7] h1 5"]);
    save.resolve(written);
    await settle();
    expect(t.log.slice(-1)).toEqual(["drop"]);
    expect(answered.done).toBe(true);
  });

  it("keeps it too when pdf.js has not handed over the save's bytes at the quit", async () => {
    const save = later<SaveResult>();
    const t = await open({ save: () => save.promise });
    t.hold();
    t.r.dispatch({ type: "edited" });
    void t.r.save();
    const answered = await quit();
    t.release(new Uint8Array([9]));
    await settle();
    expect(t.log).toEqual(["serialize", "save C:\\w\\a.pdf h1 [9]", "put [9] h1 5"]);
    expect(answered.done).toBe(false);
    save.resolve(written);
    await settle();
    expect(answered.done).toBe(true);
  });

  it("takes the draft anew when the notes changed after pdf.js took the save's", async () => {
    const save = later<SaveResult>();
    const t = await open({ save: () => save.promise });
    t.r.dispatch({ type: "edited" });
    void t.r.save();
    await settle();
    t.hold();
    t.r.dispatch({ type: "edited" });
    await quit();
    t.release(new Uint8Array([8]));
    await settle();
    expect(puts(t.log)).toEqual(["put [8] h1 5"]);
    save.resolve(written);
    await settle();
    // The answer asks for a draft of what the file still lacks.
    const answered = await quit();
    t.release(new Uint8Array([8]));
    await settle();
    expect(answered.done).toBe(true);
  });

  it("keeps what a save sends for a tab that was left during it", async () => {
    const save = later<SaveResult>();
    const t = await open({ save: () => save.promise });
    t.r.dispatch({ type: "edited" });
    void t.r.save();
    await settle();
    leave(t);
    const answered = await quit();
    expect(puts(t.log)).toEqual(["put [7] h1 5"]);
    save.resolve(written);
    await settle();
    expect(t.log.slice(-1)).toEqual(["drop"]);
    expect(answered.done).toBe(true);
  });

  it("keeps no draft of a save under way for notes that were not to be kept", async () => {
    const save = later<SaveResult>();
    const t = await open({ save: () => save.promise });
    t.r.dispatch({ type: "edited" });
    void t.r.save();
    await settle();
    t.r.discard();
    await quit();
    expect(puts(t.log)).toEqual([]);
    save.resolve(written);
    await settle();
  });

  it("drops a draft that holds just what the file holds, and shows the file as saved", async () => {
    const t = await open({ draft: { bytes: new ArrayBuffer(1), baseHash: "h0", editedMs: 1 } });
    await settle();
    expect(t.log).toEqual(["drop"]);
    expect(t.loads).toEqual([]);
    expect(t.r.state()).toMatchObject({ dirty: false, conflict: null });
  });

  it("waits for an undo under way, and drafts the notes it took back", async () => {
    const unsave = later<UnsaveResult>();
    const t = await open({ unsave: () => unsave.promise });
    t.r.dispatch({ type: "edited" });
    void t.r.save();
    await settle();
    t.log.length = 0;
    t.r.dispatch({ type: "unsave" });
    const answered = await quit();
    expect(answered.done).toBe(false);
    unsave.resolve({ kind: "saved", saved: { hash: "h1", snapshot: null } as FileSaved });
    await settle();
    // The one kept while the undo was out, then the one its answer asks for, on the file as it is again.
    expect(puts(t.log)).toEqual(["put [7] h2 5", "put [7] h1 5"]);
    expect(answered.done).toBe(true);
  });

  /** A tab whose notes are saved (the file is at h2), with the core's undo of that save held. */
  async function undoing(log?: string[]) {
    const unsave = later<UnsaveResult>();
    const t = await open({ unsave: () => unsave.promise, log });
    t.r.dispatch({ type: "edited" });
    void t.r.save();
    await settle();
    t.log.length = 0;
    // From here the test hands out the bytes pdf.js takes.
    t.hold();
    /** Answers the undo, and takes the draft its answer asks for. */
    const answer = async () => {
      unsave.resolve({ kind: "saved", saved: { hash: "h1", snapshot: null } as FileSaved });
      await settle();
      const over = await quit();
      t.release(new Uint8Array([8]));
      await settle();
      expect(over.done).toBe(true);
    };
    return { ...t, answer, unsave };
  }

  for (const [when, first] of [
    ["before", "edited"],
    ["during", "unsave"],
  ] as const) {
    it(`keeps a note added ${when} an undo of a save in a draft, in case the undo is answered too late`, async () => {
      const t = await undoing();
      if (first === "edited") t.r.dispatch({ type: "edited" });
      t.r.dispatch({ type: "unsave" });
      if (first === "unsave") t.r.dispatch({ type: "edited" });
      const answered = await quit();
      t.release(new Uint8Array([8]));
      await settle();
      // On the file as the save wrote it: an undo that goes through brings the draft up under the bar.
      expect(puts(t.log)).toEqual(["put [8] h2 5"]);
      expect(answered.done).toBe(false);
      await t.answer();
    });
  }

  for (const [what, result] of [
    ["is refused", { kind: "conflict" }],
    ["fails", { kind: "refused", line: "a.pdf is in use." }],
  ] as Array<[string, UnsaveResult]>) {
    it(`drops the draft it kept during an undo that then ${what}`, async () => {
      const unsave = later<UnsaveResult>();
      const t = await open({ unsave: () => unsave.promise });
      t.r.dispatch({ type: "edited" });
      void t.r.save();
      await settle();
      t.log.length = 0;
      t.r.dispatch({ type: "unsave" });
      const answered = await quit();
      expect(puts(t.log)).toEqual(["put [7] h2 5"]);
      unsave.resolve(result);
      await settle();
      // Every note is still in the file: left there, the draft would come up over a file somebody has changed since.
      expect(t.log.slice(-1)).toEqual(["drop"]);
      expect(answered.done).toBe(true);
    });
  }

  it("keeps it too for a tab that was left during the undo", async () => {
    const t = await undoing();
    t.r.dispatch({ type: "edited" });
    t.r.dispatch({ type: "unsave" });
    leave(t);
    await quit();
    t.release(new Uint8Array([8]));
    await settle();
    expect(puts(t.log)).toEqual(["put [8] h2 5"]);
    // The tab is gone: the draft its answer asks for comes from the editor it had.
    await t.answer();
  });

  it("does not put the draft of a left tab with nothing new over the next tab's on the same file", async () => {
    const log: string[] = [];
    const a = await undoing(log);
    a.r.dispatch({ type: "unsave" });
    leave(a);
    const b = await open({ log });
    b.hold();
    b.r.dispatch({ type: "edited" });
    await quit();
    // pdf.js hands the next tab its bytes first: whatever the left tab still had to take would land on top of them.
    b.release(new Uint8Array([9]));
    await settle();
    a.release(new Uint8Array([8]));
    await settle();
    expect(puts(log).at(-1)).toBe("put [9] h1 5");
    await a.answer();
  });

  /** A tab left while its save is out, and the next tab on the file, which has drafted a note of its own. */
  async function leftSaving() {
    const log: string[] = [];
    const save = later<SaveResult>();
    const a = await open({ save: () => save.promise, log });
    a.r.dispatch({ type: "edited" });
    void a.r.save();
    await settle();
    leave(a);
    const b = await open({ log });
    b.hold();
    b.r.dispatch({ type: "edited" });
    await vi.advanceTimersByTimeAsync(1500);
    b.release(new Uint8Array([9]));
    await settle();
    log.length = 0;
    return { a, b, log, save };
  }

  it("does not put a left tab's slow save over the next tab's newer draft at a quit", async () => {
    const { log, save } = await leftSaving();
    const answered = await quit();
    expect(log).toEqual([]);
    save.resolve(written);
    await settle();
    expect(answered.done).toBe(true);
  });

  it("does not drop the next tab's draft when a left tab's save is answered well after it", async () => {
    const { log, save } = await leftSaving();
    await vi.advanceTimersByTimeAsync(60_000);
    save.resolve(written);
    await settle();
    expect(log).toEqual([]);
  });

  for (const [what, result] of [
    ["is refused", { kind: "conflict" }],
    ["fails", { kind: "refused", line: "a.pdf is in use." }],
  ] as Array<[string, UnsaveResult]>) {
    it(`does not drop the next tab's draft when the undo of a left tab with nothing unsaved ${what} late`, async () => {
      const log: string[] = [];
      const a = await undoing(log);
      a.r.dispatch({ type: "unsave" });
      leave(a);
      // The next tab's own draft is refused once, and is still to be tried again.
      const b = await open({ log, refusePuts: 1 });
      b.r.dispatch({ type: "edited" });
      await vi.advanceTimersByTimeAsync(1500);
      log.length = 0;
      a.unsave.resolve(result);
      await settle();
      expect(log).toEqual([]);
      await quit();
      expect(log).toEqual(["put [7] h1 5"]);
    });
  }

  it("keeps a left tab's notes in a draft when the next tab saved while they were being taken", async () => {
    const log: string[] = [];
    const save = later<SaveResult>();
    const a = await open({ save: () => save.promise, log });
    a.r.dispatch({ type: "edited" });
    void a.r.save();
    await settle();
    leave(a);
    a.hold();
    save.resolve({ kind: "refused", line: "a.pdf is in use." });
    await settle();
    const b = await open({ log });
    b.r.dispatch({ type: "edited" });
    void b.r.save();
    await settle();
    log.length = 0;
    a.release(new Uint8Array([8]));
    await settle();
    expect(puts(log)).toEqual(["put [8] h1 5"]);
  });

  it("sends a left tab's drop behind its put though the next tab's drop overtook that put", async () => {
    const log: string[] = [];
    const save = later<SaveResult>();
    const put = later();
    const a = await open({ save: () => save.promise, putting: () => put.promise, log });
    a.r.dispatch({ type: "edited" });
    void a.r.save();
    await settle();
    leave(a);
    const b = await open({ log });
    // The quit keeps what the save sends as a draft: that put is on the wire when the next tab drops.
    await quit();
    b.r.discard();
    await settle();
    log.length = 0;
    save.resolve(written);
    await settle();
    put.resolve();
    await settle();
    expect(log).toEqual(["drop"]);
  });

  it("drops the draft an earlier tab put, when the tab that opened on it saves and is left before the answer", async () => {
    const log: string[] = [];
    const a = await open({ log });
    a.r.dispatch({ type: "edited" });
    await vi.advanceTimersByTimeAsync(1500);
    leave(a);
    await settle();
    const save = later<SaveResult>();
    const b = await open({ log, save: () => save.promise, draft: { bytes: new ArrayBuffer(2), baseHash: "h1", editedMs: 1 } });
    await settle();
    void b.r.save();
    await settle();
    leave(b);
    log.length = 0;
    save.resolve(written);
    await settle();
    expect(log).toEqual(["drop"]);
  });

  it("drafts a left tab's notes though the next tab's notes were not to be kept", async () => {
    const log: string[] = [];
    const save = later<SaveResult>();
    const a = await open({ save: () => save.promise, log });
    a.r.dispatch({ type: "edited" });
    void a.r.save();
    await settle();
    leave(a);
    const b = await open({ log });
    b.r.discard();
    await settle();
    log.length = 0;
    save.resolve({ kind: "refused", line: "a.pdf is in use." });
    await settle();
    expect(puts(log)).toEqual(["put [7] h1 5"]);
  });

  it("drafts a left tab's notes though the next tab is open, while it has asked for no draft", async () => {
    const log: string[] = [];
    const save = later<SaveResult>();
    const a = await open({ save: () => save.promise, log });
    a.r.dispatch({ type: "edited" });
    void a.r.save();
    await settle();
    leave(a);
    await open({ log });
    log.length = 0;
    save.resolve({ kind: "refused", line: "a.pdf is in use." });
    await settle();
    expect(puts(log)).toEqual(["put [7] h1 5"]);
  });

  it("drafts again for a tab that is opened again, whoever asked while it was closed", async () => {
    const log: string[] = [];
    const a = await open({ log });
    a.r.close();
    const b = await open({ log });
    b.r.dispatch({ type: "edited" });
    await vi.advanceTimersByTimeAsync(1500);
    await a.r.open();
    log.length = 0;
    a.r.dispatch({ type: "edited" });
    await vi.advanceTimersByTimeAsync(1500);
    expect(puts(log)).toEqual(["put [7] h1 5"]);
  });

  it("keeps a note added during a save for a tab that was left during it", async () => {
    const save = later<SaveResult>();
    const t = await open({ save: () => save.promise });
    t.r.dispatch({ type: "edited" });
    void t.r.save();
    await settle();
    t.hold();
    t.r.dispatch({ type: "edited" });
    leave(t);
    await quit();
    t.release(new Uint8Array([8]));
    await settle();
    expect(puts(t.log)).toEqual(["put [8] h1 5"]);
    save.resolve(written);
    await settle();
    t.release(new Uint8Array([8]));
    await settle();
  });

  it("waits for a copy being written", async () => {
    const copy = later<SaveResult>();
    const t = await open({ save: () => copy.promise });
    t.r.dispatch({ type: "edited" });
    t.r.dispatch({ type: "copy" });
    const answered = await quit();
    expect(t.log.filter((l) => l.startsWith("save"))).toEqual(["save C:\\w\\a (notes).pdf null [7]"]);
    expect(answered.done).toBe(false);
    copy.resolve(written);
    await settle();
    expect(answered.done).toBe(true);
  });

  it("sends a draft the core refused again at the quit", async () => {
    const t = await open({ refusePuts: 1 });
    t.r.dispatch({ type: "edited" });
    await vi.advanceTimersByTimeAsync(1500);
    expect(puts(t.log)).toEqual(["put [7] h1 5"]);
    expect((await quit()).done).toBe(true);
    expect(puts(t.log)).toEqual(["put [7] h1 5", "put [7] h1 5"]);
    // Kept now, so a later quit has nothing to send.
    await quit();
    expect(puts(t.log)).toHaveLength(2);
  });

  for (const [what, result] of [
    ["refused", { kind: "refused", line: "The file is in use." }],
    ["found the file changed", { kind: "conflict", hash: "x" }],
  ] as const) {
    it(`keeps the notes in a draft when the save before the quit is ${what}`, async () => {
      const save = later<SaveResult>();
      const t = await open({ save: () => save.promise });
      t.r.dispatch({ type: "edited" });
      void t.r.save();
      const answered = await quit();
      expect(puts(t.log)).toEqual(["put [7] h1 5"]);
      save.resolve(result);
      await settle();
      // And the draft the answer asks for.
      expect(puts(t.log)).toEqual(["put [7] h1 5", "put [7] h1 5"]);
      expect(answered.done).toBe(true);
    });
  }

  it("takes a draft again when a change came while it was being serialized", async () => {
    const t = await open();
    t.hold();
    t.r.dispatch({ type: "edited" });
    await vi.advanceTimersByTimeAsync(1500);
    t.r.dispatch({ type: "edited" });
    const answered = await quit();
    t.release(new Uint8Array([9]));
    await settle();
    expect(answered.done).toBe(false);
    t.release(new Uint8Array([8]));
    await settle();
    expect(puts(t.log)).toEqual(["put [9] h1 5", "put [8] h1 5"]);
    expect(answered.done).toBe(true);
  });

  it("waits for the draft of a tab that was left just before", async () => {
    const t = await open();
    t.hold();
    t.r.dispatch({ type: "edited" });
    leave(t);
    const answered = await quit();
    expect(answered.done).toBe(false);
    t.release(new Uint8Array([9]));
    await settle();
    expect(puts(t.log)).toEqual(["put [9] h1 5"]);
    expect(answered.done).toBe(true);
  });

  it("waits for a save, and the drop of its draft, of a tab that was left during it", async () => {
    const save = later<SaveResult>();
    const t = await open({ save: () => save.promise });
    t.r.dispatch({ type: "edited" });
    void t.r.save();
    await settle();
    leave(t);
    const answered = await quit();
    expect(answered.done).toBe(false);
    save.resolve({ kind: "saved", saved: { hash: "h2", snapshot: null } as FileSaved });
    await settle();
    expect(t.log.slice(-1)).toEqual(["drop"]);
    expect(answered.done).toBe(true);
  });

  it("tries a draft that failed to serialize once more, at this quit and at the next, and answers", async () => {
    const t = await open({ failSerializes: 3 });
    t.r.dispatch({ type: "edited" });
    await vi.advanceTimersByTimeAsync(1500);
    expect((await quit()).done).toBe(true);
    expect(t.log).toEqual(["serialize", "serialize"]);
    expect((await quit()).done).toBe(true);
    expect((await quit()).done).toBe(true);
    expect(t.log).toEqual(["serialize", "serialize", "serialize", "serialize", "put [7] h1 5"]);
  });
});

describe("a comment being typed when another file is to be shown (#847)", () => {
  beforeEach(() => void vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  /** A runner whose view has a popup with text typed in it: ending it puts the comment on a note, as Done does. */
  function typing() {
    let open = true;
    let kept = 0;
    const t: ReturnType<typeof rig> = rig({
      keepComment: () => {
        if (!open) return false;
        open = false;
        kept++;
        t.r.dispatch({ type: "edited" });
        return true;
      },
    });
    return { ...t, kept: () => kept, reopen: () => (open = true) };
  }

  it("is kept first, so a file that changed on disk raises the bar instead of loading over it", async () => {
    const t = typing();
    t.r.disk("h9", new ArrayBuffer(2));
    expect(t.kept()).toBe(1);
    expect(t.loads).toEqual([]);
    expect(t.r.state()).toMatchObject({ dirty: true, base: { hash: "h1" }, conflict: { hash: "h9" } });
    // Its draft rests on the file the note is on, not on the newer one.
    await vi.advanceTimersByTimeAsync(1500);
    expect(t.log).toContain("put [7] h1 5");
  });

  it("is left open by a read of the same file", () => {
    const t = typing();
    t.r.disk("h1", new ArrayBuffer(1));
    expect(t.kept()).toBe(0);
  });

  it("goes with the other notes when the person reloads the file from the bar", async () => {
    const t = typing();
    t.r.disk("h9", new ArrayBuffer(2));
    t.reopen();
    t.r.dispatch({ type: "reload" });
    expect(t.kept()).toBe(2);
    expect(t.loads).toHaveLength(1);
    expect(t.r.state()).toMatchObject({ dirty: false, conflict: null, base: { hash: "h9" } });
    await vi.advanceTimersByTimeAsync(1500);
    expect(t.log.filter((line) => line.startsWith("put"))).toEqual([]);
  });

  it("is ended by Don't save, so its going later brings no draft back", async () => {
    const t = typing();
    t.r.discard();
    expect(t.kept()).toBe(1);
    await vi.advanceTimersByTimeAsync(1500);
    expect(t.log.filter((line) => line.startsWith("put"))).toEqual([]);
  });
});

// PDF notes have no auto save, so this holds as it stands: nothing but Ctrl+S may write the notes back (#847).
describe("after an undo of a save of PDF notes (#847)", () => {
  beforeEach(() => void vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("losing the focus and a quit keep the notes as a draft and save nothing", async () => {
    const t = rig();
    await t.r.open();
    t.r.dispatch({ type: "edited" });
    void t.r.save();
    await vi.advanceTimersByTimeAsync(0);
    t.r.dispatch({ type: "unsave" });
    await vi.advanceTimersByTimeAsync(0);
    const from = t.log.length;
    t.r.flush();
    await handOverForQuit();
    await vi.advanceTimersByTimeAsync(5000);
    expect(t.log.slice(from).filter((line) => line.startsWith("save "))).toEqual([]);
    expect(t.log.some((line) => line.startsWith("put [7] h1"))).toBe(true);
    expect(t.r.state().dirty).toBe(true);
    t.r.close();
  });
});

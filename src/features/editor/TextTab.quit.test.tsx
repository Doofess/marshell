import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mountHook } from "../../test/hooks";
import type { PaneEntry } from "../../generated/PaneEntry";
import { AUTO_SAVE_MS } from "./autoSave";
import type { DocState } from "./editorDoc";
import { draftAsked, handOverForQuit } from "./quitSave";
import { TextTab, type TextTabCommands } from "./TextTab";

vi.mock("react", async () => ({
  ...(await vi.importActual<object>("react")),
  ...(await import("../../test/hooks")).hooks,
  useImperativeHandle: (ref: { current: unknown }, make: () => unknown) => void (ref.current = make()),
}));

type Kind = "put" | "drop" | "save" | "unsave";

/** A stand-in for the core: it logs each request that writes, and answers it at once unless its kind is held. */
const core = vi.hoisted(() => ({
  log: [] as string[],
  held: new Set<string>(),
  waiting: [] as Array<{ kind: string; answer: () => void }>,
  refuseSaves: false,
  /** How many of the next draft puts the core refuses. */
  refusePuts: 0,
  drafts: [] as Array<{ text: string; base_text: string; base_hash: string | null }>,
  /** The draft a tab finds as it opens. */
  draft: null as { text: string; base_text: string; base_hash: string | null } | null,
  answer<T>(kind: string, value: T): Promise<T> {
    if (!this.held.has(kind)) return Promise.resolve(value);
    return new Promise<T>((resolve) => this.waiting.push({ kind, answer: () => resolve(value) }));
  },
}));
vi.mock("./editorApi", () => ({
  getDraft: async () => core.draft,
  putDraft: (d: { text: string; base_text: string; base_hash: string | null }) => {
    core.log.push(`put ${d.text}`);
    core.drafts.push(d);
    const kept = core.refusePuts === 0;
    if (!kept) core.refusePuts--;
    return core.answer("put", kept);
  },
  dropDraft: (path: string) => {
    // As the real one does: the drop counts as a request for the file's draft.
    draftAsked(path);
    core.log.push("drop");
    return core.answer("drop", undefined);
  },
  saveFile: (_path: string, bytes: Uint8Array, expect: string | null, auto = false) => {
    core.log.push(`${auto ? "auto save" : "save"} ${new TextDecoder().decode(bytes)} over ${expect}`);
    // Only a save the person asked for leaves something to undo.
    const saved = { kind: "saved", saved: { hash: `h${core.log.length}`, snapshot: auto ? null : "s1" } };
    return core.answer("save", core.refuseSaves ? { kind: "refused", line: "The file is in use." } : saved);
  },
  unsaveFile: () => {
    core.log.push("unsave");
    return core.answer("unsave", { kind: "saved", saved: { hash: "h0", snapshot: null } });
  },
  mergeTexts: async () => ({ kind: "refused", line: "" }),
}));

const settle = () => vi.advanceTimersByTimeAsync(0);
/** Answers the oldest held request of a kind. */
async function answer(kind: Kind) {
  const at = core.waiting.findIndex((w) => w.kind === kind);
  expect(at, `a ${kind} is waiting`).toBeGreaterThanOrEqual(0);
  core.waiting.splice(at, 1)[0]!.answer();
  await settle();
}

const mounted: Array<() => void> = [];
const listeners = new Map<string, Set<() => void>>();

async function openTab(o: { autoSave?: boolean } = {}) {
  const commands = { current: null as TextTabCommands | null };
  const entry = { path: "C:\\w\\a.txt", view: "source", line: null, col: null } as PaneEntry;
  let file = { phase: "text" as const, text: "one", hash: "h0", encoding: "utf-8" as const, eol: "lf" as const, readOnly: null };
  let active = true;
  const noop = () => {};
  const h = mountHook(() =>
    TextTab({ entry, file, kind: "text", active, os: "windows", onDirty: noop, commands, announce: noop, refetch: noop, onLink: noop, onKey: noop, onSource: noop, autoSave: o.autoSave }),
  );
  await settle();
  h.flush();
  let open = true;
  const close = () => {
    if (open) h.unmount();
    open = false;
  };
  mounted.push(close);
  return {
    type(text: string) {
      (h.current.props as { onEdit: (t: string) => void }).onEdit(text);
      h.flush();
    },
    save: () => {
      void commands.current!.save();
      h.flush();
    },
    undo: () => {
      expect(commands.current!.undoSave()).toBe(true);
      h.flush();
    },
    discard: () => commands.current!.discard(),
    /** Another tab is selected. */
    switchAway: () => {
      active = false;
      h.rerender();
    },
    /** The window is about to show another session. */
    leaveSession: () => {
      commands.current!.autoSave();
      h.flush();
    },
    /** The window loses focus. */
    blur: () => {
      for (const heard of listeners.get("blur") ?? []) heard();
      h.flush();
    },
    /** The next read of the file comes in. */
    read: (text: string, hash: string) => {
      file = { ...file, text, hash };
      h.rerender();
    },
    doc: () => (h.flush() as { props: { doc: DocState } }).props.doc,
    close,
  };
}

/** The quit's hand-over, and whether the page would have answered it. */
async function quit() {
  const answered = { done: false };
  void handOverForQuit().then(() => (answered.done = true));
  await settle();
  return answered;
}

describe("a text tab hands over its unsaved edits at a quit (#782)", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    core.log.length = 0;
    core.held.clear();
    core.waiting.length = 0;
    core.refuseSaves = false;
    core.refusePuts = 0;
    core.drafts.length = 0;
    core.draft = null;
    listeners.clear();
    const kept = new Map<string, string>();
    vi.stubGlobal("localStorage", { getItem: (k: string) => kept.get(k) ?? null, setItem: (k: string, v: string) => void kept.set(k, v), removeItem: (k: string) => void kept.delete(k) });
    const target = {
      addEventListener: (type: string, cb: () => void) => void (listeners.get(type) ?? listeners.set(type, new Set()).get(type)!).add(cb),
      removeEventListener: (type: string, cb: () => void) => void listeners.get(type)?.delete(cb),
    };
    vi.stubGlobal("window", target);
    vi.stubGlobal("document", { ...target, visibilityState: "visible", activeElement: null });
  });
  afterEach(async () => {
    core.held.clear();
    for (const w of core.waiting.splice(0)) w.answer();
    for (const close of mounted.splice(0)) close();
    await settle();
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it("answers at once with nothing unsaved", async () => {
    await openTab({ autoSave: true });
    const answered = await quit();
    expect(answered.done).toBe(true);
    expect(core.log).toEqual([]);
  });

  it("sends the draft of an edit younger than DRAFT_MS, and waits until it is answered", async () => {
    const tab = await openTab();
    core.held.add("put");
    tab.type("two");
    const answered = await quit();
    expect(core.log).toEqual(["put two"]);
    expect(answered.done).toBe(false);
    await answer("put");
    expect(answered.done).toBe(true);
  });

  it("with auto save on, saves too and waits for the drop of the draft", async () => {
    const tab = await openTab({ autoSave: true });
    core.held.add("save").add("drop");
    tab.type("two");
    const answered = await quit();
    expect(core.log).toEqual(["auto save two over h0", "put two"]);
    await answer("save");
    expect(core.log.slice(2)).toEqual(["drop"]);
    expect(answered.done).toBe(false);
    await answer("drop");
    expect(answered.done).toBe(true);
  });

  it("waits for a save under way, and then for the drop of its draft", async () => {
    const tab = await openTab();
    core.held.add("save").add("drop");
    tab.type("two");
    tab.save();
    await settle();
    const answered = await quit();
    expect(core.log).toEqual(["save two over h0", "put two"]);
    expect(answered.done).toBe(false);
    await answer("save");
    expect(core.log).toEqual(["save two over h0", "put two", "drop"]);
    expect(answered.done).toBe(false);
    await answer("drop");
    expect(answered.done).toBe(true);
  });

  it("with auto save on, saves what was typed during a save once that one is answered", async () => {
    const tab = await openTab({ autoSave: true });
    core.held.add("save");
    tab.type("two");
    tab.save();
    tab.type("three");
    const answered = await quit();
    expect(core.log).toEqual(["save two over h0", "put three"]);
    await answer("save");
    // Its draft goes again with the new base, and the save that is now due goes over what the first one wrote.
    expect(core.log.slice(2)).toEqual([expect.stringMatching(/^auto save three over h\d+$/), "put three"]);
    expect(answered.done).toBe(false);
    await answer("save");
    expect(core.log.slice(4)).toEqual(["drop"]);
    expect(answered.done).toBe(true);
  });

  it("keeps the draft of a refused save and does not send that save again", async () => {
    const tab = await openTab({ autoSave: true });
    core.refuseSaves = true;
    tab.type("two");
    const answered = await quit();
    expect(core.log).toEqual(["auto save two over h0", "put two"]);
    expect(answered.done).toBe(true);
  });

  it("waits for the last draft of a tab that was closed just before", async () => {
    const tab = await openTab();
    core.held.add("put");
    tab.type("two");
    tab.close();
    const answered = await quit();
    expect(core.log).toEqual(["put two"]);
    expect(answered.done).toBe(false);
    await answer("put");
    expect(answered.done).toBe(true);
  });

  it("sends what a tab closed during a save had typed since, without its timer", async () => {
    const tab = await openTab();
    core.held.add("save");
    tab.type("two");
    tab.save();
    tab.type("three");
    tab.close();
    const answered = await quit();
    expect(answered.done).toBe(false);
    await answer("save");
    // The draft of what was typed since the save, after the one the tab sent as it went.
    expect(core.log).toEqual(["save two over h0", "put three", "put three"]);
    expect(answered.done).toBe(true);
  });

  it("sends one save when the window's blur comes with the quit", async () => {
    const tab = await openTab({ autoSave: true });
    core.held.add("save");
    tab.type("two");
    for (const blur of listeners.get("blur")!) blur();
    await settle();
    const answered = await quit();
    expect(core.log.filter((l) => l.includes("save"))).toEqual(["auto save two over h0"]);
    await answer("save");
    expect(core.log.filter((l) => l.includes("save"))).toHaveLength(1);
    expect(answered.done).toBe(true);
  });

  it("hands over again at a second quit", async () => {
    const tab = await openTab();
    tab.type("two");
    expect((await quit()).done).toBe(true);
    tab.type("three");
    expect((await quit()).done).toBe(true);
    expect(core.log).toEqual(["put two", "put three"]);
  });

  /** A tab whose "two" is saved over "one", so the save can be undone. */
  async function savedTab(o: { autoSave?: boolean } = {}) {
    const tab = await openTab(o);
    tab.type("two");
    tab.save();
    await settle();
    tab.doc();
    core.log.length = 0;
    core.drafts.length = 0;
    return tab;
  }

  it("waits for an undo under way, and drafts the text it took back", async () => {
    const tab = await savedTab();
    core.held.add("unsave");
    tab.undo();
    const answered = await quit();
    expect(core.log).toEqual(["unsave"]);
    expect(answered.done).toBe(false);
    await answer("unsave");
    // The read of the file has not come in; the draft rests on the file as the undo left it.
    expect(core.log).toEqual(["unsave", "put two"]);
    expect(core.drafts).toEqual([expect.objectContaining({ text: "two", base_text: "one", base_hash: "h0" })]);
    expect(answered.done).toBe(true);
    tab.read("one", "h0");
    expect(tab.doc()).toMatchObject({ text: "two", dirty: true, conflict: null });
  });

  it("drafts it also for a tab left before the undo was answered, which reads the file no more", async () => {
    const tab = await savedTab();
    core.held.add("unsave");
    tab.undo();
    tab.close();
    const answered = await quit();
    await answer("unsave");
    expect(core.log).toEqual(["unsave", "put two"]);
    expect(answered.done).toBe(true);
  });

  it("does not put the text a left tab's undo took back over the next tab's draft", async () => {
    const left = await savedTab();
    core.held.add("unsave");
    left.undo();
    left.close();
    const next = await openTab();
    next.type("three");
    await quit();
    await answer("unsave");
    expect(core.log).toEqual(["unsave", "put three"]);
  });

  for (const [what, typed] of [
    ["drop", null],
    ["put over", "older"],
  ] as const) {
    it(`does not ${what} the next tab's draft when a left tab's save is answered after it`, async () => {
      const left = await openTab();
      core.held.add("save");
      left.type("two");
      left.save();
      if (typed) left.type(typed);
      left.close();
      await settle();
      const next = await openTab();
      next.type("three");
      await vi.advanceTimersByTimeAsync(400);
      core.log.length = 0;
      await vi.advanceTimersByTimeAsync(60_000);
      await answer("save");
      await vi.advanceTimersByTimeAsync(400);
      expect(core.log).toEqual([]);
    });
  }

  it("drafts a left tab's text though the next tab is open, while it has asked for no draft", async () => {
    const left = await savedTab();
    core.held.add("unsave");
    left.undo();
    left.close();
    await openTab();
    await answer("unsave");
    await vi.advanceTimersByTimeAsync(400);
    expect(core.log).toEqual(["unsave", "put two"]);
  });

  it("drafts a left tab's text when the next tab's only request for the file was a drop", async () => {
    const left = await savedTab();
    core.held.add("unsave");
    left.undo();
    left.close();
    const next = await openTab();
    next.type("onex");
    next.type("one");
    await settle();
    await answer("unsave");
    await vi.advanceTimersByTimeAsync(400);
    expect(core.log).toEqual(["unsave", "drop", "put two"]);
  });

  it("drafts a left tab's text once the next tab has put a draft and then saved", async () => {
    const left = await savedTab();
    core.held.add("unsave");
    left.undo();
    left.close();
    const next = await openTab();
    next.type("three");
    await vi.advanceTimersByTimeAsync(400);
    next.save();
    await settle();
    next.doc();
    await answer("unsave");
    await vi.advanceTimersByTimeAsync(400);
    expect(core.log).toEqual(["unsave", "put three", "save three over h0", "drop", "put two"]);
  });

  it("keeps what was typed during an undo of a save in a draft, in case the undo is answered too late", async () => {
    const tab = await savedTab();
    core.held.add("unsave");
    tab.undo();
    tab.type("three");
    const answered = await quit();
    expect(core.log).toEqual(["unsave", "put three"]);
    expect(answered.done).toBe(false);
    await answer("unsave");
    expect(answered.done).toBe(true);
  });

  /** A tab with a save of "two" out and "three" typed since. */
  async function savingTab() {
    const tab = await openTab();
    core.held.add("save");
    tab.type("two");
    tab.save();
    tab.type("three");
    return tab;
  }

  it("writes no draft for a save answered after the edits were not kept", async () => {
    const tab = await savingTab();
    tab.discard();
    tab.close();
    await answer("save");
    await vi.advanceTimersByTimeAsync(400);
    expect((await quit()).done).toBe(true);
    expect(core.log).toEqual(["save two over h0", "drop"]);
  });

  it("drafts again once a tab whose edits were not to be kept goes on being edited", async () => {
    const tab = await savingTab();
    tab.discard();
    tab.type("four");
    await settle();
    core.log.length = 0;
    await answer("save");
    await vi.advanceTimersByTimeAsync(400);
    expect(core.log).toEqual(["put four"]);
  });

  // The quit's hand-over alone: the window's blur is not fired here, and with auto save on it does save the text again,
  // as it did before #782.
  it("with auto save on, the hand-over itself does not save the undone text again", async () => {
    const tab = await savedTab({ autoSave: true });
    tab.undo();
    await settle();
    tab.doc();
    expect((await quit()).done).toBe(true);
    expect(core.log).toEqual(["unsave", "put two"]);
  });

  it("writes no draft for an undo answered after the edits were not kept", async () => {
    const tab = await savedTab();
    tab.type("three");
    core.held.add("unsave");
    tab.undo();
    tab.discard();
    const answered = await quit();
    await answer("unsave");
    expect(core.log.filter((l) => l.startsWith("put"))).toEqual([]);
    expect(answered.done).toBe(true);
  });

  /** A tab whose draft of "two" the core has refused. */
  async function refusedTab() {
    core.refusePuts = 1;
    const tab = await openTab();
    tab.type("two");
    await vi.advanceTimersByTimeAsync(400);
    expect(core.log).toEqual(["put two"]);
    core.log.length = 0;
    return tab;
  }

  it("sends a draft the core refused again at the quit", async () => {
    await refusedTab();
    core.held.add("put");
    const answered = await quit();
    expect(core.log).toEqual(["put two"]);
    expect(answered.done).toBe(false);
    await answer("put");
    expect(answered.done).toBe(true);
  });

  it("sends it again when the refusal comes during the quit", async () => {
    core.refusePuts = 1;
    const tab = await openTab();
    core.held.add("put");
    tab.type("two");
    const answered = await quit();
    await answer("put");
    expect(core.log).toEqual(["put two", "put two"]);
    expect(answered.done).toBe(false);
    await answer("put");
    expect(answered.done).toBe(true);
  });

  it("sends a draft that keeps being refused once more at each quit, and answers", async () => {
    await refusedTab();
    core.refusePuts = 10;
    expect((await quit()).done).toBe(true);
    expect(core.log).toEqual(["put two"]);
    expect((await quit()).done).toBe(true);
    expect(core.log).toEqual(["put two", "put two"]);
  });

  it("does not send a refused draft again once it was not to be kept", async () => {
    const tab = await refusedTab();
    tab.discard();
    await quit();
    expect(core.log).toEqual(["drop"]);
  });

  it("does not send a refused draft over a newer one of the same file, from the tab that took over", async () => {
    const left = await refusedTab();
    left.close();
    await settle();
    core.log.length = 0;
    const next = await openTab();
    next.type("three");
    const answered = await quit();
    expect(core.log).toEqual(["put three"]);
    expect(answered.done).toBe(true);
  });

  /** A tab with auto save on whose save of "two" was then undone: the file holds "one" again, the editor "two". */
  async function undoneTab() {
    const tab = await openTab({ autoSave: true });
    tab.type("two");
    tab.save();
    await settle();
    // Drawn again, so the tab knows of the save it can undo.
    tab.doc();
    tab.undo();
    await settle();
    tab.doc();
    core.log.length = 0;
    return tab;
  }
  const saves = () => core.log.filter((line) => /^(auto )?save /.test(line));

  it("after an undone save, auto save writes nothing back: not by its timer, a blur, a tab switch, another session or a quit (#847)", async () => {
    const tab = await undoneTab();
    await vi.advanceTimersByTimeAsync(AUTO_SAVE_MS);
    tab.blur();
    tab.switchAway();
    tab.leaveSession();
    const answered = await quit();
    expect(saves()).toEqual([]);
    expect(answered.done).toBe(true);
    expect(tab.doc()).toMatchObject({ text: "two", dirty: true });
    expect(core.drafts.at(-1)).toMatchObject({ text: "two", base_text: "one" });
  });

  it("saves again after the next edit that follows an undone save (#847)", async () => {
    const tab = await undoneTab();
    tab.type("three");
    await vi.advanceTimersByTimeAsync(AUTO_SAVE_MS);
    expect(saves()).toEqual(["auto save three over h0"]);
  });

  /** The undone tab goes, and another opens on the draft it left: another session and back, or StackADE's next start. */
  async function drawnAgain(before: (draft: NonNullable<typeof core.draft>) => NonNullable<typeof core.draft> = (d) => d) {
    const first = await undoneTab();
    await quit();
    first.close();
    await settle();
    core.draft = before(core.drafts.at(-1)!);
    const again = await openTab({ autoSave: true });
    core.log.length = 0;
    return again;
  }

  it("still waits in a tab drawn again from its draft (#847)", async () => {
    const tab = await drawnAgain();
    await vi.advanceTimersByTimeAsync(AUTO_SAVE_MS);
    tab.blur();
    expect(saves()).toEqual([]);
    expect(tab.doc()).toMatchObject({ text: "two", dirty: true });
  });

  it("saves a draft that holds other text than the one undone, as before (#847)", async () => {
    await drawnAgain((draft) => ({ ...draft, text: "other" }));
    await vi.advanceTimersByTimeAsync(AUTO_SAVE_MS);
    expect(saves()).toEqual(["auto save other over h0"]);
  });
});

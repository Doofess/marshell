import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mountHook } from "../../test/hooks";
import type { PaneEntry } from "../../generated/PaneEntry";
import { handOverForQuit } from "./quitSave";
import { TextTab, type TextTabCommands } from "./TextTab";

vi.mock("react", async () => ({
  ...(await vi.importActual<object>("react")),
  ...(await import("../../test/hooks")).hooks,
  useImperativeHandle: (ref: { current: unknown }, make: () => unknown) => void (ref.current = make()),
}));

type Kind = "put" | "drop" | "save";

/** A stand-in for the core: it logs each request that writes, and answers it at once unless its kind is held. */
const core = vi.hoisted(() => ({
  log: [] as string[],
  held: new Set<string>(),
  waiting: [] as Array<{ kind: string; answer: () => void }>,
  refuseSaves: false,
  answer<T>(kind: string, value: T): Promise<T> {
    if (!this.held.has(kind)) return Promise.resolve(value);
    return new Promise<T>((resolve) => this.waiting.push({ kind, answer: () => resolve(value) }));
  },
}));
vi.mock("./editorApi", () => ({
  getDraft: async () => null,
  putDraft: (d: { text: string }) => {
    core.log.push(`put ${d.text}`);
    return core.answer("put", true);
  },
  dropDraft: () => {
    core.log.push("drop");
    return core.answer("drop", undefined);
  },
  saveFile: (_path: string, bytes: Uint8Array, expect: string | null, auto = false) => {
    core.log.push(`${auto ? "auto save" : "save"} ${new TextDecoder().decode(bytes)} over ${expect}`);
    const saved = { kind: "saved", saved: { hash: `h${core.log.length}`, snapshot: null } };
    return core.answer("save", core.refuseSaves ? { kind: "refused", line: "The file is in use." } : saved);
  },
  unsaveFile: async () => ({ kind: "conflict" }),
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
  const file = { phase: "text" as const, text: "one", hash: "h0", encoding: "utf-8" as const, eol: "lf" as const, readOnly: null };
  const noop = () => {};
  const h = mountHook(() =>
    TextTab({ entry, file, kind: "text", active: true, os: "windows", onDirty: noop, commands, announce: noop, refetch: noop, onLink: noop, onKey: noop, onSource: noop, autoSave: o.autoSave }),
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
    listeners.clear();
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
});

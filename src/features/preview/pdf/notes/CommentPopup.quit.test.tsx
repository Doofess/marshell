import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { elements, mountHook } from "../../../../test/hooks";
import { handOverForQuit, onQuit } from "../../../editor/quitSave";
import { CommentPopup } from "./CommentPopup";
import { createNotesRunner } from "./useNotes";

vi.mock("react", async () => ({ ...(await vi.importActual<object>("react")), ...(await import("../../../../test/hooks")).hooks }));
vi.mock("../../../browser/pageCover", () => ({ useCoverPage: () => {} }));

class FakeNode {}
/** The listeners for a press anywhere in the page. */
let presses: Array<(e: unknown) => void> = [];
/** A pointer goes down outside the popup: on the pages, another note, a tab, the window's X. */
const pressOutside = () => [...presses].forEach((f) => f({ target: new FakeNode() }));

beforeEach(() => {
  presses = [];
  vi.stubGlobal("Node", FakeNode);
  vi.stubGlobal("document", {
    activeElement: null,
    body: null,
    addEventListener: (type: string, f: (e: unknown) => void) => void (type === "pointerdown" && presses.push(f)),
    removeEventListener: (_type: string, f: (e: unknown) => void) => void (presses = presses.filter((p) => p !== f)),
  });
});
afterEach(() => vi.unstubAllGlobals());

/** The popup on a note whose comment is `had`, with `typed` in its box. */
function popup(had: string, typed: string, done?: (text: string | null) => void, keep?: { current: (() => boolean) | null }) {
  const answers: Array<string | null> = [];
  const onClose = vi.fn();
  const note = { focus: vi.fn() } as unknown as HTMLElement;
  const request = {
    page: 1,
    anchor: {} as DOMRect,
    note,
    text: had,
    done: (text: string | null) => {
      answers.push(text);
      done?.(text);
    },
  };
  let key: (e: unknown) => void = () => {};
  const root = {
    parentElement: null,
    contains: () => false,
    addEventListener: (type: string, f: (e: unknown) => void) => void (type === "keydown" && (key = f)),
    removeEventListener: () => {},
  };
  const box = { value: typed, focus: () => {}, setSelectionRange: () => {} };
  const h = mountHook(() => {
    const tree = CommentPopup({ request, onClose, keep });
    // The page sets the refs before the effects run.
    (tree.props.ref as { current: unknown }).current = root;
    (elements(tree).find((e) => e.type === "textarea")!.props.ref as { current: unknown }).current = box;
    return tree;
  });
  const click = (label: string) => elements(h.current).find((e) => e.type === "button" && e.props.children === label)!.props.onClick();
  const press = (k: string) => key({ key: k, ctrlKey: false, metaKey: false, altKey: false, shiftKey: false, preventDefault: () => {}, stopPropagation: () => {} });
  return { h, answers, onClose, click, press };
}

describe("a press outside a note's comment popup (#782)", () => {
  it("keeps what was typed, as Done does", () => {
    const t = popup("", "see the table");
    pressOutside();
    expect(t.answers).toEqual(["see the table"]);
    expect(t.onClose).toHaveBeenCalledOnce();
    t.h.unmount();
  });

  it("deletes the comment whose text was taken out, as Done does", () => {
    const t = popup("as it was", "");
    pressOutside();
    expect(t.answers).toEqual([""]);
    t.h.unmount();
  });

  it("keeps it once, though the popup then goes", () => {
    const t = popup("", "see the table");
    pressOutside();
    t.h.unmount();
    expect(t.answers).toEqual(["see the table"]);
    expect(t.onClose).toHaveBeenCalledOnce();
  });

  // A PDF keeps the line breaks it was written with; a textarea's value has only "\n".
  for (const [had, typed] of [["", ""], ["as it was", "as it was"], ["one\r\ntwo", "one\ntwo"], ["one\rtwo", "one\ntwo"]]) {
    it(`changes nothing in an untouched popup, on the comment ${JSON.stringify(had)}`, () => {
      const t = popup(had!, typed!);
      pressOutside();
      expect(t.answers).toEqual([null]);
      expect(t.onClose).toHaveBeenCalledOnce();
      t.h.unmount();
    });
  }

  it("has the text in the draft a quit hands over after a click on the window's X", async () => {
    let comment = "";
    const drafts: string[] = [];
    const editor = { save: async () => new TextEncoder().encode(comment), markSaved: () => {}, editing: () => false, escape: () => false };
    const api = {
      getPdfDraft: async () => null,
      putPdfDraft: async (_path: string, bytes: Uint8Array) => {
        drafts.push(new TextDecoder().decode(bytes));
        return "kept" as const;
      },
      dropDraft: async () => {},
      saveFile: async () => ({ kind: "refused" as const, line: "" }),
      unsaveFile: async () => ({ kind: "refused" as const, line: "" }),
    };
    const runner = createNotesRunner({ hash: "h1", bytes: new ArrayBuffer(1) }, { path: "C:\\w\\a.pdf", name: "a.pdf", editor: () => editor, load: () => {}, announce: () => {}, openCopy: () => {}, api });
    await runner.open();
    const t = popup("", "see the table", (text) => {
      if (text === null) return;
      comment = text;
      runner.dispatch({ type: "edited" });
    });
    // The X is outside the popup: its press comes first, then the shell's `quit-save`.
    pressOutside();
    await handOverForQuit();
    expect(drafts).toEqual(["see the table"]);
    t.h.unmount();
    runner.discard();
    runner.close();
  });
});

describe("a note's comment popup that the view ends (#847)", () => {
  it("keeps what was typed, once", () => {
    const keep = { current: null as (() => boolean) | null };
    const t = popup("", "see the table", undefined, keep);
    expect(keep.current!()).toBe(true);
    expect(keep.current!()).toBe(false);
    t.h.unmount();
    expect(t.answers).toEqual(["see the table"]);
  });

  it("is left open with nothing typed in it", () => {
    const keep = { current: null as (() => boolean) | null };
    const t = popup("as it was", "as it was", undefined, keep);
    expect(keep.current!()).toBe(false);
    expect(t.answers).toEqual([]);
    t.h.unmount();
  });
});

describe("Cancel and Esc in a note's comment popup", () => {
  it("drop what was typed", () => {
    for (const drop of [(t: ReturnType<typeof popup>) => t.click("Cancel"), (t: ReturnType<typeof popup>) => t.press("Escape")]) {
      const t = popup("as it was", "something else");
      drop(t);
      expect(t.answers).toEqual([null]);
      t.h.unmount();
    }
  });
});

describe("a note's comment still being typed at a quit (#782)", () => {
  it("is ended as Done, before any tab sends its draft", async () => {
    const t = popup("", "see the table");
    const seen: number[] = [];
    // The tab that drafts the notes, which was there before the popup.
    const forget = onQuit({ send: () => void seen.push(t.answers.length) });
    await handOverForQuit();
    forget();
    t.h.unmount();
    expect(t.answers).toEqual(["see the table"]);
    expect(t.onClose).toHaveBeenCalledOnce();
    expect(seen).toEqual([1]);
  });

  it("with nothing typed in it is left open, so no note counts as changed", async () => {
    const t = popup("as it was", "as it was");
    await handOverForQuit();
    expect(t.answers).toEqual([]);
    expect(t.onClose).not.toHaveBeenCalled();
    t.h.unmount();
  });

  // A PDF keeps the line breaks it was written with; a textarea's value has only "\n".
  for (const had of ["one\rtwo", "one\r\ntwo"]) {
    it(`is left open when only its line breaks differ, as in ${JSON.stringify(had)}`, async () => {
      const t = popup(had, "one\ntwo");
      await handOverForQuit();
      expect(t.answers).toEqual([]);
      t.h.unmount();
    });
  }
});

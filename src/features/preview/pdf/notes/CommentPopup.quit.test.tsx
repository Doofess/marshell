import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { elements, mountHook } from "../../../../test/hooks";
import { handOverForQuit, onQuit } from "../../../editor/quitSave";
import { CommentPopup } from "./CommentPopup";

vi.mock("react", async () => ({ ...(await vi.importActual<object>("react")), ...(await import("../../../../test/hooks")).hooks }));
vi.mock("../../../browser/pageCover", () => ({ useCoverPage: () => {} }));

/** The popup on a note whose comment is `had`, with `typed` in its box. */
function popup(had: string, typed: string) {
  const answers: Array<string | null> = [];
  const onClose = vi.fn();
  const note = { focus: vi.fn() } as unknown as HTMLElement;
  const request = { page: 1, anchor: {} as DOMRect, note, text: had, done: (text: string | null) => void answers.push(text) };
  const h = mountHook(() => CommentPopup({ request, onClose }));
  const box = elements(h.current).find((e) => e.type === "textarea")!;
  (box.props.ref as { current: unknown }).current = { value: typed };
  return { h, answers, onClose };
}

describe("a note's comment still being typed at a quit (#782)", () => {
  beforeEach(() => vi.stubGlobal("document", { activeElement: null, body: null }));
  afterEach(() => vi.unstubAllGlobals());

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

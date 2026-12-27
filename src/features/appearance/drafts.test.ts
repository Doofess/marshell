import { describe, expect, it } from "vitest";
import type { Appearance } from "../../generated/Appearance";
import { applyChosenFont, chooseFont, draftsOf, NO_FONT, refill, type FontDraft } from "./drafts";
import { DEFAULT_APPEARANCE } from "./rootState";

const loaded = { ...DEFAULT_APPEARANCE, terminal_font: { family: "Cascadia Mono", size: 16 } };

describe("refill", () => {
  it("fields opened before the settings loaded pick up the loaded values", () => {
    const before = draftsOf(DEFAULT_APPEARANCE);
    expect(before.size.text).toBe("13");
    expect(refill(before, loaded, null).size.text).toBe("16");
  });

  it("leaves the field that has focus alone", () => {
    const typing = { size: { text: "1", reason: null } };
    expect(refill(typing, loaded, "size").size.text).toBe("1");
  });

  it("holds only the size", () => expect(Object.keys(draftsOf(DEFAULT_APPEARANCE))).toEqual(["size"]));
});

/** A section's font draft with a core whose saves are answered by hand, in the order they were sent. */
function picker() {
  let draft: FontDraft = NO_FONT;
  const sent: Appearance[] = [];
  const answers: ((failure: string | null) => void)[] = [];
  const save = (next: Appearance) => {
    sent.push(next);
    return new Promise<string | null>((resolve) => answers.push(resolve));
  };
  return {
    get draft() {
      return draft;
    },
    sent,
    choose: (name: string) => (draft = chooseFont(draft, name)),
    apply: (appearance: Appearance = DEFAULT_APPEARANCE) => applyChosenFont(draft, appearance, save, (change) => (draft = change(draft))),
    async answer(failure: string | null) {
      answers.shift()!(failure);
      await Promise.resolve();
    },
  };
}

describe("the chosen terminal font", () => {
  it("is only chosen: nothing is saved until Apply", () => {
    const p = picker();
    p.choose("Consolas");
    expect(p.draft).toEqual({ choice: "Consolas", apply: null });
    expect(p.sent).toEqual([]);
  });

  it("is saved by Apply, with every other setting as it is", async () => {
    const p = picker();
    p.choose("Consolas");
    p.apply(loaded);
    expect(p.sent).toEqual([{ ...loaded, terminal_font: { family: "Consolas", size: 16 } }]);
    expect(p.draft.apply).toEqual({ name: "Consolas", underWay: true, failure: null });
    await p.answer(null);
    expect(p.draft).toEqual({ choice: "Consolas", apply: { name: "Consolas", underWay: false, failure: null } });
  });

  it("keeps the choice and why when the save fails, and can be applied again", async () => {
    const p = picker();
    p.choose("Consolas");
    p.apply();
    await p.answer("offline");
    expect(p.draft).toEqual({ choice: "Consolas", apply: { name: "Consolas", underWay: false, failure: "offline" } });
    p.apply();
    expect(p.draft.apply).toEqual({ name: "Consolas", underWay: true, failure: null });
    expect(p.sent).toHaveLength(2);
  });

  it("sends nothing with nothing chosen, or while an Apply is under way", () => {
    const p = picker();
    p.apply();
    expect(p.sent).toEqual([]);
    p.choose("Consolas");
    p.apply();
    p.apply();
    p.choose("Cascadia Mono");
    p.apply();
    expect(p.sent).toHaveLength(1);
    expect(p.draft.apply?.name).toBe("Consolas");
  });

  it("drops the word of an Apply once another font is chosen, and keeps it when the same one is", async () => {
    const p = picker();
    p.choose("Consolas");
    p.apply();
    await p.answer(null);
    p.choose("Consolas");
    expect(p.draft.apply?.name).toBe("Consolas");
    p.choose("Cascadia Mono");
    expect(p.draft).toEqual({ choice: "Cascadia Mono", apply: null });
  });

  it("says nothing of an Apply that succeeds after another font was chosen", async () => {
    const p = picker();
    p.choose("Consolas");
    p.apply();
    p.choose("Cascadia Mono");
    await p.answer(null);
    expect(p.draft).toEqual({ choice: "Cascadia Mono", apply: null });
  });

  it("still says an Apply that fails after another font was chosen", async () => {
    const p = picker();
    p.choose("Consolas");
    p.apply();
    p.choose("Cascadia Mono");
    await p.answer("offline");
    expect(p.draft).toEqual({ choice: "Cascadia Mono", apply: { name: "Consolas", underWay: false, failure: "offline" } });
  });
});

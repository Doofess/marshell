import { describe, expect, it } from "vitest";
import { draftsOf, refill } from "./drafts";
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

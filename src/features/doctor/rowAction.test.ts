import { describe, expect, it } from "vitest";
import { actionLabel, actionName } from "./rowAction";

describe("a row's action button", () => {
  it("labels Use this copy's text, and says Preparing while the plan is made", () => {
    expect(actionLabel("useCopy", false)).toBe("Use this copy's text");
    expect(actionLabel("useCopy", true)).toBe("Preparing…");
  });
  it("names the button with the row's title after the visible label", () => {
    expect(actionName("useCopy", "T", false)).toBe("Use this copy's text: T");
    expect(actionName("useCopy", "T", true)).toBe("Preparing…: T");
  });
});

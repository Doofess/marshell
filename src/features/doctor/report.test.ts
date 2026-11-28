import { describe, expect, it } from "vitest";
import { DOCTOR_CLEAR, DOCTOR_PROBLEMS, DOCTOR_REPORT } from "./fixtures";
import { afterFixMessage, counts, fixHeadline, groups, initialSelection, listNames, selectedFixable } from "./report";

describe("counts", () => {
  it("counts issues, not Info, and splits fixable from not; offered counts every fixable item", () => {
    expect(counts(DOCTOR_REPORT)).toEqual({ issues: 3, fixable: 2, unfixable: 1, offered: 3 });
    expect(counts(DOCTOR_PROBLEMS)).toMatchObject({ unfixable: 2, fixable: 0 });
    expect(counts(DOCTOR_CLEAR)).toEqual({ issues: 0, fixable: 0, unfixable: 0, offered: 0 });
  });
});
describe("initialSelection", () => {
  it("pre-checks fixable Broken items only", () => {
    expect([...initialSelection(DOCTOR_REPORT)].sort()).toEqual(["hooks.claude", "hooks.codex@Ubuntu"]);
  });
  it("keeps the earlier choice for an id in the previous report, and decides new ids afresh", () => {
    const prevReport = { ...DOCTOR_REPORT, items: DOCTOR_REPORT.items.filter((i) => i.id !== "hooks.codex@Ubuntu") };
    const prev = new Set(["retention.claude"]);
    const sel = initialSelection(DOCTOR_REPORT, prev, prevReport);
    expect(sel.has("hooks.claude")).toBe(false);
    expect(sel.has("retention.claude")).toBe(true);
    expect(sel.has("hooks.codex@Ubuntu")).toBe(true);
  });
  it("leaves an unchecked Broken item unchecked, and keeps the person's choice once it was in the previous report", () => {
    const first = DOCTOR_REPORT.items[0]!;
    const ghost = { ...first, id: "mcp.codex.ab12cd34", unchecked: true };
    const report = { ...DOCTOR_REPORT, items: [...DOCTOR_REPORT.items, ghost] };
    expect(initialSelection(report).has(ghost.id)).toBe(false);
    expect(initialSelection(report).has("hooks.claude")).toBe(true);
    expect(initialSelection(report, new Set([ghost.id]), report).has(ghost.id)).toBe(true);
  });
  it("never selects an item that cannot be fixed", () => {
    expect(initialSelection(DOCTOR_PROBLEMS).size).toBe(0);
  });
});
describe("selectedFixable", () => {
  it("returns the fixable items whose id is selected", () => {
    expect(selectedFixable(DOCTOR_REPORT, new Set(["hooks.claude", "hooks.antigravity", "managed.claude"])).map((i) => i.id)).toEqual(["hooks.claude"]);
  });
});
describe("fixHeadline", () => {
  it("pluralises", () => {
    expect(fixHeadline(1)).toBe("Fix 1 issue");
    expect(fixHeadline(3)).toBe("Fix 3 issues");
  });
});
describe("groups", () => {
  it("orders Broken, Waste, Info and drops the empty ones", () => {
    // Nothing in 7a is Waste yet, so one Broken item stands in for it, listed last.
    const first = DOCTOR_REPORT.items[0]!;
    const withWaste = { ...DOCTOR_REPORT, items: [...DOCTOR_REPORT.items, { ...first, id: "waste.one", group: "waste" as const }] };
    expect(groups(withWaste).map((g) => [g.heading, g.items.length])).toEqual([["Broken", 3], ["Waste", 1], ["Info", 2]]);
    expect(groups(DOCTOR_PROBLEMS).map((g) => g.heading)).toEqual(["Broken"]);
    expect(groups(DOCTOR_CLEAR)).toEqual([]);
  });
});
describe("listNames", () => {
  it("joins names in the order given with and", () => {
    expect(listNames(["a"])).toBe("a");
    expect(listNames(["b", "a"])).toBe("b and a");
    expect(listNames(["b", "a", "c"])).toBe("b, a and c");
  });
});
describe("afterFixMessage", () => {
  it("words the result singular and plural, with or without a restart", () => {
    expect(afterFixMessage(4, ["a", "b"])).toBe("Fixed 4 issues. 2 terminals pick this up after a restart.");
    expect(afterFixMessage(1, ["a"])).toBe("Fixed 1 issue. 1 terminal picks this up after a restart.");
    expect(afterFixMessage(2, [])).toBe("Fixed 2 issues.");
    expect(afterFixMessage(4, ["a"])).not.toMatch(/!|successfully|oops/i);
  });
  it("ends with the trust step when Codex's hooks were fixed, on Windows or in a distro", () => {
    const trust = "Codex runs the changed hooks once you trust them in /hooks.";
    expect(afterFixMessage(2, [], ["hooks.claude", "hooks.codex"])).toBe(`Fixed 2 issues. ${trust}`);
    expect(afterFixMessage(1, ["a"], ["hooks.codex@Ubuntu"])).toBe(`Fixed 1 issue. 1 terminal picks this up after a restart. ${trust}`);
    expect(afterFixMessage(2, [], ["hooks.claude", "retention.claude"])).toBe("Fixed 2 issues.");
  });
});

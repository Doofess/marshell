import { describe, expect, it } from "vitest";
import { checkDoneAnnouncement, fixAnnouncement, rowFocusGone, runFailedSince, shownIssues, undoRefusedAnnouncement } from "./doctorUi";

// Review of #309: a check that ends replaces the rows, and the row that held the focus may not be in the new report.
describe("rowFocusGone", () => {
  const report = { items: [{ id: "hooks.claude" }, { id: "retention.claude" }] };
  it("is a focused row the new report no longer lists", () => {
    expect(rowFocusGone("mcp.unused.codex", report)).toBe(true);
  });
  it("is not a row still listed, or no row holding the focus", () => {
    expect(rowFocusGone("hooks.claude", report)).toBe(false);
    expect(rowFocusGone(undefined, report)).toBe(false);
  });
});

// Issue #309: the page ends its "Checking…" on a failed run, and only on one it hasn't seen yet.
describe("runFailedSince", () => {
  const s = { running: false, cli_running: false, measuring: false, issues: 0 };
  it("is a failure newer than the one the page saw, once the run is over", () => {
    expect(runFailedSince({ ...s, failed_at_ms: 9 }, undefined)).toBe(true);
    expect(runFailedSince({ ...s, failed_at_ms: 9 }, 5)).toBe(true);
  });
  it("is not an old failure, a run still going, or a summary with no failure", () => {
    expect(runFailedSince({ ...s, failed_at_ms: 5 }, 5)).toBe(false);
    expect(runFailedSince({ ...s, running: true, failed_at_ms: 9 }, 5)).toBe(false);
    expect(runFailedSince({ ...s, checked_at_ms: 9 }, undefined)).toBe(false);
    expect(runFailedSince(null, undefined)).toBe(false);
  });
});
import { DOCTOR_CLEAR, DOCTOR_PROBLEMS, DOCTOR_REPORT, UNDO_FIXED } from "./fixtures";

// Issue #309: the rows a person reads change when the page's check ends, so the announcer says so.
describe("checkDoneAnnouncement", () => {
  it("counts the Broken and Waste items, as the page's summary does", () => {
    expect(checkDoneAnnouncement(DOCTOR_REPORT)).toBe("The check found 3 issues.");
    expect(checkDoneAnnouncement(DOCTOR_CLEAR)).toBe("The check found nothing.");
    const one = { ...DOCTOR_PROBLEMS, items: DOCTOR_REPORT.items.filter((i) => i.group !== "info").slice(0, 1) };
    expect(checkDoneAnnouncement(one)).toBe("The check found 1 issue.");
  });
});

describe("fixAnnouncement", () => {
  it("says the result the user caused, as an action result", () => {
    // The fix included Codex's hooks in a distro, so it ends with the trust step.
    expect(fixAnnouncement(UNDO_FIXED)).toEqual({ text: "Fixed 3 issues. 2 terminals pick this up after a restart. Codex runs the changed hooks once you trust them in /hooks.", kind: "action-result" });
  });
});

// Found in the 7a final review: a refused undo only withdrew the button, so a screen reader said nothing.
describe("undoRefusedAnnouncement", () => {
  it("says nothing was undone and names the changed files, as an action result", () => {
    expect(undoRefusedAnnouncement(["C:\\u\\.claude\\settings.json"])).toEqual({
      text: "Nothing was undone: C:\\u\\.claude\\settings.json changed since the fix, so undo would overwrite it.",
      kind: "action-result",
    });
    expect(undoRefusedAnnouncement(["a.json", "b.json", "c.json"]).text).toBe("Nothing was undone: a.json, b.json and c.json changed since the fix, so undo would overwrite them.");
    expect(undoRefusedAnnouncement([]).text).toBe("Nothing was undone: a file changed since the fix, so undo would overwrite it.");
  });
});

// Found in the 7a final review: the core's first frame comes before any check ends, and the sidebar read its 0 as
// "Doctor: no issues".
describe("shownIssues", () => {
  it("gives no count until a check has ended, then the last one's, also while the next one runs", () => {
    expect(shownIssues(null)).toBeUndefined();
    expect(shownIssues({ running: true, cli_running: false, measuring: false, issues: 0 })).toBeUndefined();
    expect(shownIssues({ running: false, cli_running: false, measuring: false, issues: 0, checked_at_ms: 5 })).toBe(0);
    expect(shownIssues({ running: true, cli_running: false, measuring: false, issues: 3, checked_at_ms: 5 })).toBe(3);
  });
});

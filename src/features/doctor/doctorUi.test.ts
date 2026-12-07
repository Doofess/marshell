import { describe, expect, it } from "vitest";
import { checkDoneAnnouncement, fixAnnouncement, focusLost, onRunAnswer, onSummary, rowFocusGone, runFailedSince, shownIssues, undoRefusedAnnouncement, watchFrom } from "./doctorUi";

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

describe("focusLost", () => {
  it("the focus counts as lost on nothing, the body or the page itself, and not on another control", () => {
    // A check takes the rows away for a moment, and the focus falls back to the page (live check).
    const [body, page, other] = [{}, {}, {}];
    expect(focusLost(null, body, page)).toBe(true);
    expect(focusLost(body, body, page)).toBe(true);
    expect(focusLost(page, body, page)).toBe(true);
    expect(focusLost(other, body, page)).toBe(false);
    expect(focusLost(other, body, null)).toBe(false);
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
// Pre-merge review of #327: what each `doctor` frame does to the open page.
describe("onSummary", () => {
  const s = { running: false, cli_running: false, measuring: false, issues: 0 };
  it("loads a newer report, and none it has seen", () => {
    const r = onSummary(watchFrom({ ...s, checked_at_ms: 5 }), { ...s, checked_at_ms: 9 }, true);
    expect(r).toMatchObject({ failed: false, load: true, watch: { seen: 9 } });
    expect(onSummary(r.watch, { ...s, checked_at_ms: 9 }, true).load).toBe(false);
  });
  it("ends a running check on a newer failure", () => {
    const r = onSummary(watchFrom({ ...s, checked_at_ms: 5 }), { ...s, checked_at_ms: 5, failed_at_ms: 9 }, true);
    expect(r).toMatchObject({ failed: true, load: false });
  });
  // Round 4 of #327: the page joined run 1, a Keep queued run 2; run 1 ended well while a run was still going (7), then run 2 failed (9).
  it("ends a running check on a newer failure and still loads the newer good report a run before it left", () => {
    const joined = onSummary(watchFrom({ ...s, checked_at_ms: 5 }), { ...s, running: true, checked_at_ms: 7 }, true);
    expect(joined).toMatchObject({ failed: false, load: false });
    const r = onSummary(joined.watch, { ...s, checked_at_ms: 7, failed_at_ms: 9 }, true);
    expect(r).toMatchObject({ failed: true, load: true, watch: { seen: 7, seenFailed: 9 } });
    expect(onSummary(r.watch, { ...s, checked_at_ms: 7, failed_at_ms: 9 }, false)).toMatchObject({ failed: false, load: false });
  });
  it("after a failure, loads a newer good report the page never loaded when its check isn't running", () => {
    const r = onSummary(watchFrom({ ...s, checked_at_ms: 5 }), { ...s, checked_at_ms: 7, failed_at_ms: 9 }, false);
    expect(r).toMatchObject({ failed: false, load: true, watch: { seen: 7, seenFailed: 9 } });
  });
  it("with no summary when the page opened, no failure ends the check until the run is answered", () => {
    const w = watchFrom(null);
    const old = { ...s, checked_at_ms: 3, failed_at_ms: 4 };
    expect(onSummary(w, old, true)).toMatchObject({ failed: false, load: false });
    // The answer says the run is going: what it carries is older than the page's check.
    const answered = onRunAnswer(w, { ...old, running: true });
    expect(answered.failed).toBe(false);
    expect(onSummary(answered.watch, old, true)).toMatchObject({ failed: false, load: false });
    expect(onSummary(answered.watch, { ...old, failed_at_ms: 8 }, true)).toMatchObject({ failed: true });
    expect(onSummary(answered.watch, { ...old, checked_at_ms: 8 }, true)).toMatchObject({ load: true });
  });
  it("an answer that says the run already ended fails it only on a failure newer than the page saw", () => {
    const w = watchFrom({ ...s, checked_at_ms: 3, failed_at_ms: 4 });
    expect(onRunAnswer(w, { ...s, checked_at_ms: 3, failed_at_ms: 4 }).failed).toBe(false);
    expect(onRunAnswer(w, { ...s, checked_at_ms: 3, failed_at_ms: 6 }).failed).toBe(true);
    // With no summary when the page opened, a failure newer than the last report is the joined run's (round 5 of #327);
    // the page's open still shows that report beside it. One older than the report is not.
    expect(onRunAnswer(watchFrom(null), { ...s, checked_at_ms: 3, failed_at_ms: 6 }).failed).toBe(true);
    expect(onRunAnswer(watchFrom(null), { ...s, checked_at_ms: 7, failed_at_ms: 6 }).failed).toBe(false);
  });
  // Round 5 of #327: the startup check fails while the page, opened before the first summary, joins it. No report exists,
  // and later summaries carry the failure the answer marked seen, so only the answer can end the page's check.
  it("with no summary when the page opened, an answer that says the joined run failed and left no report fails the check", () => {
    const r = onRunAnswer(watchFrom(null), { ...s, failed_at_ms: 6 });
    expect(r.failed).toBe(true);
    expect(onSummary(r.watch, { ...s, failed_at_ms: 6 }, true)).toMatchObject({ failed: false, load: false });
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

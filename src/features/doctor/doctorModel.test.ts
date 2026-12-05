import { describe, expect, it } from "vitest";
import { DOCTOR_PLAN, DOCTOR_REPORT, UNDO_FIXED } from "./fixtures";
import { doctorReducer, INITIAL_DOCTOR, type DoctorModel } from "./doctorModel";
import type { DoctorReport } from "./types";

const run = (s: DoctorModel, ...a: Parameters<typeof doctorReducer>[1][]) => a.reduce(doctorReducer, s);
const loaded = () => run(INITIAL_DOCTOR, { type: "runStarted" }, { type: "reportLoaded", report: DOCTOR_REPORT });

describe("doctorReducer", () => {
  it("starts running with nothing, then is ready with the fixable Broken rows checked", () => {
    expect(INITIAL_DOCTOR.phase).toBe("running");
    const s = loaded();
    expect(s.phase).toBe("ready");
    expect(s.report).toBe(DOCTOR_REPORT);
    expect([...s.selected]).toEqual(DOCTOR_REPORT.items.filter((i) => i.fixable && i.group === "broken").map((i) => i.id));
  });
  it("goes ready, fixing, fixed through a plan and an apply", () => {
    let s = run(loaded(), { type: "planned", plan: DOCTOR_PLAN });
    expect(s.plan).toBe(DOCTOR_PLAN);
    s = run(s, { type: "fixStarted" });
    expect(s.phase).toBe("fixing");
    s = run(s, { type: "fixApplied", fix: UNDO_FIXED });
    expect(s.phase).toBe("fixed");
    expect(s.plan).toBeNull();
    expect(s.undo).toBe(UNDO_FIXED);
  });
  it("keeps the person's checks across a new report", () => {
    const first = DOCTOR_REPORT.items.find((i) => i.fixable && i.group === "broken")!;
    let s = run(loaded(), { type: "toggle", id: first.id });
    expect(s.selected.has(first.id)).toBe(false);
    const next: DoctorReport = { ...DOCTOR_REPORT, checked_at_ms: DOCTOR_REPORT.checked_at_ms + 1 };
    s = run(s, { type: "runStarted" }, { type: "reportLoaded", report: next });
    expect(s.selected.has(first.id)).toBe(false);
    expect(s.phase).toBe("ready");
  });
  it("shows the conflict on the sheet, and a reload plans again", () => {
    let s = run(loaded(), { type: "planned", plan: DOCTOR_PLAN }, { type: "fixStarted" }, { type: "fixConflict" });
    expect(s.phase).toBe("ready");
    expect(s.conflict).toBe(true);
    expect(s.plan).toBe(DOCTOR_PLAN);
    s = run(s, { type: "planned", plan: DOCTOR_PLAN });
    expect(s.conflict).toBe(false);
  });
  it("closes the sheet on cancel or on a failed fix", () => {
    const planned = run(loaded(), { type: "planned", plan: DOCTOR_PLAN });
    expect(run(planned, { type: "cancelPlan" }).plan).toBeNull();
    const s = run(planned, { type: "fixStarted" }, { type: "fixFailed" });
    expect(s.plan).toBeNull();
    expect(s.phase).toBe("ready");
  });
  it("keeps a report that arrives during a fix out of the way", () => {
    const fixed = run(loaded(), { type: "planned", plan: DOCTOR_PLAN }, { type: "fixStarted" }, { type: "fixApplied", fix: UNDO_FIXED });
    const s = run(fixed, { type: "reportLoaded", report: { ...DOCTOR_REPORT, items: [] } });
    expect(s.phase).toBe("fixed");
    expect(s.report).toBe(DOCTOR_REPORT);
  });
  // The #309 live check: after Apply the page kept the old report's "Checked" time while the core held the Apply run's report.
  it("after a fix, takes the time of the run that follows it and keeps the rows the fix ticked off", () => {
    const fixed = run(loaded(), { type: "planned", plan: DOCTOR_PLAN }, { type: "fixStarted" }, { type: "fixApplied", fix: UNDO_FIXED });
    const after: DoctorReport = { ...DOCTOR_REPORT, items: [], checked_at_ms: DOCTOR_REPORT.checked_at_ms + 60_000 };
    const s = run(fixed, { type: "reportLoaded", report: after });
    expect(s.phase).toBe("fixed");
    expect(s.report?.checked_at_ms).toBe(DOCTOR_REPORT.checked_at_ms + 60_000);
    expect(s.report?.items).toBe(DOCTOR_REPORT.items);
  });
  // Pre-merge review of #327: a run that read the files before Apply wrote them gave its time to the fixed page.
  it("after a fix, takes no time from a run that started before the fix", () => {
    const fixing = run(loaded(), { type: "planned", plan: DOCTOR_PLAN }, { type: "fixStarted" });
    const before: DoctorReport = { ...DOCTOR_REPORT, items: [], checked_at_ms: UNDO_FIXED.fixed_at_ms - 1_000 };
    expect(run(fixing, { type: "reportLoaded", report: before }).report?.checked_at_ms).toBe(DOCTOR_REPORT.checked_at_ms);
    const fixed = run(fixing, { type: "fixApplied", fix: UNDO_FIXED });
    expect(run(fixed, { type: "reportLoaded", report: before }).report?.checked_at_ms).toBe(DOCTOR_REPORT.checked_at_ms);
  });
  it("a run the fix started that ends before Apply answers gives its time once the fix is applied", () => {
    const fixing = run(loaded(), { type: "planned", plan: DOCTOR_PLAN }, { type: "fixStarted" });
    const after: DoctorReport = { ...DOCTOR_REPORT, items: [], checked_at_ms: UNDO_FIXED.fixed_at_ms + 5 };
    const s = run(fixing, { type: "reportLoaded", report: after });
    expect(s.report?.checked_at_ms).toBe(DOCTOR_REPORT.checked_at_ms);
    const fixed = run(s, { type: "fixApplied", fix: UNDO_FIXED });
    expect(fixed.report?.checked_at_ms).toBe(UNDO_FIXED.fixed_at_ms + 5);
    expect(fixed.report?.items).toBe(DOCTOR_REPORT.items);
  });
  it("after Undo, the run that follows it replaces the report, its time included", () => {
    const fixed = run(loaded(), { type: "planned", plan: DOCTOR_PLAN }, { type: "fixStarted" }, { type: "fixApplied", fix: UNDO_FIXED });
    const after: DoctorReport = { ...DOCTOR_REPORT, checked_at_ms: DOCTOR_REPORT.checked_at_ms + 60_000 };
    const s = run(fixed, { type: "undone" }, { type: "runStarted" }, { type: "reportLoaded", report: after });
    expect(s.phase).toBe("ready");
    expect(s.report).toBe(after);
  });
  it("reads the undo record when the page opens, after a restart, without leaving ready", () => {
    const s = run(loaded(), { type: "undoLoaded", fix: { ...UNDO_FIXED, restart: [] } });
    expect(s.phase).toBe("ready");
    expect(s.undo?.restart).toEqual([]);
    expect(run(s, { type: "undoLoaded", fix: null }).undo).toBeNull();
  });
  it("withdraws undo when files changed, and clears it once undone", () => {
    const s = run(loaded(), { type: "undoLoaded", fix: UNDO_FIXED }, { type: "undoStale" });
    expect(s.undo?.files_match).toBe(false);
    expect(run(s, { type: "undone" }).undo).toBeNull();
    expect(run(s, { type: "undone" }).phase).toBe("running");
  });
  // Issue #309: the page shows the last report at once, and the check it started still replaces it when it ends.
  it("shows the last report while the check runs, and the check's report ends it", () => {
    let s = run(INITIAL_DOCTOR, { type: "runStarted" }, { type: "lastLoaded", report: DOCTOR_REPORT });
    expect(s.phase).toBe("running");
    expect(s.report).toBe(DOCTOR_REPORT);
    expect([...s.selected]).toEqual(DOCTOR_REPORT.items.filter((i) => i.fixable && i.group === "broken").map((i) => i.id));
    const next: DoctorReport = { ...DOCTOR_REPORT, checked_at_ms: DOCTOR_REPORT.checked_at_ms + 1 };
    s = run(s, { type: "reportLoaded", report: next });
    expect(s.phase).toBe("ready");
    expect(s.report).toBe(next);
  });
  // Pre-merge review of #327, round 2: a failure that landed before the last report arrived left the page with no rows.
  it("shows the last report beside a failure that came before it, but never over one already shown", () => {
    const s = run(INITIAL_DOCTOR, { type: "runStarted" }, { type: "runFailed", message: "no core" }, { type: "lastLoaded", report: DOCTOR_REPORT });
    expect(s.phase).toBe("failed");
    expect(s.failure).toBe("no core");
    expect(s.report).toBe(DOCTOR_REPORT);
    expect([...s.selected]).toEqual(DOCTOR_REPORT.items.filter((i) => i.fixable && i.group === "broken").map((i) => i.id));
    const shown: DoctorReport = { ...DOCTOR_REPORT, checked_at_ms: DOCTOR_REPORT.checked_at_ms + 1 };
    const kept = run(INITIAL_DOCTOR, { type: "reportLoaded", report: shown }, { type: "runFailed", message: "no core" }, { type: "lastLoaded", report: DOCTOR_REPORT });
    expect(kept.report).toBe(shown);
  });
  it("leaves a newer report alone when the last one comes in after it", () => {
    const next: DoctorReport = { ...DOCTOR_REPORT, checked_at_ms: DOCTOR_REPORT.checked_at_ms + 1 };
    const s = run(INITIAL_DOCTOR, { type: "runStarted" }, { type: "reportLoaded", report: next }, { type: "lastLoaded", report: DOCTOR_REPORT });
    expect(s.phase).toBe("ready");
    expect(s.report).toBe(next);
  });
  it("after a fix, Run again drops the report the fix marked, so no fixed row reads as broken until the check ends", () => {
    const fixed = run(loaded(), { type: "planned", plan: DOCTOR_PLAN }, { type: "fixStarted" }, { type: "fixApplied", fix: UNDO_FIXED });
    const s = run(fixed, { type: "runStarted" });
    expect(s.phase).toBe("running");
    expect(s.report).toBeNull();
    expect(run(loaded(), { type: "runStarted" }).report).toBe(DOCTOR_REPORT);
  });
  it("fails a run with its reason, and Run again starts over", () => {
    const s = run(INITIAL_DOCTOR, { type: "runFailed", message: "no core" });
    expect(s.phase).toBe("failed");
    expect(s.failure).toBe("no core");
    expect(run(s, { type: "runStarted" }).phase).toBe("running");
  });
});

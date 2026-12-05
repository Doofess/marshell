import type { DoctorPhase } from "./DoctorPage";
import { initialSelection } from "./report";
import type { DoctorFixPlan, DoctorLastFix, DoctorReport } from "./types";

/** Everything the live Doctor page keeps: where a check or fix is, what is checked, the sheet's plan and the last fix. */
export type DoctorModel = {
  phase: DoctorPhase;
  report: DoctorReport | null;
  selected: ReadonlySet<string>;
  /** The fix sheet's plan; the sheet is open while it is set. */
  plan: DoctorFixPlan | null;
  /** A file changed after the plan was made: the sheet offers Reload only. */
  conflict: boolean;
  undo: DoctorLastFix | null;
  failure?: string;
  /** The newest report time that arrived while a fix was written, before the fix's own time was known. */
  heldAtMs?: number;
};

/** The shown report with the time of a run that started after the fix (`fixedAtMs`), when `atMs` is one and is newer. */
const takeTime = (report: DoctorReport | null, atMs: number | undefined, fixedAtMs: number): DoctorReport | null =>
  report && atMs !== undefined && atMs > fixedAtMs && atMs > report.checked_at_ms ? { ...report, checked_at_ms: atMs } : report;

export const INITIAL_DOCTOR: DoctorModel = { phase: "running", report: null, selected: new Set(), plan: null, conflict: false, undo: null };

export type DoctorAction =
  | { type: "runStarted" }
  | { type: "runFailed"; message: string }
  /** The last report, read when the page opens: shown while the check the page started runs. */
  | { type: "lastLoaded"; report: DoctorReport }
  /** A check's report: it ends the check. */
  | { type: "reportLoaded"; report: DoctorReport }
  | { type: "toggle"; id: string }
  | { type: "planned"; plan: DoctorFixPlan }
  | { type: "cancelPlan" }
  | { type: "fixStarted" }
  | { type: "fixApplied"; fix: DoctorLastFix }
  | { type: "fixConflict" }
  | { type: "fixFailed" }
  | { type: "undoLoaded"; fix: DoctorLastFix | null }
  | { type: "undoStale" }
  | { type: "undone" };

/**
 * A report that arrives during a fix, or after it, gives only its time: the rows the fix ticked off stay on screen until Run again.
 * The selection is the person's own across reports (`initialSelection` keeps the state of a row that was already listed).
 */
export function doctorReducer(s: DoctorModel, a: DoctorAction): DoctorModel {
  switch (a.type) {
    case "runStarted":
      // The report stays on screen while the check runs (#309), but not one a fix marked: its fixed rows would read as broken.
      return { ...s, phase: "running", report: s.phase === "fixed" ? null : s.report, plan: null, conflict: false, failure: undefined };
    case "runFailed":
      return { ...s, phase: "failed", failure: a.message };
    case "lastLoaded":
      // Only into an empty running or failed page: a report the check already brought is newer. A failure can land
      // before the last report does, and the page then shows it beside the reason (pre-merge review of #327).
      if ((s.phase !== "running" && s.phase !== "failed") || s.report) return s;
      return { ...s, report: a.report, selected: initialSelection(a.report) };
    case "reportLoaded":
      // The rows the fix ticked off stay, but "Checked" says when the newest run (the one Apply started) ended (#309 live
      // check). A report's time is when its run started, so only a run that started after the fix gives it: one that read
      // the files before Apply wrote them doesn't (pre-merge review of #327). While the fix is written its time isn't
      // known yet, so a report then is held until Apply answers.
      if (s.phase === "fixing") return { ...s, heldAtMs: Math.max(s.heldAtMs ?? 0, a.report.checked_at_ms) };
      if (s.phase === "fixed") return s.undo ? { ...s, report: takeTime(s.report, a.report.checked_at_ms, s.undo.fixed_at_ms) } : s;
      return { ...s, phase: "ready", report: a.report, selected: initialSelection(a.report, s.report ? s.selected : undefined, s.report ?? undefined), failure: undefined };
    case "toggle": {
      const selected = new Set(s.selected);
      if (!selected.delete(a.id)) selected.add(a.id);
      return { ...s, selected };
    }
    case "planned":
      return { ...s, plan: a.plan, conflict: false };
    case "cancelPlan":
      return { ...s, plan: null, conflict: false };
    case "fixStarted":
      return { ...s, phase: "fixing", heldAtMs: undefined };
    case "fixApplied":
      return { ...s, phase: "fixed", plan: null, conflict: false, undo: a.fix, report: takeTime(s.report, s.heldAtMs, a.fix.fixed_at_ms), heldAtMs: undefined };
    case "fixConflict":
      return { ...s, phase: "ready", conflict: true };
    case "fixFailed":
      return { ...s, phase: "ready", plan: null, conflict: false };
    case "undoLoaded":
      return { ...s, undo: a.fix };
    case "undoStale":
      return s.undo ? { ...s, undo: { ...s.undo, files_match: false } } : s;
    case "undone":
      return { ...s, undo: null, phase: "running" };
  }
}

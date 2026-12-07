import type { AnnounceKind } from "../../components/a11y/announce-policy";
import { afterFixMessage, counts } from "./report";
import type { DoctorLastFix, DoctorReport } from "./types";
import type { DoctorSummary } from "../../generated/DoctorSummary";

/** The count the sidebar and the tray show: the last check's, and none before a check has ended (no guessed 0). */
export const shownIssues = (s: DoctorSummary | null): number | undefined => (s && s.checked_at_ms != null ? s.issues : undefined);

/** Nothing is drawn for the first 150 ms of a check: a quick one never flashes a progress line. */
export const showProgress = (elapsedMs: number) => elapsedMs > 150;

/** Why the page's check ended without a report: the core's run failed, and its log holds the error (#309). */
export const RUN_STOPPED = "the check couldn't finish. Marshell's log says why.";

/** What the announcer says when the page's check failed in the core; the old report stays on screen. */
export const RUN_STOPPED_ANNOUNCEMENT = "The check couldn't finish.";

/** A run failed in the core after the failure the page last saw (`seen`), and no run is going: the page's check is over. */
export const runFailedSince = (s: DoctorSummary | null, seen: number | undefined): boolean =>
  !!s && !s.running && s.failed_at_ms !== undefined && (seen === undefined || s.failed_at_ms > seen);

/**
 * What the open page has seen of the core's runs: the last report's time and the last failure's. `known` is false while
 * the page doesn't know what came before its check: it opened before the first summary, and its run request isn't answered.
 */
export type SummaryWatch = { seen?: number; seenFailed?: number; known: boolean };

const later = (a: number | undefined, b: number | undefined) => (a === undefined ? b : b === undefined ? a : Math.max(a, b));

/** What the page has seen when it opens, from the summary it had then; with none, nothing yet (pre-merge review of #327). */
export const watchFrom = (s: DoctorSummary | null): SummaryWatch => (s ? { seen: s.checked_at_ms, seenFailed: s.failed_at_ms, known: true } : { known: false });

/**
 * What one summary does to the open page (`running`: its check is going): end its check as failed, load a newer report,
 * both (the report first, then the failure beside it), or nothing. Until the page knows what came before its check, a summary does nothing: an older failure or report would
 * end the check (pre-merge review of #327).
 */
export function onSummary(w: SummaryWatch, s: DoctorSummary | null, running: boolean): { watch: SummaryWatch; failed: boolean; load: boolean } {
  if (!w.known || !s) return { watch: w, failed: false, load: false };
  const failedSince = runFailedSince(s, w.seenFailed);
  if (failedSince && running) {
    // A newer report a run before it left is loaded too, and the failure shows beside it: a run the page joined can end
    // well while another, queued by an Apply, is going, then that one fails (round 4 of #327's review).
    const newer = s.checked_at_ms !== undefined && (w.seen === undefined || s.checked_at_ms > w.seen);
    return { watch: { ...w, seenFailed: s.failed_at_ms, seen: later(w.seen, s.checked_at_ms) }, failed: true, load: newer };
  }
  // No check of the page's is going: a newer good report the failure came after is still loaded (pre-merge review of #327).
  const watch = failedSince ? { ...w, seenFailed: s.failed_at_ms } : w;
  const at = s.checked_at_ms;
  if (s.running || at === undefined || (watch.seen !== undefined && at <= watch.seen)) return { watch, failed: false, load: false };
  return { watch: { ...watch, seen: at }, failed: false, load: true };
}

/**
 * What the answer to the page's own run request does. What it carries came before the page's check, so it is seen from
 * now on. `failed`: it says that run already ended, in a failure newer than the page had seen. With no summary when the
 * page opened, a failure newer than the last report, or with none, is the run the request joined: later summaries carry
 * a failure marked seen here, so only this answer can end the page's check (round 5 of #327's review).
 */
export function onRunAnswer(w: SummaryWatch, s: DoctorSummary): { watch: SummaryWatch; failed: boolean } {
  const lastFailed = s.failed_at_ms !== undefined && (s.checked_at_ms === undefined || s.failed_at_ms > s.checked_at_ms);
  const failed = !s.running && (w.known ? runFailedSince(s, w.seenFailed) : lastFailed);
  return { watch: { known: true, seen: later(w.seen, s.checked_at_ms), seenFailed: later(w.seenFailed, s.failed_at_ms) }, failed };
}

/** The row that held the focus (`focusedId`, its item's id) is not in the report that replaced the rows: the focus goes to the status line. */
export const rowFocusGone = (focusedId: string | undefined, report: { items: readonly { id: string }[] }): boolean =>
  focusedId !== undefined && !report.items.some((i) => i.id === focusedId);

/** Whether the rows' change left the focus nowhere: on nothing, on the body, or on the page itself, which takes it while a check hides the rows. */
export const focusLost = (active: unknown, body: unknown, page: unknown) => active === null || active === body || (page !== null && active === page);

/** What the announcer says when the check the page started ends and its rows replace the last report's (#309). */
export function checkDoneAnnouncement(report: DoctorReport): string {
  const n = counts(report).issues;
  return n === 0 ? "The check found nothing." : `The check found ${n} ${n === 1 ? "issue" : "issues"}.`;
}

/** What the window's announcer says when a fix finishes: the receipt text, as the result of something the user did. */
export function fixAnnouncement(last: DoctorLastFix): { text: string; kind: AnnounceKind } {
  return { text: afterFixMessage(last.count, last.restart, last.item_ids), kind: "action-result" };
}

/** What the announcer says when the core refuses an undo because files changed since the fix; the page then shows why. */
export function undoRefusedAnnouncement(paths: readonly string[]): { text: string; kind: AnnounceKind } {
  const files = paths.length === 0 ? "a file" : paths.length === 1 ? paths[0]! : `${paths.slice(0, -1).join(", ")} and ${paths[paths.length - 1]}`;
  return { text: `Nothing was undone: ${files} changed since the fix, so undo would overwrite ${paths.length > 1 ? "them" : "it"}.`, kind: "action-result" };
}

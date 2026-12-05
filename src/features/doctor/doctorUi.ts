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

/** The row that held the focus (`focusedId`, its item's id) is not in the report that replaced the rows: the focus goes to the status line. */
export const rowFocusGone = (focusedId: string | undefined, report: { items: readonly { id: string }[] }): boolean =>
  focusedId !== undefined && !report.items.some((i) => i.id === focusedId);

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

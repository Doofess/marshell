import type { DoctorReport } from "./types";

const CONTACTS = "Codex's doctor contacts OpenAI.";

/** How long ago `atMs` was, in whole seconds, then minutes from 60 s, hours from 60 min and days from 24 h: `10 s`, `2 min`, `3 h`, `4 d`. */
export function agoText(atMs: number, nowMs: number): string {
  const s = Math.max(0, Math.round((nowMs - atMs) / 1000));
  if (s < 60) return `${s} s`;
  const min = Math.floor(s / 60);
  if (min < 60) return `${min} min`;
  const h = Math.floor(min / 60);
  return h < 24 ? `${h} h` : `${Math.floor(h / 24)} d`;
}

/** The status line under the summary: when the harness doctors last ran, counted the way the header counts `Checked`. */
export function cliLine(checkedAtMs: number | undefined, nowMs: number): string {
  if (checkedAtMs === undefined) return `Harness doctors haven't run. ${CONTACTS}`;
  return `Harness doctors ran ${agoText(checkedAtMs, nowMs)} ago. ${CONTACTS}`;
}

/** Whether the report shows a harness doctors' run newer than `base`, the one the report had when the run was asked for. */
export const cliFinishedSince = (base: number | undefined, at: number | undefined): boolean =>
  at !== undefined && (base === undefined || at > base);

/** What the announcer says when the harness doctors finish: the Broken and Waste items they added. */
export function cliDoneAnnouncement(report: DoctorReport): string {
  const n = report.items.filter((i) => i.id.startsWith("cli.") && (i.group === "broken" || i.group === "waste")).length;
  return n === 0 ? "The harness doctors found nothing." : `The harness doctors found ${n} ${n === 1 ? "issue" : "issues"}.`;
}

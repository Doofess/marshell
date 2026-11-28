import { kindName } from "../../components/AgentMark/kinds";
import { GLYPHS } from "../../components/StatusGlyph/glyphs";
import { formatAge, formatUsage, modeCaution, subagentsText } from "./format";
import type { Density, RowModel } from "./types";

/**
 * A terminal named away from its row: "billing · claude" (the project's last folder, then the name), or the name alone
 * when it has no project. No number or id is ever part of it. With a `folder` (see `labelAmong`) it reads
 * "billing · pwsh (src\api)".
 */
export const terminalLabel = (r: { project?: string; name: string; folder?: string }): string =>
  r.project ? (r.folder ? `${r.project} · ${r.name} (${r.folder})` : `${r.project} · ${r.name}`) : r.name;

/** Folders compare as the core does: either separator, no case, no trailing separator. */
const folderKey = (p: string) => p.replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase();

/**
 * The folder that tells a terminal from another of the same project and name, or "" when none does: some other terminal
 * of `rows` has this project and exactly this name in a different folder, and this one is below the project's folder.
 * The core's `Who::among` (notify/copy.rs) gives banners and notifications the same result.
 */
export function folderAmong(row: { id: string; name: string; projectKey: string; subfolder?: string }, rows: ReadonlyArray<{ id: string; name: string; projectKey: string; subfolder?: string }>): string {
  if (!row.projectKey) return "";
  const twin = rows.some(
    (o) => o.id !== row.id && o.name === row.name && folderKey(o.projectKey) === folderKey(row.projectKey) && folderKey(o.subfolder ?? "") !== folderKey(row.subfolder ?? ""),
  );
  return twin ? (row.subfolder ?? "") : "";
}

/** A terminal named away from its row, with its folder added when another of the project has the same name: "billing · pwsh (src\api)". Banners, notifications and the tray only. */
export const labelAmong = (
  row: { id: string; name: string; project: string; projectKey: string; subfolder?: string },
  rows: ReadonlyArray<{ id: string; name: string; projectKey: string; subfolder?: string }>,
): string => terminalLabel({ project: row.project, name: row.name, folder: folderAmong(row, rows) });

/** Strips Markdown code ticks so screen readers don't read "backtick". */
const plain = (s: string) => s.replace(/`/g, "");

/** "Claude Opus 5.5", or just "Claude" when the CLI doesn't report a model. */
const agentAndModel = (r: RowModel) => [kindName(r.agent, r.agentName), r.model].filter(Boolean).join(" ");

/** "my-app · main", with the Task tag right after the project when the row shows it ("my-app Task · marshell/fix-login"), as it is drawn. */
const projectAndBranch = (r: RowModel) => {
  const project = r.task ? `${r.project} Task` : r.project;
  return r.branch ? `${project} · ${r.branch}` : project;
};

/**
 * The row's accessible name. It begins with the terminal's name, then the rest of the text drawn in the row, in the
 * order it is drawn, so the name always contains the visible label (WCAG 2.5.3, and a voice-control user can say what
 * they see); what only the glyphs say (the agent, the state, the mode, muted, the context level) follows.
 */
export function rowLabel(r: RowModel, density: Density = "comfortable"): string {
  const time = r.waitingMs ?? (r.status === "done-unseen" || r.status === "done-seen" || r.status === "ended" ? r.ageMs : undefined);
  // A comfortable row draws the subagent count after the phrase; an expanded one draws it on its meta line.
  const count = density !== "expanded" && r.subagents !== undefined ? subagentsText(r.subagents) : "";
  const drawn = [plain(r.phrase), count].filter(Boolean).join(" \u00b7 ") + (r.muted ? " \u00b7 muted" : "");
  const phrase = [drawn, r.setupNote?.text].filter(Boolean).join(" \u00b7 ");
  const seen: Array<string | null | undefined> = [
    projectAndBranch(r),
    time !== undefined ? formatAge(time) : null,
    r.model && phrase ? `${r.model} \u00b7 ${phrase}` : r.model || phrase,
  ];
  const caution = modeCaution(r.mode);
  if (density === "expanded") {
    seen.push(r.model, r.effort, r.mode === "plan" ? "Plan" : null, caution, r.subagents !== undefined ? subagentsText(r.subagents) : null);
    if (r.recap) seen.push(r.recap.text, `${formatAge(r.recap.ageMs)} ago`);
    seen.push(formatUsage(r.usage));
  }
  // A setup note already ends its sentence; the name's own period isn't doubled after it.
  const parts = [`${r.name}, ${seen.filter(Boolean).join(" ").replace(/\.$/, "")}.`, `${agentAndModel(r)}, ${GLYPHS[r.status].label}.`];
  if (r.elevated) parts.push("Administrator.");
  if (caution) parts.push(`${caution}.`);
  if (r.muted) parts.push("Muted.");
  if (r.statusNote) parts.push(`Status limited: ${r.statusNote}.`);
  if (r.contextPct !== undefined && Number.isFinite(r.contextPct))
    parts.push(`Context ${Math.round(Math.min(100, Math.max(0, r.contextPct)))}% used.`);
  return parts.join(" ");
}

export function rowTitle(r: RowModel): string {
  return [r.name, projectAndBranch(r), agentAndModel(r), r.phrase, ...(r.note ? [r.note] : [])].join("\n");
}

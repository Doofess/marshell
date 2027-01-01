import { isTool, kindName, type SessionKind } from "../../components/AgentMark/kinds";
import { GLYPHS } from "../../components/StatusGlyph/glyphs";
import { formatAge, formatUsage, modeCaution, subagentsText } from "./format";
import type { Density, RowModel, RowStatus } from "./types";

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

/** The place a terminal holds among others of the same project and exactly the same name ("2 of 3"), spoken and never drawn. */
export type Twin = { index: number; of: number };

/**
 * Sets `twin` on each row that shares its project (`projectKey`) and exact name with another row of the list, with its 1-based
 * place in the list's order. A row with no twin keeps no `twin` key. Rows that ended count; the shell panel's shell isn't a row.
 */
export function withTwins<T extends { name: string; projectKey: string; twin?: Twin }>(rows: T[]): T[] {
  const key = (r: T) => `${folderKey(r.projectKey)}\u0000${r.name}`;
  const total = new Map<string, number>();
  for (const r of rows) total.set(key(r), (total.get(key(r)) ?? 0) + 1);
  const seen = new Map<string, number>();
  return rows.map((r) => {
    const k = key(r);
    const of = total.get(k)!;
    const { twin: _old, ...rest } = r;
    if (of < 2) return rest as T;
    const index = (seen.get(k) ?? 0) + 1;
    seen.set(k, index);
    return { ...rest, twin: { index, of } } as T;
  });
}

/** A terminal named away from its row for a screen reader: `terminalLabel` and, for a repeated name, its place: "billing · pwsh, 2 of 3". Never drawn. */
export const spokenLabel = (r: { project?: string; name: string; twin?: Twin }): string => terminalLabel(r) + (r.twin ? `, ${r.twin.index} of ${r.twin.of}` : "");

/** A wait that is neither a question nor a permission: a shell command's end (#801), or a sign-in. */
export const plainWait = (r: { commandEnded?: boolean; signIn?: boolean }): boolean => r.commandEnded === true || r.signIn === true;

/**
 * The words for a row's status, or "" for a row with none (a recognised harness's): nothing is announced then. A plain wait
 * (`plainWait`) is "Needs you" alone.
 */
export const statusLabel = (status: RowStatus, plain = false): string => (status === "none" ? "" : plain ? "Needs you" : GLYPHS[status].label);

/** The name of a row's mark with its status after a comma ("Claude, Idle"), or the name alone when the row has none. */
export const nameAndStatus = (name: string, status: RowStatus, plain?: boolean): string => (status === "none" ? name : `${name}, ${statusLabel(status, plain)}`);

/** The glyph a list draws for a row: its status's, and for a command's end the still check, since a "?" would say it asked (#801). */
export const drawnStatus = <S extends RowStatus>(status: S, commandEnded?: boolean): S | "done-seen" => (commandEnded ? "done-seen" : status);

/**
 * The status a terminal's name says: a plain shell at its prompt says nothing about idleness (#495, #539). A tool's mark
 * alone does not make a row plain: a harness of the person's own typed into a shell wears one too, and its output fallback,
 * the "Idle" of which is an agent's, carries a note.
 */
export const namedStatus = (r: { agent: SessionKind; status: RowStatus; note?: string }): RowStatus => (r.status === "idle" && r.note === undefined && isTool(r.agent) ? "none" : r.status);

/** What the unread dot says when the pointer rests on it. */
export const UNREAD_TOOLTIP = "Unread: finished since you last looked";

/** Strips Markdown code ticks so screen readers don't read "backtick". */
const plain = (s: string) => s.replace(/`/g, "");

/** "Claude Opus 5.5", or just "Claude" when the CLI doesn't report a model. */
const agentAndModel = (r: RowModel) => [kindName(r.agent, r.agentName), r.model].filter(Boolean).join(" ");

/** "my-app · main", with the Task tag right after the project when the row shows it ("my-app Task · stackade/fix-login"), as it is drawn. */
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
  const time = r.status === "done-unseen" || r.status === "done-seen" || r.status === "ended" ? r.ageMs : undefined;
  // A waiting row draws no wait time (#801), so it is said after the drawn text, with the status it belongs to.
  const waited = r.waitingMs === undefined ? "" : `, ${formatAge(r.waitingMs)}`;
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
  const place = r.twin ? `, ${r.twin.index} of ${r.twin.of}` : "";
  // "unread" is said where the dot is drawn, right after the name, whatever the glyph says. The glyph's own label stays "Done".
  const unread = r.unread ? ", unread" : "";
  const parts = [`${r.name}${place}${unread}, ${seen.filter(Boolean).join(" ").replace(/\.$/, "")}.`, `${nameAndStatus(agentAndModel(r), namedStatus(r), plainWait(r))}${waited}.`];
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

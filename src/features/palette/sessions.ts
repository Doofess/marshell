import type { RowModel } from "../sidebar/types";
import type { PaletteSession } from "./fixtures";

/** The sidebar's rows as the palette lists them: name, folder, what runs, and what it is doing. Their order is the sidebar's. */
export function paletteSessions(rows: RowModel[]): PaletteSession[] {
  return rows.map((r) => ({ id: r.id, name: r.name, project: r.project, branch: r.branch, kind: r.agent, status: r.status, ...(r.note ? { note: r.note } : {}), ...(r.muted ? { muted: true } : {}), ...(r.marked ? { marked: true } : {}), ...(r.commandEnded ? { commandEnded: true } : {}), ...(r.signIn ? { signIn: true } : {}), ...(r.twin ? { twin: r.twin } : {}) }));
}

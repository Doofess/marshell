import { useMemo, useState } from "react";
import type { GlyphKind } from "../../components/StatusGlyph/glyphs";
import type { RowModel } from "../sidebar/types";

type Marks = { status: ReadonlyMap<string, GlyphKind>; finished: ReadonlyMap<string, number>; marked: ReadonlySet<string> };

/**
 * Which rows' unread check is a mark, not news: a read Done that turned unread with no cycle finishing (Mark unread). Told by the
 * core's count of finished turns, not by the glyph: the sessions stream keeps only the latest value, so a cycle can run its whole
 * course between two snapshots and show as Done to Done. Mark unread changes only what was seen, so the count stays the same and a
 * rise is news. The mark lasts while the row stays unread with the same count, and the first snapshot and a new row have none.
 * Returns `prev` itself when nothing changed.
 */
function settle(prev: Marks | null, rows: readonly Pick<RowModel, "id" | "status" | "finished">[]): Marks {
  const marked = new Set<string>();
  for (const { id, status, finished = 0 } of rows) {
    const was = prev?.status.get(id);
    if (status === "done-unseen" && prev?.finished.get(id) === finished && (was === "done-seen" || (was === "done-unseen" && prev.marked.has(id)))) marked.add(id);
  }
  const unchanged = prev !== null && prev.status.size === rows.length && rows.every((r) => prev.status.get(r.id) === r.status && prev.finished.get(r.id) === (r.finished ?? 0)) && marked.size === prev.marked.size && [...marked].every((id) => prev.marked.has(id));
  return unchanged ? prev : { status: new Map(rows.map((r) => [r.id, r.status])), finished: new Map(rows.map((r) => [r.id, r.finished ?? 0])), marked };
}

/**
 * Flags each row whose unread check came from Mark unread (`RowModel.marked`), so every glyph drawn for it skips the check's draw,
 * which plays only when a cycle finishes (motion.css). Worked out in the render that brings the new status, so the glyph is never
 * drawn once without the flag.
 */
export function useMarkedRows(rows: RowModel[]): RowModel[] {
  const [marks, setMarks] = useState<Marks | null>(null);
  const next = settle(marks, rows);
  if (next !== marks) setMarks(next);
  return useMemo(() => (next.marked.size === 0 ? rows : rows.map((row) => (next.marked.has(row.id) ? { ...row, marked: true } : row))), [rows, next]);
}

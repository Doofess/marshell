import { useEffect, useMemo, useRef, useState } from "react";
import { calls } from "../sidebar/pulse";
import type { RowModel, RowStatus } from "../sidebar/types";

export const FLASH_MS = 600;

// A wait isn't here, and a row that calls (pulse.ts) never flashes: it pulses until it is answered or clicked (#801).
const ATTENTION: ReadonlySet<RowStatus> = new Set(["done-seen", "done-unseen", "error"]);

/**
 * The rows whose status just changed into a Done or an error that does not pulse, which want the user's eye once. A turn that ends
 * while its terminal is seen reads done-seen; one that ends unseen reads done-unseen and pulses instead, unless the person has
 * clicked it already. A move from unseen to seen is the person looking, unless the core's count of finished turns (`finished`,
 * per row in `prevFinished`) went up: the sessions stream keeps only the latest value, so a cycle can run between two snapshots
 * and show as Done to Done. A rise is news, with the status the same or not.
 */
export function attentionFlashes(prev: ReadonlyMap<string, RowStatus> | null, rows: RowModel[], prevFinished: ReadonlyMap<string, number> = new Map()): string[] {
  if (prev === null) return [];
  return rows.filter((row) => {
    const was = prev.get(row.id);
    if (row.muted || was === undefined || !ATTENTION.has(row.status) || calls(row)) return false;
    const done = (kind: RowStatus) => kind === "done-seen" || kind === "done-unseen";
    const cycled = done(row.status) && done(was) && (row.finished ?? 0) > (prevFinished.get(row.id) ?? 0);
    if (was === row.status) return cycled;
    // Between the two Done checks nothing finished unless the count rose: the person looked (unseen to seen).
    return cycled || !(done(was) && done(row.status));
  }).map((row) => row.id);
}

type Flash = { timer?: ReturnType<typeof setTimeout>; frame?: number };
function cancel(flash: Flash) {
  if (flash.timer !== undefined) clearTimeout(flash.timer);
  if (flash.frame !== undefined) cancelAnimationFrame(flash.frame);
}

export function useRowFlash(rows: RowModel[]): RowModel[] {
  const prev = useRef<ReadonlyMap<string, RowStatus> | null>(null);
  const prevFinished = useRef<ReadonlyMap<string, number>>(new Map());
  const runs = useRef(new Map<string, Flash>());
  const [flashing, setFlashing] = useState<ReadonlySet<string>>(() => new Set());

  useEffect(() => {
    const ids = attentionFlashes(prev.current, rows, prevFinished.current);
    prev.current = new Map(rows.map((row) => [row.id, row.status]));
    prevFinished.current = new Map(rows.map((row) => [row.id, row.finished ?? 0]));
    const present = new Set(rows.filter((row) => !row.muted).map((row) => row.id));
    const clear = (id: string) => setFlashing((current) => {
      const next = new Set(current);
      next.delete(id);
      return next;
    });
    for (const [id, run] of runs.current) {
      if (present.has(id)) continue;
      cancel(run);
      runs.current.delete(id);
      clear(id);
    }
    for (const id of ids) {
      const previous = runs.current.get(id);
      if (previous) cancel(previous);
      const run: Flash = {};
      runs.current.set(id, run);
      const start = () => {
        run.frame = undefined;
        setFlashing((current) => new Set(current).add(id));
        run.timer = setTimeout(() => {
          runs.current.delete(id);
          clear(id);
        }, FLASH_MS);
      };
      if (previous) {
        // Remove the animation for a frame before playing it again.
        clear(id);
        run.frame = requestAnimationFrame(start);
      } else {
        start();
      }
    }
  }, [rows]);

  useEffect(() => () => {
    for (const run of runs.current.values()) cancel(run);
    runs.current.clear();
    prev.current = null;
    prevFinished.current = new Map();
  }, []);

  // Memoised so the sidebar keeps the same rows between renders while nothing changes.
  // A row that now calls drops a flash still running: the flash's tint is 24%, and a calling row never passes 12% (#801).
  return useMemo(() => rows.map((row) => ({ ...row, flash: !row.muted && !calls(row) && flashing.has(row.id) })), [rows, flashing]);
}

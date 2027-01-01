import { useEffect, useMemo, useState } from "react";
import { windowFocused } from "../browser/pageFocus";
import { subscribePages } from "../browser/pageStore";
import type { RowModel } from "../sidebar/types";

/** Whether StackADE is in front: shown, and the window or a browser page in it has the keyboard. */
const inFront = () => document.visibilityState === "visible" && windowFocused();

function useInFront(): boolean {
  const [front, setFront] = useState(inFront);
  useEffect(() => {
    const read = () => setFront(inFront());
    read();
    window.addEventListener("focus", read);
    window.addEventListener("blur", read);
    // A window hidden to the tray may reach us with no blur.
    document.addEventListener("visibilitychange", read);
    const stopPages = subscribePages(read);
    return () => {
      window.removeEventListener("focus", read);
      window.removeEventListener("blur", read);
      document.removeEventListener("visibilitychange", read);
      stopPages();
    };
  }, []);
  return front;
}

/**
 * Flags each unseen Done the person has clicked (`RowModel.heeded`): its tab was the selected one while StackADE was in front
 * (the owner's rule of 2027-01-01, #801). It ends the row's pulse and tint alone: the check and the unread mark keep the core's
 * seen rule, which needs the terminal's last line. Kept by the count of finished turns, so the same Done never calls again and
 * the next one does. Worked out in the render that brings the row, which so never pulses for a frame. A reload forgets it.
 */
export function useHeededDones(rows: RowModel[], selectedId: string | undefined): RowModel[] {
  const front = useInFront();
  const [heeded, setHeeded] = useState<ReadonlyMap<string, number>>(() => new Map());
  const chosen = front ? rows.find((row) => row.id === selectedId) : undefined;
  const next = chosen === undefined || heeded.get(chosen.id) === (chosen.finished ?? 0) ? heeded : new Map(heeded).set(chosen.id, chosen.finished ?? 0);
  if (next !== heeded) setHeeded(next);
  return useMemo(() => {
    const done = (row: RowModel) => row.status === "done-unseen" && next.get(row.id) === (row.finished ?? 0);
    return rows.some(done) ? rows.map((row) => (done(row) ? { ...row, heeded: true } : row)) : rows;
  }, [rows, next]);
}

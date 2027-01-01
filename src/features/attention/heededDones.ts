import { useEffect, useMemo, useState } from "react";
import { windowFocused } from "../browser/pageFocus";
import { mainAreaHidden, type OnScreenFacts } from "../notifications/onScreen";
import { watchFocus } from "../notifications/watchFocus";
import type { RowModel } from "../sidebar/types";

/** Whether StackADE is in front: shown, and the window or a browser page in it has the keyboard. */
const inFront = () => document.visibilityState === "visible" && windowFocused();

function useInFront(): boolean {
  const [front, setFront] = useState(inFront);
  useEffect(() => {
    const read = () => setFront(inFront());
    read();
    const stop = watchFocus(read, read);
    // A window hidden to the tray may reach us with no blur.
    document.addEventListener("visibilitychange", read);
    return () => {
      stop();
      document.removeEventListener("visibilitychange", read);
    };
  }, []);
  return front;
}

/**
 * Flags each unread Done the person has clicked (`RowModel.heeded`): its tab was the selected one, with StackADE in front and
 * nothing covering the terminal (the owner's "until you click it" of 2027-01-01, #801). Settings, History, the Departures
 * board or a side pane over the terminal hide it (`mainAreaHidden`); a terminal only scrolled up still counts. It ends the
 * row's pulse and tint alone: the check and the unread mark keep the core's seen rule, which needs the terminal's last line.
 * Kept by the count of finished turns, so the same Done never calls again and the next one does. Worked out in the render
 * that brings the row, which so never pulses for a frame. A reload forgets it.
 *
 * `pane` names what of the side pane decides whether it covers. Its mode reaches the app one render late, so after a change of
 * the selected tab, the main view or `pane`, nothing counts as looked at until that render has come.
 */
export function useHeededDones(rows: RowModel[], view: Pick<OnScreenFacts, "mainView" | "layers" | "paneMode" | "selected">, pane: string): RowModel[] {
  const front = useInFront();
  const [heeded, setHeeded] = useState<ReadonlyMap<string, number>>(() => new Map());
  const at = `${view.selected}|${view.mainView}|${pane}`;
  const [told, setTold] = useState<string>();
  useEffect(() => setTold(at), [at]);
  const looking = front && told === at && !mainAreaHidden(view);
  const chosen = looking ? rows.find((row) => row.id === view.selected) : undefined;
  let next = heeded;
  // The core counts from nothing again after Resume: a click on a higher number is of a terminal's life that is over.
  for (const row of rows) {
    if ((next.get(row.id) ?? 0) <= (row.finished ?? 0)) continue;
    const kept = new Map(next);
    kept.delete(row.id);
    next = kept;
  }
  if (chosen !== undefined && next.get(chosen.id) !== (chosen.finished ?? 0)) next = new Map(next).set(chosen.id, chosen.finished ?? 0);
  if (next !== heeded) setHeeded(next);
  return useMemo(() => {
    const done = (row: RowModel) => row.status === "done-unseen" && next.get(row.id) === (row.finished ?? 0);
    return rows.some(done) ? rows.map((row) => (done(row) ? { ...row, heeded: true } : row)) : rows;
  }, [rows, next]);
}

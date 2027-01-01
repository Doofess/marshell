import { useCallback, useEffect, useMemo, useRef, useState } from "react";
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

/** What the drawn window shows, as far as heeding reads it. `pane` is what of the side pane decides whether it covers. */
export type Drawn = Pick<OnScreenFacts, "mainView" | "layers" | "paneMode" | "selected"> & {
  pane: { owner: string; open: boolean; expanded: string | null };
};

/** The clicks held, with this row's among them: the turns it had finished by then. */
function clicked(held: ReadonlyMap<string, number>, row: RowModel): ReadonlyMap<string, number> {
  const finished = row.finished ?? 0;
  return held.get(row.id) === finished ? held : new Map(held).set(row.id, finished);
}

/**
 * Flags each unread Done the person has clicked (`RowModel.heeded`, the owner's "until you click it" of 2027-01-01, #801).
 * Settings, History, the Departures board or a side pane over the terminal hide it (`mainAreaHidden`); a terminal only
 * scrolled up still counts. It ends the row's pulse and tint alone: the check and the unread mark keep the core's seen rule, which needs the terminal's last line.
 * Kept by the count of finished turns, so the same Done never calls again and the next one does. Worked out in the render
 * that brings the row, which so never pulses for a frame. A reload forgets it.
 *
 * Two things count as the click. `heed` is the person's own step to a tab (every `pick`), whatever covers its terminal and
 * though it was selected already. Without one, the selected tab's terminal has to be on screen with StackADE in front.
 *
 * `drawn` is null until the window is drawn, and nothing counts before. The side pane's mode reaches the app one render late,
 * so after a change of the selected tab, the main view or `drawn.pane`, the terminal isn't taken as on screen until that
 * render has come.
 */
export function useHeededDones(rows: RowModel[], drawn: Drawn | null): { rows: RowModel[]; heed: (tabId: string) => void } {
  const front = useInFront();
  const [heeded, setHeeded] = useState<ReadonlyMap<string, number>>(() => new Map());
  const heedable = useRef<RowModel[]>([]);
  heedable.current = drawn === null ? [] : rows;
  const heed = useCallback((tabId: string) => {
    const row = heedable.current.find((r) => r.id === tabId);
    if (row !== undefined) setHeeded((held) => clicked(held, row));
  }, []);
  const at = drawn && `${drawn.selected}|${drawn.mainView}|${drawn.pane.owner}|${drawn.pane.open}|${drawn.pane.expanded}`;
  const [told, setTold] = useState<string | null>(null);
  useEffect(() => setTold(at), [at]);
  const seen = front && drawn !== null && told === at && !mainAreaHidden(drawn) ? drawn.selected : null;
  const chosen = rows.find((row) => row.id === seen);
  let next = heeded;
  // The core counts from nothing again after Resume: a click on a higher number is of a terminal's life that is over.
  for (const row of rows) {
    if ((next.get(row.id) ?? 0) <= (row.finished ?? 0)) continue;
    const kept = new Map(next);
    kept.delete(row.id);
    next = kept;
  }
  if (chosen !== undefined) next = clicked(next, chosen);
  if (next !== heeded) setHeeded(next);
  const flagged = useMemo(() => {
    const done = (row: RowModel) => row.status === "done-unseen" && next.get(row.id) === (row.finished ?? 0);
    return rows.some(done) ? rows.map((row) => (done(row) ? { ...row, heeded: true } : row)) : rows;
  }, [rows, next]);
  return { rows: flagged, heed };
}

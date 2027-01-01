import { useEffect, useRef } from "react";
import type { Endpoint } from "../../generated/Endpoint";
import { ui, type ViewReport } from "../../lib/api/ui";
import { windowFocused } from "../browser/pageFocus";
import { subscribePages } from "../browser/pageStore";
import { onScreenReport, type OnScreenFacts } from "./onScreen";

const MIN_GAP_MS = 200;

type Send = (ep: Endpoint, report: ViewReport) => Promise<void>;

/** A report waiting to go out, with what the reporter must remember about it. */
interface Entry {
  report: ViewReport;
  /** Sent even when equal to the last value sent: a focus gain (see `update`). */
  force: boolean;
  /** A move: it names another main-area terminal or another selected tab. A failed send of it is retried once. */
  moved: boolean;
  retried: boolean;
}

/**
 * Sends the view report to one core: at most once per 200 ms (the first at once, a burst's last after the gap) and never the
 * value it last sent, except on a focus gain. A failed send is forgotten, so the next change sends again. A move, a change of the
 * main-area terminal or of the selected tab, skips the gap: the core releases Mark unread's hold when it hears the main area name
 * something else and then the terminal again, and ends a tab's "Command Finished" when it hears that tab selected (#800), also under a
 * cover, where the main area names none. So a quick A, B, A has to send the B, which a throttle that keeps only the latest value would
 * drop. The moves queue in order, and one that fails is retried once, ahead of what is queued behind it, so the core still hears it.
 *
 * One send is in flight at a time, the next starts when it settles: two requests on the wire can reach the core out of order,
 * and the core keeps whichever it handled last, so it could hold an older main area than the window draws. Behind a send in
 * flight, a change that is no move folds into the newest queued report, or into the one waiting on the gap.
 */
class ViewReporter {
  private lastKey: string | null = null;
  private lastAt = -Infinity;
  /** The last report handed in, sent or not; null before the first. */
  private last: ViewReport | null = null;
  /** The moves, oldest first, none of them to be dropped or reordered. */
  private queue: Entry[] = [];
  /** The latest of the changes that are no move, which wait on the gap. */
  private pending: Entry | null = null;
  private inFlight = false;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private stopped = false;

  constructor(
    private ep: Endpoint,
    private send: Send,
  ) {}

  /**
   * `force` is a focus gain: the core applies a view only on hearing one, and a window shown again from the tray may have
   * hidden without a blur reaching us, so the report equals the last one sent and still has to go out. It is still one send at a
   * time, and it folds into a queued report like any other.
   */
  update(report: ViewReport, force = false): void {
    const moved = this.last !== null && (report.main_tab !== this.last.main_tab || report.selected_tab !== this.last.selected_tab);
    this.last = report;
    if (moved) {
      // The report names the whole state, so it covers a waiting change that is no move.
      this.pending = null;
      this.queue.push({ report, force, moved: true, retried: false });
    } else if (this.queue.length > 0) {
      // Same main terminal and selected tab as the queue's last report, which this one then updates.
      const last = this.queue[this.queue.length - 1]!;
      this.queue[this.queue.length - 1] = { ...last, report, force: last.force || force };
    } else {
      this.pending = { report, force: force || (this.pending?.force ?? false), moved: false, retried: false };
    }
    this.pump();
  }

  stop(): void {
    this.stopped = true;
    clearTimeout(this.timer);
    this.timer = undefined;
    this.queue = [];
    this.pending = null;
  }

  private pump(): void {
    while (!this.stopped && !this.inFlight) {
      let entry = this.queue.shift();
      if (entry === undefined) {
        if (this.pending === null) return;
        const wait = this.lastAt + MIN_GAP_MS - Date.now();
        if (wait > 0) {
          this.timer ??= setTimeout(() => {
            this.timer = undefined;
            this.pump();
          }, wait);
          return;
        }
        entry = this.pending;
        this.pending = null;
      }
      const sent = entry;
      const key = JSON.stringify(sent.report);
      if (key === this.lastKey && !sent.force) continue;
      this.lastKey = key;
      this.lastAt = Date.now();
      this.inFlight = true;
      // The executor runs at once and turns a synchronous throw into a rejection.
      new Promise<void>((resolve) => resolve(this.send(this.ep, sent.report))).then(
        () => this.settled(),
        () => {
          if (this.lastKey === key) this.lastKey = null;
          // The core never heard this main area, so it would never hear it leave. Ahead of what is queued, once.
          if (sent.moved && !sent.retried && !this.stopped) this.queue.unshift({ ...sent, force: false, retried: true });
          this.settled();
        },
      );
    }
  }

  private settled(): void {
    this.inFlight = false;
    this.pump();
  }
}

/**
 * Tells the core whether the window has focus, which terminals are on screen, which one the main area draws and which is selected, from
 * what the window draws (`onScreenReport`). A restarted core hands over a new endpoint and knows nothing yet, so it gets the report again.
 */
export function useViewReport(endpoint: Endpoint | null | undefined, facts: Omit<OnScreenFacts, "windowFocused">, send: Send = ui.putView): void {
  const latest = useRef(facts);
  latest.current = facts;
  const reporter = useRef<ViewReporter | null>(null);
  const now = () => onScreenReport({ ...latest.current, windowFocused: windowFocused() });
  // The whole report but the focus, which has its own events.
  const key = JSON.stringify(onScreenReport({ ...facts, windowFocused: true }));

  useEffect(() => {
    if (!endpoint) return;
    const r = new ViewReporter(endpoint, send);
    reporter.current = r;
    // A page with the keyboard takes it from the app's document (`document.hasFocus()` goes false), and still counts as the window's.
    const report = () => r.update(now());
    // The core applies a view only on hearing one, so a focus gain sends even a report equal to the last (a window shown again from the tray).
    const gained = () => r.update(now(), true);
    report();
    window.addEventListener("focus", gained);
    window.addEventListener("blur", report);
    const stopPages = subscribePages(report);
    return () => {
      window.removeEventListener("focus", gained);
      window.removeEventListener("blur", report);
      stopPages();
      r.stop();
      reporter.current = null;
    };
  }, [endpoint, send]);

  useEffect(() => {
    reporter.current?.update(now());
  }, [key]);
}

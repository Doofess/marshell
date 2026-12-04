import { useEffect, useRef } from "react";
import type { Endpoint } from "../../generated/Endpoint";
import { ui, type ViewReport } from "../../lib/api/ui";
import { windowFocused } from "../browser/pageFocus";
import { subscribePages } from "../browser/pageStore";
import { onScreenReport, type OnScreenFacts } from "./onScreen";

const MIN_GAP_MS = 200;

type Send = (ep: Endpoint, report: ViewReport) => Promise<void>;

/**
 * Sends the view report to one core: at most once per 200 ms (the first at once, a burst's last after the gap) and never the
 * value it last sent. A failed send is forgotten, so the next change sends again. A change of the main-area terminal skips the
 * gap: the core releases Mark unread's hold when it hears the main area name something else and then the terminal again, so a
 * quick A, B, A has to send the B, which a throttle that keeps only the latest value would drop. Those changes queue in order.
 *
 * One send is in flight at a time, the next starts when it settles: two requests on the wire can reach the core out of order,
 * and the core keeps whichever it handled last, so it could hold an older main area than the window draws. Behind a send in
 * flight, a change that is not the main terminal's folds into the newest queued report, or into the one waiting on the gap.
 */
class ViewReporter {
  private lastKey: string | null = null;
  private lastAt = -Infinity;
  private lastMain: string | null | undefined;
  /** Main-area changes, oldest first, none of them to be dropped or reordered. */
  private queue: ViewReport[] = [];
  /** The latest of the changes that are not the main terminal's, which wait on the gap. */
  private pending: ViewReport | null = null;
  private inFlight = false;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private stopped = false;

  constructor(
    private ep: Endpoint,
    private send: Send,
  ) {}

  update(report: ViewReport): void {
    const mainMoved = this.lastMain !== undefined && report.main_tab !== this.lastMain;
    this.lastMain = report.main_tab;
    if (mainMoved) {
      // The report names the whole state, so it covers a waiting change that is not the main terminal's.
      this.pending = null;
      this.queue.push(report);
    } else if (this.queue.length > 0) {
      // Same main terminal as the queue's last report, which this one then updates.
      this.queue[this.queue.length - 1] = report;
    } else {
      this.pending = report;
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
      let report = this.queue.shift();
      if (report === undefined) {
        if (this.pending === null) return;
        const wait = this.lastAt + MIN_GAP_MS - Date.now();
        if (wait > 0) {
          this.timer ??= setTimeout(() => {
            this.timer = undefined;
            this.pump();
          }, wait);
          return;
        }
        report = this.pending;
        this.pending = null;
      }
      const key = JSON.stringify(report);
      if (key === this.lastKey) continue;
      this.lastKey = key;
      this.lastAt = Date.now();
      this.inFlight = true;
      // The executor runs at once and turns a synchronous throw into a rejection.
      new Promise<void>((resolve) => resolve(this.send(this.ep, report))).then(
        () => this.settled(),
        () => {
          if (this.lastKey === key) this.lastKey = null;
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
 * Tells the core whether the window has focus, which terminals are on screen and which one the main area draws, from what the
 * window draws (`onScreenReport`). A restarted core hands over a new endpoint and knows nothing yet, so it gets the report again.
 */
export function useViewReport(endpoint: Endpoint | null | undefined, facts: Omit<OnScreenFacts, "windowFocused">, send: Send = ui.putView): void {
  const latest = useRef(facts);
  latest.current = facts;
  const reporter = useRef<ViewReporter | null>(null);
  const now = () => onScreenReport({ ...latest.current, windowFocused: windowFocused() });
  const { visible_tabs, main_tab } = onScreenReport({ ...facts, windowFocused: true });
  const key = `${main_tab ?? ""}\n${visible_tabs.join("\n")}`;

  useEffect(() => {
    if (!endpoint) return;
    const r = new ViewReporter(endpoint, send);
    reporter.current = r;
    // A page with the keyboard takes it from the app's document (`document.hasFocus()` goes false), and still counts as the window's.
    const report = () => r.update(now());
    report();
    window.addEventListener("focus", report);
    window.addEventListener("blur", report);
    const stopPages = subscribePages(report);
    return () => {
      window.removeEventListener("focus", report);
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

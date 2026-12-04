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
 * quick A, B, A has to send the B, which a throttle that keeps only the latest value would drop.
 */
class ViewReporter {
  private lastKey: string | null = null;
  private lastAt = -Infinity;
  private lastMain: string | null | undefined;
  private pending: ViewReport | null = null;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private stopped = false;

  constructor(
    private ep: Endpoint,
    private send: Send,
  ) {}

  update(report: ViewReport): void {
    this.pending = report;
    const mainMoved = this.lastMain !== undefined && report.main_tab !== this.lastMain;
    this.lastMain = report.main_tab;
    if (mainMoved) {
      clearTimeout(this.timer);
      return this.flush();
    }
    if (this.timer !== undefined) return;
    const wait = this.lastAt + MIN_GAP_MS - Date.now();
    if (wait <= 0) this.flush();
    else this.timer = setTimeout(() => this.flush(), wait);
  }

  stop(): void {
    this.stopped = true;
    clearTimeout(this.timer);
    this.timer = undefined;
  }

  private flush(): void {
    this.timer = undefined;
    const report = this.pending;
    this.pending = null;
    if (this.stopped || report === null) return;
    const key = JSON.stringify(report);
    if (key === this.lastKey) return;
    this.lastKey = key;
    this.lastAt = Date.now();
    this.send(this.ep, report).catch(() => {
      if (this.lastKey === key) this.lastKey = null;
    });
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

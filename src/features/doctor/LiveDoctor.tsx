import { useCallback, useEffect, useReducer, useRef, useState } from "react";
import type { ConfigPreview } from "../../generated/ConfigPreview";
import type { DoctorSummary } from "../../generated/DoctorSummary";
import type { Endpoint } from "../../generated/Endpoint";
import type { SessionInfo } from "../../generated/SessionInfo";
import { applyFix, doctorReport, keepDoctorItem, lastFix, measureMcpServers, planFix, runCliDoctors, runDoctor, undoDifferences, undoFix } from "../../lib/api/doctor";
import { ApiError } from "../../lib/api/client";
import { useDialogFocus } from "../../lib/useDialogFocus";
import { useCoverPage } from "../browser/pageCover";
import { needsBypassAck, type SessionActions } from "../sessions/sessionActions";
import { DoctorPage } from "./DoctorPage";
import { doctorReducer, INITIAL_DOCTOR } from "./doctorModel";
import { cliDoneAnnouncement } from "./cliDoctors";
import { measureDoneAnnouncement } from "./measure";
import { useClickRun } from "./useClickRun";
import { planRestarts, skippedReceipt } from "./doctorRestart";
import { checkDoneAnnouncement, fixAnnouncement, onRunAnswer, onSummary, rowFocusGone, RUN_STOPPED, RUN_STOPPED_ANNOUNCEMENT, undoRefusedAnnouncement, watchFrom } from "./doctorUi";
import { keepDone, keepFocusKey, keepFocusLost, pressKeep } from "./keep";
import { selectedFixable } from "./report";
import type { DoctorItem, DoctorOpen } from "./types";
import { DifferencesSheet, FixSheet } from "./FixSheet";
import "./LiveDoctor.css";

const message = (e: unknown) => (e instanceof ApiError ? e.message : e instanceof Error ? e.message : String(e));
const plural = (n: number) => (n === 1 ? "terminal" : "terminals");
/** The item id of the Doctor row that holds `el` (`data-doctor-item`), if any. */
const focusedRow = (el: Element | null) => el?.closest<HTMLElement>("[data-doctor-item]")?.dataset.doctorItem;

export type LiveDoctorProps = {
  endpoint: Endpoint | null;
  /** The latest `doctor` frame; a finished one (a newer `checked_at_ms`) reloads the report while the page is open. */
  summary: DoctorSummary | null;
  infos: readonly SessionInfo[];
  /** Whether the session is working right now; "Restart them" leaves such a session alone. */
  isWorking: (tabId: string) => boolean;
  actions: SessionActions;
  /** The window's announcer. */
  announce: (text: string) => void;
  onOpenAgents: () => void;
  /** A finding's "Open <file>". The owner closes the Doctor when the file opened. */
  onOpenFile: (open: DoctorOpen) => void;
  onClose: () => void;
};

/**
 * The Doctor over the live window: opening it shows the last report and runs a check, and everything it changes goes through the core's preview and apply.
 * The page, the fix sheet and the toast are Task 7's components; this keeps their state (`doctorReducer`) and makes the calls.
 */
export function LiveDoctor({ endpoint, summary, infos, isWorking, actions, announce, onOpenAgents, onOpenFile, onClose }: LiveDoctorProps) {
  const [m, dispatch] = useReducer(doctorReducer, INITIAL_DOCTOR);
  const [diff, setDiff] = useState<ConfigPreview | null>(null);
  const [keeping, setKeeping] = useState<string>();
  const [keepError, setKeepError] = useState<string>();
  // The mark of the button a press swapped away (`keepFocusKey`), until the report that holds its successor is shown.
  const keepFocus = useRef<{ key: string; id: string }>(undefined);
  // The item of the row that held the focus when the page's check ended, until its report is shown.
  const checkFocus = useRef<string>(undefined);
  const [nowMs, setNowMs] = useState(() => Date.now());
  const startedAt = useRef(Date.now());
  const root = useRef<HTMLDivElement>(null);
  useCoverPage();
  const sheetOpen = useRef(false);
  sheetOpen.current = m.plan !== null || diff !== null;
  useDialogFocus(root, root, () => {
    if (!sheetOpen.current) onClose();
  });

  useEffect(() => {
    const id = setInterval(() => setNowMs(Date.now()), 1000);
    return () => clearInterval(id);
  }, []);

  // The phase as last drawn, so a report that ends the page's own check is announced and no other is.
  const phase = useRef(m.phase);
  phase.current = m.phase;
  // Through a ref: the open effect hangs on `load`, and a new `announce` must not start another check.
  const say = useRef(announce);
  say.current = announce;

  const stopped = useCallback(() => {
    dispatch({ type: "runFailed", message: RUN_STOPPED });
    say.current(RUN_STOPPED_ANNOUNCEMENT);
  }, []);

  // `failedAfter`: the page's check failed after the run this report came from, so the failure is shown beside it, and the
  // report is not announced as the check's (round 4 of #327's review).
  const load = useCallback(
    async (failedAfter = false) => {
      if (!endpoint) return;
      try {
        const report = await doctorReport(endpoint);
        if (report) {
          const ended = phase.current === "running";
          // The row that holds the focus as the check's report replaces the rows; the effect below moves the focus if it is gone.
          if (ended) checkFocus.current = focusedRow(document.activeElement);
          dispatch({ type: "reportLoaded", report });
          // The rows a person may be reading change under them (#309).
          if (ended && !failedAfter) say.current(checkDoneAnnouncement(report));
        }
        if (failedAfter) stopped();
      } catch (e) {
        dispatch({ type: "runFailed", message: failedAfter ? RUN_STOPPED : message(e) });
        if (failedAfter) say.current(RUN_STOPPED_ANNOUNCEMENT);
      }
    },
    [endpoint, stopped],
  );

  // What the page has seen of the core's runs (`onSummary`), and the latest summary, read again once the page's run request
  // is answered: a summary that came before the answer, while the page didn't know what came before its check, did nothing.
  const watch = useRef(watchFrom(summary));
  const latest = useRef(summary);
  latest.current = summary;

  // A run that finishes while the page is open (a newer `checked_at_ms`) loads its report. One that failed in the core
  // ends the page's check as a failure, with the last report still on screen (#309): the newest good one, loaded first
  // when a run before the failed one ended well (round 4 of #327's review).
  const react = useCallback(() => {
    const r = onSummary(watch.current, latest.current, phase.current === "running");
    watch.current = r.watch;
    if (r.load) void load(r.failed);
    else if (r.failed) stopped();
  }, [load, stopped]);

  const run = useCallback(async () => {
    if (!endpoint) return;
    startedAt.current = Date.now();
    setNowMs(Date.now());
    dispatch({ type: "runStarted" });
    try {
      const s = await runDoctor(endpoint);
      const r = onRunAnswer(watch.current, s);
      watch.current = r.watch;
      if (r.failed) stopped();
      else if (!s.running) await load();
      else react();
    } catch (e) {
      // What came before is known as well as it can be: the latest summary.
      if (latest.current) watch.current = onRunAnswer(watch.current, { ...latest.current, running: true }).watch;
      else watch.current = { ...watch.current, known: true };
      dispatch({ type: "runFailed", message: message(e) });
    }
  }, [endpoint, load, react, stopped]);

  // Opening the page runs the check, shows the last report while it runs (#309), and reads the last fix, so Undo last fix is
  // in the header after a restart. The core joins a check that is already going rather than queueing another.
  useEffect(() => {
    void run();
    if (!endpoint) return;
    doctorReport(endpoint).then((report) => report && dispatch({ type: "lastLoaded", report }), () => {});
    lastFix(endpoint).then((fix) => dispatch({ type: "undoLoaded", fix }), () => {});
  }, [endpoint, run]);

  useEffect(() => react(), [summary, react]);

  // The CLI doctors and Measure: each button stays busy from the click until the report carries a newer run.
  const cli = useClickRun({
    endpoint,
    report: m.report,
    running: summary?.cli_running ?? false,
    at: (r) => r.cli_checked_at_ms,
    start: runCliDoctors,
    isRunning: (s) => s.cli_running,
    load,
    announce,
    done: cliDoneAnnouncement,
    failed: (e) => `Couldn't run the CLI doctors: ${e}`,
  });
  const measure = useClickRun({
    endpoint,
    report: m.report,
    running: summary?.measuring ?? false,
    at: (r) => r.measured_at_ms,
    start: measureMcpServers,
    isRunning: (s) => s.measuring,
    load,
    announce,
    done: measureDoneAnnouncement,
    failed: (e) => `Couldn't measure the MCP servers: ${e}`,
  });

  // Keep my file and Stop keeping write nothing of the CLI's: the core remembers the choice and asks for a new run.
  const keep = async (item: DoctorItem) => {
    if (!endpoint || !item.action || keeping || m.phase === "fixing") return;
    // Use this copy's text writes the doc, so it goes through the fix sheet: the plan, Apply, Reload and Undo are the Doctor's own.
    if (item.action === "useCopy") {
      setKeepError(undefined);
      setKeeping(item.id);
      try {
        dispatch({ type: "planned", plan: await planFix(endpoint, [`libadopt.${item.id.slice("libdrift.".length)}`]) });
      } catch (e) {
        announce(`Couldn't prepare the fix: ${message(e)}`);
        void run();
      }
      setKeeping(undefined);
      return;
    }
    setKeepError(undefined);
    setKeeping(item.id);
    // Set before the request: the new report can be shown before the reply is handled, and the focus effect runs once
    // per report. Until the row is gone the effect leaves this alone.
    keepFocus.current = { key: keepFocusKey(item), id: item.id };
    const r = await pressKeep(() => keepDoctorItem(endpoint, item.id, item.action === "keep"), load);
    setKeeping(undefined);
    if (!r.ok) {
      keepFocus.current = undefined;
      setKeepError(r.message);
      announce(r.message);
      return;
    }
    announce(keepDone(item.action));
  };

  // A press swaps the row for its other form. The pressed button is gone with it, so the focus goes to the button that
  // took its place, unless the person has moved the focus somewhere else in the meantime.
  useEffect(() => {
    const want = keepFocus.current;
    // Until the new report is shown the pressed row is still there, with the focus on its button.
    if (!want || !m.report || m.report.items.some((i) => i.id === want.id)) return;
    keepFocus.current = undefined;
    if (!keepFocusLost(document.activeElement, document.body, root.current)) return;
    const next = [...(root.current?.querySelectorAll<HTMLElement>("[data-doctor-keep]") ?? [])].find((b) => b.dataset.doctorKeep === want.key);
    (next ?? root.current)?.focus();
  }, [m.report]);

  // A check that ends replaces the rows. When the row that held the focus is not in the new report, the focus goes to the
  // report's status line rather than to nothing, unless the person has moved it meanwhile (review of #309).
  useEffect(() => {
    const was = checkFocus.current;
    checkFocus.current = undefined;
    if (!m.report || !rowFocusGone(was, m.report)) return;
    if (!keepFocusLost(document.activeElement, document.body, root.current)) return;
    root.current?.querySelector<HTMLElement>("[data-doctor-status]")?.focus();
  }, [m.report]);

  const fix = async () => {
    if (!endpoint || !m.report) return;
    const ids = selectedFixable(m.report, m.selected).map((i) => i.id);
    try {
      dispatch({ type: "planned", plan: await planFix(endpoint, ids) });
    } catch (e) {
      announce(`Couldn't prepare the fix: ${message(e)}`);
      void run();
    }
  };

  const confirm = async () => {
    if (!endpoint || !m.plan) return;
    dispatch({ type: "fixStarted" });
    try {
      const r = await applyFix(endpoint, m.plan.preview);
      if (r.ok) {
        dispatch({ type: "fixApplied", fix: r.fix });
        announce(fixAnnouncement(r.fix).text);
      } else if (r.conflict) dispatch({ type: "fixConflict" });
      else {
        dispatch({ type: "fixFailed" });
        announce(r.message);
      }
    } catch (e) {
      dispatch({ type: "fixFailed" });
      announce(`Couldn't apply the fix: ${message(e)}`);
    }
  };

  const reload = async () => {
    if (!endpoint || !m.plan) return;
    try {
      dispatch({ type: "planned", plan: await planFix(endpoint, m.plan.item_ids) });
    } catch (e) {
      dispatch({ type: "cancelPlan" });
      announce(`Couldn't prepare the fix: ${message(e)}`);
      void run();
    }
  };

  const undo = async () => {
    if (!endpoint) return;
    try {
      const r = await undoFix(endpoint);
      if (r.ok) {
        dispatch({ type: "undone" });
        announce("The last fix is undone.");
        void run();
      } else if ("changed" in r) {
        dispatch({ type: "undoStale" });
        announce(undoRefusedAnnouncement(r.changed).text);
      } else announce(r.message);
    } catch (e) {
      announce(`Couldn't undo the last fix: ${message(e)}`);
    }
  };

  const showDifferences = async () => {
    if (!endpoint || !m.undo) return;
    try {
      setDiff(await undoDifferences(endpoint, m.undo.snapshot_id));
    } catch (e) {
      announce(`Couldn't show the differences: ${message(e)}`);
    }
  };

  const restart = async () => {
    if (!m.undo) return;
    const { go, skipped } = planRestarts(m.undo.restart, infos, isWorking, (i) => i.mode !== null && needsBypassAck(i, i.mode, actions.sessionSkipsAll(i)));
    dispatch({ type: "undoLoaded", fix: { ...m.undo, restart: [] } });
    const done = await Promise.all(go.map((g) => actions.restartNow(g.tabId, g.mode, g.elevated)));
    const failed = go.filter((_, i) => !done[i]).map((g) => g.label);
    const restarted = done.filter(Boolean).length;
    const parts = [restarted > 0 ? `Restarted ${restarted} ${plural(restarted)}.` : null, skippedReceipt([...skipped, ...failed])].filter((p) => p !== null);
    if (parts.length > 0) announce(parts.join(" "));
  };

  return (
    <div ref={root} className="live-doctor" role="dialog" aria-modal="true" aria-label="Doctor" tabIndex={-1}>
      <div className="live-doctor__bar">
        <button type="button" className="live-doctor__close" onClick={onClose}>
          Close
        </button>
      </div>
      <DoctorPage
        report={m.report}
        phase={m.phase}
        selected={m.selected}
        undo={m.undo ?? undefined}
        nowMs={nowMs}
        elapsedMs={nowMs - startedAt.current}
        failure={m.failure}
        onToggle={(id) => dispatch({ type: "toggle", id })}
        onFix={() => void fix()}
        onRunAgain={() => void run()}
        cliRunning={cli.pending || !!summary?.cli_running}
        onRunCliDoctors={() => void cli.run()}
        measuring={measure.pending || !!summary?.measuring}
        onMeasure={() => void measure.run()}
        onUndo={() => void undo()}
        onShowDifferences={() => void showDifferences()}
        onOpenAgents={onOpenAgents}
        onOpenFile={onOpenFile}
        onRestart={() => void restart()}
        onKeep={(item) => void keep(item)}
        keeping={keeping}
        keepError={keepError}
      />
      {m.plan && (
        <div className="live-doctor__sheet">
          <FixSheet plan={m.plan} busy={m.phase === "fixing"} conflict={m.conflict} onConfirm={() => void confirm()} onCancel={() => dispatch({ type: "cancelPlan" })} onReload={() => void reload()} />
        </div>
      )}
      {diff && (
        <div className="live-doctor__sheet">
          <DifferencesSheet preview={diff} onClose={() => setDiff(null)} />
        </div>
      )}
    </div>
  );
}

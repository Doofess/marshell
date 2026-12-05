import { useId } from "react";
import { EmptyState } from "../../components/EmptyState/EmptyState";
import { Page } from "../../components/Page/Page";
import { EMPTY_STATES } from "../onboarding/emptyStates";
import { agoText, cliLine } from "./cliDoctors";
import { measureLine } from "./measure";
import { DoctorRow } from "./DoctorRow";
import { UndoToast } from "./UndoToast";
import { showProgress } from "./doctorUi";
import { counts, fixHeadline, groups, selectedFixable } from "./report";
import type { DoctorItem, DoctorLastFix, DoctorOpen, DoctorReport } from "./types";
import { undoOffer, undoState } from "./undo";
import "./Doctor.css";

export type DoctorPhase = "running" | "ready" | "fixing" | "fixed" | "failed";
const plural = (n: number, one: string, many: string) => (n === 1 ? one : many);

export type DoctorPageProps = {
  report: DoctorReport | null;
  phase: DoctorPhase;
  selected: ReadonlySet<string>;
  undo?: DoctorLastFix;
  nowMs: number;
  elapsedMs?: number;
  failure?: string;
  onToggle: (id: string) => void;
  onFix: () => void;
  onRunAgain: () => void;
  /** The CLI doctors are running (the button's own click or the core's). */
  cliRunning: boolean;
  onRunCliDoctors: () => void;
  /** Measuring the MCP servers is running (the button's own click or the core's). */
  measuring: boolean;
  onMeasure: () => void;
  onUndo: () => void;
  onShowDifferences: () => void;
  onOpenAgents: () => void;
  /** A finding's "Open <file>": the file opens in the side pane, at the finding's line. */
  onOpenFile?: (open: DoctorOpen) => void;
  /** The toast's "Restart them"; the brief's prop list leaves it out, but the toast needs it. */
  onRestart?: () => void;
  /** A row's Keep my file or Stop keeping: it writes nothing of the CLI's and checks no row. */
  onKeep?: (item: DoctorItem) => void;
  /** The id of the row whose Keep or Stop keeping request is running. */
  keeping?: string;
  /** Why the last Keep or Stop keeping press failed. */
  keepError?: string;
};

/**
 * The Doctor page: one report in three groups, one combined fix for the rows that are checked. While a check runs the last
 * report stays listed, read-only, and "Checking…" shows after the first 150 ms; a failure says why and offers Run again; after a fix each fixed row says Fixed in words, the receipt toast
 * floats for 10 seconds and then Undo last fix stays in the header. Info (managed settings) is listed and never has a control.
 */
export function DoctorPage({ report, phase, selected, undo, nowMs, elapsedMs = 0, failure, onToggle, onFix, onRunAgain, cliRunning, onRunCliDoctors, measuring, onMeasure, onUndo, onShowDifferences, onOpenAgents, onOpenFile, onRestart, onKeep, keeping, keepError }: DoctorPageProps) {
  const uid = useId();
  const c = report ? counts(report) : { issues: 0, fixable: 0, unfixable: 0, offered: 0 };
  const chosen = report ? selectedFixable(report, selected).length : 0;
  const fixedIds = new Set(phase === "fixed" ? undo?.item_ids : []);
  const fixedCount = report ? report.items.filter((i) => i.group !== "info" && fixedIds.has(i.id)).length : 0;
  // A record read back when the page opens (after a restart) shows in the header too; its toast is long gone or never shown.
  const rawOffer = (phase === "fixed" || phase === "ready") && undo ? undoOffer(undoState(undo), nowMs) : undefined;
  const offer = rawOffer && phase !== "fixed" && rawOffer.kind === "toast" ? { kind: "header" as const, text: "Undo last fix" } : rawOffer;
  // While a check runs, the last report stays on screen, read-only, until the check's own report replaces it, and after
  // a check that failed it stays beside the reason (#309), an all-clear one as All clear.
  const clear = !!report && report.items.length === 0 && (phase === "ready" || phase === "running" || phase === "failed");
  const clearCopy = EMPTY_STATES.find((e) => e.id === "doctor-clear")!;
  const checked = report ? `${agoText(report.checked_at_ms, nowMs)} ago` : "–";
  const listed = !!report;
  const readOnly = phase === "fixing" || phase === "running" || phase === "failed";
  // Busy only while nothing can be read yet (the first check) or a fix is written: rows on screen stay readable.
  const busy = (phase === "running" && !report) || phase === "fixing";

  const running = phase === "running";
  // While a check runs only Run again stays, unavailable, in its own place: the button a person pressed keeps the focus
  // rather than leaving it on the body (pre-merge review of #327).
  const actions = (
    <>
      {phase === "ready" && c.offered > 0 && (
        <button type="button" className="doctor__btn" data-primary disabled={chosen === 0} onClick={onFix}>
          {fixHeadline(chosen)}
        </button>
      )}
      {phase === "fixing" && (
        <button type="button" className="doctor__btn" data-primary aria-disabled="true">
          Fixing…
        </button>
      )}
      {offer?.kind === "header" && (
        <button type="button" className="doctor__btn" onClick={onUndo}>
          {offer.text}
        </button>
      )}
      {phase !== "fixing" && !running && (
        <button type="button" className="doctor__btn" aria-disabled={cliRunning ? "true" : undefined} onClick={cliRunning ? undefined : onRunCliDoctors}>
          {cliRunning ? "Running CLI doctors…" : "Run CLI doctors"}
        </button>
      )}
      {phase !== "fixing" && !running && (
        <button type="button" className="doctor__btn" aria-disabled={measuring ? "true" : undefined} onClick={measuring ? undefined : onMeasure}>
          {measuring ? "Measuring MCP servers…" : "Measure MCP servers"}
        </button>
      )}
      {phase !== "fixing" && (
        <button type="button" className="doctor__btn" aria-disabled={running ? "true" : undefined} onClick={running ? undefined : onRunAgain}>
          Run again
        </button>
      )}
    </>
  );

  return (
    <div className="doctor">
      <Page title="Doctor" subtitle={`Checked ${checked}`} actions={actions}>
        <div className="doctor__body" aria-busy={busy ? "true" : undefined}>
          {phase === "running" && showProgress(elapsedMs) && <p className="doctor__progress">Checking Claude Code, Codex, Antigravity, Qwen Code and Copilot CLI…</p>}
          {phase === "failed" && <p className="doctor__failed">The doctor could not run: {failure}</p>}
          {keepError && <p className="doctor__failed">{keepError}</p>}
          {/* The status line takes the focus when a check ends and the focused row is gone (`data-doctor-status`); Tab never stops on it. */}
          {clear && (
            <div className="doctor__status" tabIndex={-1} data-doctor-status="">
              <EmptyState title={clearCopy.title} body={clearCopy.body} />
            </div>
          )}
          {listed && !clear && (
            <p className="doctor__summary" tabIndex={-1} data-doctor-status="">
              {c.issues} {plural(c.issues, "issue", "issues")}
              {phase === "fixed" ? (fixedCount >= c.issues ? ` · all fixed` : ` · ${fixedCount} fixed · ${c.issues - fixedCount} ${c.issues - fixedCount === 1 ? "remains" : "remain"}`) : c.fixable > 0 ? ` · ${c.fixable} can be fixed` : ""}
              {phase !== "fixed" && c.offered === 0 && c.issues > 0 ? ` · Nothing to fix` : ""}
            </p>
          )}
          {listed && <p className="doctor__cli">{cliLine(report?.cli_checked_at_ms, nowMs)}</p>}
          {listed && <p className="doctor__cli">{measureLine(report?.measured_at_ms, nowMs)}</p>}
          {offer?.kind === "stale" && (
            <p className="doctor__stale">
              {offer.text.replace(" Show differences.", "")}{" "}
              <button type="button" className="doctor__link" onClick={onShowDifferences}>
                Show differences
              </button>
            </p>
          )}
          {listed &&
            groups(report).map((g) => (
              <section key={g.group} className="doctor__group" aria-labelledby={`${uid}-${g.group}`}>
                <h2 id={`${uid}-${g.group}`} className="doctor__group-title">
                  {g.heading} <span className="doctor__group-count">{g.items.length}</span>
                </h2>
                <ul className="doctor__list">
                  {g.items.map((i) => (
                    <DoctorRow key={i.id} item={i} fixed={fixedIds.has(i.id)} checked={selected.has(i.id)} disabled={phase !== "ready"} fixing={readOnly} keeping={keeping === i.id} onToggle={onToggle} onOpenAgents={onOpenAgents} onOpenFile={onOpenFile} onKeep={onKeep} />
                  ))}
                </ul>
              </section>
            ))}
        </div>
        {phase === "fixed" && undo && <UndoToast undo={undo} nowMs={nowMs} onUndo={onUndo} onRestart={onRestart ?? (() => {})} />}
      </Page>
    </div>
  );
}

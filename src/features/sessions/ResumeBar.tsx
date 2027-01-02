import { useCallback, useEffect, useId, useRef, useState } from "react";
import { focusOnChange, focusOnShow, focusOnUnblock, type FocusRun } from "../terminal/terminalFocus";
import { shellTerminalFocused } from "./shellPanelFocus";
import { focusedPage } from "../browser/pageStore";
import { BYPASS_ACK_TEXT } from "../../lib/adminCopy";
import type { ResumeStart } from "../../generated/ResumeStart";
import type { ResumePlanAnswer } from "../../lib/api/sessions";
import { resumeLabel } from "../sidebar/sessionMenu";
import type { RowModel } from "../sidebar/types";
import { inSentence } from "./phraseCase";
import { agentLabel } from "./sessionActions";
import { ENDED_PHRASE } from "./toRow";
import "./ResumeBar.css";
import "./CloseBar.css";
import { restartAllowed } from "./RestartBar";

/** What the bar says about the tab: an Ended one has no process at all, an Exited one finished with a code. */
export const resumeBarStatus = (row: RowModel): string => (row.phrase === ENDED_PHRASE ? "Ended last time. Nothing is running." : `${inSentence(row.phrase)}.`);

/** What the bar needs to know to take the keyboard the way the session's terminal would: its focus props, whether it is drawn, and the "back to the terminal" token. */
export type ResumeKeyboard = { selected: boolean; blocked: boolean; visible: boolean; token: number };

/** The bar's button takes the keyboard under the terminal's own conditions, and only when the window is drawn. */
export function resumeTakesKeyboard(k: { selected: boolean; blocked: boolean; visible: boolean } | undefined): boolean {
  return k !== undefined && k.visible && focusOnChange({ selected: k.selected, blocked: k.blocked });
}

/**
 * Whether the keyboard is on this button of the tab's bar. A browser page that has the keys is a webview of its own:
 * `document.activeElement` goes on naming the button (S12 finding 8), and nothing reads it there (#556).
 */
export function barButtonHasKeys(button: "data-resume" | "data-check-again", tabId: string): boolean {
  return focusedPage() === null && document.activeElement?.getAttribute(button) === tabId;
}

/** What Resume will do, as the core's plan says it. */
function PlanLine({ start, directory }: { start: ResumeStart; directory?: string }) {
  return (
    <>
      {start.kind === "shell" && `Resume starts ${start.profile}`}
      {start.kind === "harness" && (
        <>
          Resume starts {agentLabel(start.harness)} with <code className="resume-bar__code">{start.command}</code>
        </>
      )}
      {directory !== undefined && (
        <>
          {" in "}
          <span className="resume-bar__folder">{directory}</span>
        </>
      )}
    </>
  );
}

/**
 * The strip an Ended or Exited tab shows (under the old terminal for an Exited one): what happened, the core's plan for
 * Resume (its note first), and the one button. Where the core has no plan it shows the core's sentence and offers "Check
 * again". It is not a live region: the result of pressing Resume goes through
 * the window's announcer. A refused Resume leaves the button where it is, so the keys stay on it; with nothing to send, or
 * with `disabledReason`, the button is aria-disabled (still focusable, so the reason can be read) and does nothing.
 */
export function ResumeBar({
  row,
  answer,
  refusal,
  disabledReason,
  needsAck = false,
  keyboard,
  onResume,
  onCheckAgain,
}: {
  row: RowModel;
  answer: ResumePlanAnswer | undefined;
  refusal?: string;
  disabledReason?: string;
  needsAck?: boolean;
  keyboard?: ResumeKeyboard;
  onResume: (acknowledged: boolean) => void;
  onCheckAgain: () => void;
}) {
  const id = useId();
  const [ticked, setTicked] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  // Set by "Check again" until its answer is in.
  const checking = useRef(false);
  // Set where "Check again" goes while it holds the keys: the bar asks again by itself too (#548). Read as the button is
  // detached, while it is still the focused element.
  const dropped = useRef(false);
  const checkButton = useCallback((node: HTMLButtonElement | null) => {
    if (!node) return;
    return () => {
      dropped.current = document.activeElement === node;
    };
  }, []);
  // Read at effect time, as the terminal reads its own block.
  const blockedRef = useRef(keyboard?.blocked ?? false);
  blockedRef.current = keyboard?.blocked ?? false;
  // Going to an ended session (a number key, a click) leaves no terminal to take the keyboard: the button takes it, as a terminal would.
  const lastRun = useRef<FocusRun | null>(null);
  useEffect(() => {
    const before = lastRun.current;
    const run = keyboard ? { visible: keyboard.visible, asks: [keyboard.selected, keyboard.token] } : null;
    lastRun.current = run;
    // Only drawn again, it leaves the keys in the Sidebar Shell: an Enter meant for the shell would resume the tab (#843).
    if (run && focusOnShow(before, run, shellTerminalFocused(document)) && resumeTakesKeyboard(keyboard && { ...keyboard, blocked: blockedRef.current })) button.current?.focus();
  }, [keyboard?.selected, keyboard?.visible, keyboard?.token]);
  // A block that lifts doesn't run the effect above: the button takes the keyboard only when the overlay left it on nothing.
  const wasBlocked = useRef(keyboard?.blocked ?? false);
  useEffect(() => {
    const lifted = wasBlocked.current && !blockedRef.current;
    wasBlocked.current = blockedRef.current;
    if (!lifted || !keyboard?.visible) return;
    const active = document.activeElement;
    if (focusOnUnblock({ selected: keyboard.selected, onNothing: active === null || active === document.body })) button.current?.focus();
  }, [keyboard?.blocked]);
  // "Check again" goes with the sentence it was under: Resume takes the keys, and is read with its new plan.
  useEffect(() => {
    const active = document.activeElement;
    // Guard: an answer can come seconds after the press, so it takes the keys only from "Check again" as it goes or from
    // nothing, never from where the person has moved on to, a browser page included (#669).
    const keysWaiting = focusedPage() === null && (dropped.current || (checking.current && (active === null || active === document.body)));
    if (keysWaiting && answer?.ok) button.current?.focus();
    checking.current = false;
    dropped.current = false;
  }, [answer]);
  const noteId = `${id}-note`;
  const planId = `${id}-plan`;
  const refusalId = `${id}-refusal`;
  const reasonId = `${id}-reason`;
  const ackId = `${id}-ack`;
  const plan = answer?.ok ? answer.plan : undefined;
  // Why there is nothing to run: the profile's own reason, else the core's.
  const reason = disabledReason ?? (answer?.ok === false ? answer.reason : undefined);
  const said = refusal !== undefined && refusal !== reason ? refusal : undefined;
  const allowed = !reason && plan !== undefined && restartAllowed(needsAck, ticked);
  const describedBy = [plan?.note !== undefined && noteId, !reason && planId, said !== undefined && refusalId, reason !== undefined && reasonId].filter(Boolean).join(" ");
  return (
    <div className="resume-bar">
      <div className="resume-bar__text">
        <p className="resume-bar__status">{resumeBarStatus(row)}</p>
        {plan?.note !== undefined && (
          <p className="resume-bar__note" id={noteId} dir="auto">
            {plan.note}
          </p>
        )}
        {!reason && (
          <p className="resume-bar__command" id={planId} dir="auto">
            {plan ? <PlanLine start={plan.start} directory={plan.directory} /> : "Checking what Resume will run."}
          </p>
        )}
        {said !== undefined && (
          <p className="resume-bar__reason" id={refusalId} dir="auto">
            {said}
          </p>
        )}
        {reason !== undefined && (
          <p className="resume-bar__reason" id={reasonId} dir="auto">
            {reason}
          </p>
        )}
        {needsAck && (
          <label className="close-bar__ack" htmlFor={ackId}>
            <input id={ackId} type="checkbox" checked={ticked} onChange={(e) => setTicked(e.target.checked)} />
            <span>{BYPASS_ACK_TEXT}</span>
          </label>
        )}
      </div>
      <div className="resume-bar__actions">
        <button
          type="button"
          className="resume-bar__btn"
          data-primary
          data-resume={row.id}
          ref={button}
          aria-describedby={describedBy}
          aria-disabled={allowed ? undefined : true}
          onClick={() => {
            if (allowed) onResume(ticked);
          }}
        >
          {resumeLabel(row.elevated) ?? "Resume"}
        </button>
        {answer?.ok === false && !disabledReason && (
          <button
            type="button"
            className="resume-bar__btn"
            ref={checkButton}
            data-check-again={row.id}
            onClick={() => {
              checking.current = true;
              onCheckAgain();
            }}
          >
            Check again
          </button>
        )}
      </div>
    </div>
  );
}

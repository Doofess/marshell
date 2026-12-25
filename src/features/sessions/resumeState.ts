import type { Profile } from "../../generated/Profile";
import type { ResumePlan } from "../../generated/ResumePlan";
import type { SessionInfo } from "../../generated/SessionInfo";
import type { RowModel } from "../sidebar/types";
import { isRecognised } from "./recognised";

/**
 * Whether the tab counts as running for "End the session first.": its process runs and, on an agent row, the agent has not ended.
 * Mirrors the core's `SessionInfo::running`. An agent whose hooks reported SessionEnd counts as ended while its shell lives on.
 */
export const sessionRunning = (info: SessionInfo): boolean => info.state.kind === "running" && !(info.agent !== null && info.live?.state === "ended");

/** A tab that stopped. One whose shell still runs is `offersLiveResume`'s. */
export const offersResume = (row: RowModel, info: SessionInfo | undefined): boolean => row.status === "ended" && info?.state.kind !== "running";

/**
 * Whether the tab's launched harness has returned to its shell while the shell stays: the core clears `harness` there, and
 * Resume types the command into that shell or restarts the tab, as its plan says. A recognised harness gets no resume offer.
 */
export const offersLiveResume = (info: SessionInfo | undefined): boolean =>
  info !== undefined && info.state.kind === "running" && info.agent != null && info.harness == null && !isRecognised(info.agent);

/**
 * The row a tab's Resume bar is drawn from, if it has one: the `held` one while Resume is out, else a stopped tab's row, or
 * the row of a `live` one whose harness exited.
 */
export function resumeBarFor(row: RowModel, info: SessionInfo | undefined, held: RowModel | undefined): { bar: RowModel; live: boolean } | undefined {
  if (held) return { bar: held, live: false };
  const live = offersLiveResume(info);
  return live || offersResume(row, info) ? { bar: row, live } : undefined;
}

/**
 * Whether the tab's Resume bar is on screen, as one value the bar's effect can watch: MainWindow draws its terminal
 * (`shown`), the tab is the window's selected one (`focusedId`) and nothing hides the terminals. It takes all three:
 * under a covering pane `shown` and `terminalsHidden` can change a render apart, and closing the front tab draws the
 * first one (`shown`) a render before the selection says so.
 */
export function resumeBarOnScreen(facts: { shown: boolean; tabId: string; focusedId: string | undefined; terminalsHidden: boolean }): boolean {
  return facts.shown && facts.tabId === facts.focusedId && !facts.terminalsHidden;
}

/** The harness `plan` starts or types, or none for a shell. */
export const planHarness = (plan: ResumePlan): string | null => (plan.start.kind === "shell" ? null : plan.start.harness);

/**
 * What the click on `plan` does: a stopped tab starts again; a live one has its line typed, or restarts (the core's plan says
 * which). A live tab has no shell plan, so there is nothing to do with one.
 */
export function resumeStepOf(info: SessionInfo, plan: ResumePlan): "resume" | "type" | "restart" | undefined {
  if (info.state.kind !== "running") return "resume";
  if (plan.start.kind === "types") return "type";
  return plan.start.kind === "harness" ? "restart" : undefined;
}

/**
 * Restarting an agent that is not running in its tab would replace the shell the person is still using: one whose agent ended
 * (`ended`), one launched as an agent whose harness has gone while its shell stays (the core clears `harness`), and one another
 * harness took over (its mode is not the launched one's). A tab that is not running has no shell to replace.
 */
export const offersModeChange = (row: RowModel, info: SessionInfo | undefined): boolean => {
  if (info?.state.kind !== "running") return true;
  const launchedRuns = info.agent === null || (info.harness != null && info.harness === info.agent);
  return row.status !== "ended" && launchedRuns;
};

/**
 * Why Resume is off before the core is even asked, or undefined. The profile list can be empty because the fetch failed
 * (useSessions falls back to an empty list), and "no profiles" must not read as "this one was removed": an empty list is unknown,
 * and the core's own refusal answers instead.
 */
export function resumeDisabledReason(profileId: string, profiles: Pick<Profile, "id">[]): string | undefined {
  if (profiles.length === 0 || profiles.some((p) => p.id === profileId)) return undefined;
  return "Its shell profile was removed.";
}

/** The core's id for a session started outside any saved shell profile; it never has a profile to lose. */
export const CUSTOM_PROFILE = "custom";

/** Why Resume is off for this session before the core is asked, or undefined: the Resume bar disables it on this, and the row menu leaves it out. */
export const resumeBlockedReason = (profileId: string, profiles: Pick<Profile, "id">[]): string | undefined =>(profileId === CUSTOM_PROFILE ? undefined : resumeDisabledReason(profileId, profiles));

/** Where Resume's request stands: out, answered ok, or refused (a 409, or a request that failed). */
export type ResumeResponse = "pending" | "ok" | "refused";

/** The state of a row as far as Resume cares: an Ended or Exited tab is its phrase ("Exited with code 3"); anything else is live. */
export const resumeStateOf = (row: RowModel): string => (row.status === "ended" ? row.phrase : "live");

/**
 * Whether the tab still shows the row it had when Resume was pressed (the strip, and no new terminal) instead of the live row.
 * - While the request is out: yes. The core says Running before the session exists.
 * - Refused: no, at once.
 * - Answered ok: only until a session snapshot shows the tab's state moved off the one it was pressed in. The answer can come
 *   before the Running frame, and a second press in that gap must find the strip still held.
 */
export function holdsResume(pressed: string, live: string, response: ResumeResponse): boolean {
  if (response === "refused") return false;
  if (response === "pending") return true;
  return live === pressed;
}

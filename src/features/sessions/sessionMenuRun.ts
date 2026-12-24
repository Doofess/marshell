import type { Profile } from "../../generated/Profile";
import type { SessionInfo } from "../../generated/SessionInfo";
import type { SessionMenuFacts } from "../sidebar/sessionMenu";
import type { RowModel } from "../sidebar/types";
import { MODES } from "../modes/sessionModes";
import type { Mode } from "../sidebar/types";
import type { Endpoint } from "../../generated/Endpoint";
import { sessions } from "../../lib/api/sessions";
import { ENDED_FIRST, copyResumeCommand, openInSystemTerminal } from "./resumeActions";
import { isRecognised } from "./recognised";
import { offersLiveResume, offersModeChange, resumeBlockedReason } from "./resumeState";
import { canMarkUnread, isUnread } from "./unread";

/**
 * Whether Peek can read a session's screen: the window has an endpoint and the session has a pty. An ended tab (restored from disk,
 * never started) has none, so the core's peek route answers 404 for it. Both the row menu's Peek item and Space on a row follow this.
 */
export const canPeek = (info: SessionInfo | undefined, hasEndpoint: boolean): boolean => hasEndpoint && info !== undefined && info.state.kind !== "ended";

/** What the window knows about a session, as the row menu's item list needs it. */
export function menuFacts(
  id: string,
  ctx: {
    infos: SessionInfo[];
    profiles: Profile[];
    rows: RowModel[];
    /** The modes the session's agent can switch to; absent means the five. */
    offered?: (agent: string) => readonly Mode[];
    /** The window can read a session's screen (it has an endpoint). Left out, Peek is not offered: it would open to nothing. */
    peekable?: boolean;
  },
): SessionMenuFacts {
  const info = ctx.infos.find((i) => i.tab_id === id);
  const row = ctx.rows.find((r) => r.id === id);
  const offered = info?.agent && ctx.offered ? ctx.offered(info.agent) : MODES;
  // Mode ▸ only when there is a mode to move to: an agent mapping one mode, or none, has nothing to offer.
  const otherMode = offered.some((m) => m !== info?.mode);
  return {
    // A recognised harness has no resume command and no modes (can_continue is false for it), so its row offers neither.
    agent: info?.agent != null && !isRecognised(info.agent),
    modeChangeable: otherMode && (row === undefined || offersModeChange(row, info)),
    // Not where the Resume bar would be disabled (its profile was removed): an item that can't apply is left out, never offered to fail.
    resumable: info !== undefined && (info.state.kind !== "running" || offersLiveResume(info)) && resumeBlockedReason(info.profile_id, ctx.profiles) === undefined,
    task: row?.task === true,
    setupOutput: row?.setupNote?.tabId !== undefined,
    muted: info?.muted === true,
    bookmarkable: info?.agent === "claude",
    pausable: info !== undefined && info.state.kind === "running" && !info.paused && info.elevated !== true,
    pauseUnavailable: info !== undefined && info.state.kind === "running" && !info.paused && info.elevated === true,
    elevated: info?.elevated === true,
    paused: info !== undefined && info.state.kind === "running" && info.paused,
    unread: isUnread(info),
    markableUnread: canMarkUnread(info, row),
    peekable: canPeek(info, ctx.peekable === true),
  };
}

/**
 * The row menu's "Copy resume command" and "Open in system terminal". Opening a running session is refused here, without asking the
 * core, so two CLIs never write the same conversation (decision 6): the toast says "End the session first."
 */
export async function runResumeItem(
  itemId: "copy-resume" | "open-outside",
  session: { tabId: string; running: boolean },
  deps: { endpoint: Endpoint; announce: (text: string) => void; write: (text: string) => Promise<void>; api?: Pick<typeof sessions, "resumeCommand" | "openOutside"> },
): Promise<void> {
  const api = deps.api ?? sessions;
  if (itemId === "copy-resume") return copyResumeCommand(() => api.resumeCommand(deps.endpoint, session.tabId), deps.write, deps.announce);
  if (session.running) return deps.announce(ENDED_FIRST);
  return openInSystemTerminal(() => api.openOutside(deps.endpoint, session.tabId), deps.announce);
}

/**
 * Where focus goes once a menu item has run (the focused item unmounted, so it would fall to the page). Rename and Review changes
 * are null: the rename box and the sheet take it themselves, and so does the close bar, which `confirms`.
 */
export function focusAfterMenu(itemId: string, confirms: boolean): "row" | "terminal" | null {
  switch (itemId) {
    case "resume":
    case "bookmark":
    case "copy-resume":
    case "open-outside":
    case "mute":
    case "unmute":
    case "mark-read":
    case "mark-unread":
      return "row";
    case "continue":
      return "terminal";
    case "close":
      return confirms ? null : "terminal";
    default:
      return null;
  }
}

/** The mode a menu item or palette command names ("mode-plan"), or null for anything else (including "mode", which opens the menu). */
export const modeOfItem = (id: string): Mode | null => MODES.find((m) => id === `mode-${m}`) ?? null;

import type { Os } from "../../lib/keymap";
import { terminalLabel } from "../sidebar/labels";

export type { Os };

/** The things the plan says may ask for the user's eyes. A stuck session and a finished subagent never do. */
export type NotifyKind = "needs-permission" | "needs-question" | "done" | "error" | "stuck" | "subagent-done";

export type NotifyEvent = {
  kind: NotifyKind;
  name: string;
  project?: string;
  /** The folder that tells this terminal from another of the same project and name; the core's `Who::among` decides. */
  folder?: string;
  detail?: string;
  /** The row's words for a wait, which the reminder names. */
  phrase?: string;
  risky?: boolean;
  windowFocused?: boolean;
  backgroundMs?: number;
  resetsAt?: string;
  waitedMs?: number;
};

/**
 * What an OS banner says and promises. StackADE plays its own sound, so every banner is silent; none ever raises the
 * window; a click only focuses the session; and actions are only what the OS can really offer.
 */
export type Banner = {
  title: string;
  body: string;
  meta: string;
  actions: string[];
  silent: true;
  raisesWindow: false;
  activation: "focus-session";
};

/**
 * A command is shown in a banner (and can be allowed from it) only when the whole of it fits on one line. How much fits is
 * the system's: a macOS banner is narrower than a Windows toast or a Linux notification.
 */
export const BANNER_COMMAND_MAX: Record<Os, number> = { windows: 160, mac: 120, linux: 160 };
export const fitsOneLine = (cmd: string | undefined, os: Os): cmd is string => cmd !== undefined && cmd.length > 0 && cmd.length <= BANNER_COMMAND_MAX[os] && !/[\r\n]/.test(cmd);

/** "Done" banners are only for sessions that have been in the background for more than 30 seconds. */
export const DONE_MIN_BACKGROUND_MS = 30_000;
/** Requests that arrive within this window fold into one banner. */
export const BATCH_WINDOW_MS = 3_000;

const base = (e: NotifyEvent) => ({
  silent: true as const,
  raisesWindow: false as const,
  activation: "focus-session" as const,
  meta: terminalLabel(e),
});

export function bannerFor(e: NotifyEvent, os: Os): Banner | null {
  if (e.windowFocused) return null;
  switch (e.kind) {
    case "stuck":
    case "subagent-done":
      return null;
    case "done":
      return (e.backgroundMs ?? 0) > DONE_MIN_BACKGROUND_MS ? { ...base(e), title: `${e.name} is done`, body: e.detail ?? "Done", actions: ["Open"] } : null;
    case "error":
      return { ...base(e), title: `${e.name} stopped`, body: `Stopped: ${e.detail ?? "an error"}.${e.resetsAt ? ` Resets at ${e.resetsAt}.` : ""}`, actions: ["Open"] };
    case "needs-question":
      return { ...base(e), title: `${e.name} needs you`, body: "Has a question", actions: ["Open"] };
    case "needs-permission":
      // A risky request never shows its command in a banner: the user has to look at it in the window.
      if (e.risky) return { ...base(e), title: `${e.name} needs you`, body: "Needs a careful look.", actions: ["Review"] };
      // Allow and Deny need the OS to offer actions, and a command that is cut short or hidden must never be allowed
      // from a banner: those only open the session, where the whole command can be read.
      if (!fitsOneLine(e.detail, os)) return { ...base(e), title: `${e.name} needs you`, body: "Wants to run a command.", actions: ["Open"] };
      return { ...base(e), title: `${e.name} needs you`, body: `Wants to run \`${e.detail}\``, actions: os === "linux" ? ["Open"] : ["Allow", "Deny"] };
  }
}

const list = (names: string[]) => (names.length <= 1 ? names.join("") : `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`);

/**
 * Several requests within BATCH_WINDOW_MS become one banner, and any risky one in it makes the only action Review. The body
 * names each terminal by project and name, as every other place does ("my-app · api-server"); a batch of only finished or only
 * stopped terminals says so, and any other mix needs you.
 */
export function batchBanner(events: NotifyEvent[], os: Os): Banner | null {
  const live = events.filter((e) => bannerFor(e, os));
  if (live.length === 0) return null;
  if (live.length === 1) return bannerFor(live[0]!, os);
  const risky = live.some((e) => e.risky);
  const k = live.length;
  const title = live.every((e) => e.kind === "done") ? `${k} terminals are done` : live.every((e) => e.kind === "error") ? `${k} terminals stopped` : `${k} terminals need you`;
  return { ...base(live[0]!), meta: `${k} terminals`, title, body: list(live.map(terminalLabel)), actions: risky ? ["Review"] : ["Open StackADE"] };
}

/** What the reminder says each of the row's phrases waits for: the core's table (crates/core/src/notify/copy.rs), the one told for real. */
const WAITS_FOR = new Map([
  ["Wants to Run Bash", "to run a command"],
  ["Wants to Run PowerShell", "to run a command"],
  ["Wants to Run Command", "to run a command"],
  ["Wants to Run Subagent", "to run a subagent"],
  ["Wants to Edit File", "to edit a file"],
  ["Wants to Read File", "to read a file"],
  ["Wants to Search Files", "to search files"],
  ["Wants to Search the Web", "to search the web"],
  ["Wants to Fetch Web Page", "to fetch a web page"],
  ["Wants to Use a Tool", "to use a tool"],
  ["Needs Permission", "for permission"],
  ["Has a Plan to Approve", "for you to approve its plan"],
  ["Has a Plan to Start", "for you to start its plan"],
  ["Asks to Trust This Folder", "for you to trust this folder"],
  ["Hooks Need Review", "for you to review its hooks"],
  ["Needs Sign-In", "for you to sign in"],
]);
const SERVER_MAX = 160;

/** An MCP server's configured name, cut to its first line and to length, and never recased. */
function fit(text: string): string {
  const line = text.split(/[\r\n]/)[0]!;
  const chars = Array.from(line);
  if (line === text && chars.length <= SERVER_MAX) return line;
  return `${chars.slice(0, SERVER_MAX - 1).join("")}…`;
}

/** The end of the reminder's sentence. A question, and any words that aren't StackADE's own, wait for an answer. */
function waitsFor(phrase: string): string {
  const known = WAITS_FOR.get(phrase);
  if (known !== undefined) return known;
  return phrase.startsWith("Wants to Use ") ? `to use ${fit(phrase.slice("Wants to Use ".length))}` : "for an answer";
}

/** The one escalation, after a wait: how many minutes the session has been waiting. */
export function escalationBanner(e: NotifyEvent, os: Os): Banner {
  const min = Math.max(1, Math.round((e.waitedMs ?? 60_000) / 60_000));
  const what = waitsFor(e.phrase ?? "");
  const first = bannerFor({ ...e, windowFocused: false }, os) ?? { ...base(e), title: `${e.name} needs you`, actions: ["Open"], body: "" };
  // The body no longer shows the command, so the only things to offer are the ones that never decide it.
  return { ...first, body: `${e.name} has waited ${min} min ${what}`, actions: e.risky ? ["Review"] : ["Open"] };
}

/** Banners are OS UI and sound: the window announces nothing extra for them. */
export function bannerAnnouncement(): null {
  return null;
}

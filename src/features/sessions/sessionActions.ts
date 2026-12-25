import { ANNOUNCE_INTERVAL_MS } from "../../components/a11y/announce-policy";
import { AGENT_NAMES, isAgentId } from "../../components/AgentMark/agents";
import { invoke } from "@tauri-apps/api/core";
import type { CommandState } from "../../generated/CommandState";
import type { Endpoint } from "../../generated/Endpoint";
import type { Profile } from "../../generated/Profile";
import type { ResumePlan } from "../../generated/ResumePlan";
import type { SessionInfo } from "../../generated/SessionInfo";
import { ApiError } from "../../lib/api/client";
import { type Invoke, recheckElevated, reopenSession, restartSession, resumeSession, typeResume } from "../../lib/api/elevated";
import { type ResumePlanAnswer, sessions } from "../../lib/api/sessions";
import { offersLiveResume, planHarness, resumeBlockedReason, resumeStepOf } from "./resumeState";
import type { SessionShortcut } from "../../lib/appShortcuts";
import { BYPASS_ACK_TEXT, PAUSE_UNAVAILABLE } from "../../lib/adminCopy";
import type { Detection } from "../onboarding/types";
import { effectiveMode } from "../modes/sessionModes";
import { currentDirOf } from "../pane/place";
import { moveWithinGroup } from "../sidebar/grouping";
import { moveBy } from "../sidebar/reorder";
import type { RowModel } from "../sidebar/types";
import type { SayInTurn } from "../window/announce";
import { modeLabel } from "../window/SessionHeader";
import type { Mode } from "../sidebar/types";
import { recognisedEntry } from "./recognised";
import { fetchSessionCommand, resumeCommand } from "./resumeCommand";
import { terminalLabel } from "../sidebar/labels";
import { lastSegment } from "./toRow";
import type { TypedMark } from "./useSessions";

export { BYPASS_ACK_TEXT, PAUSE_UNAVAILABLE };

/**
 * Whether putting this session's agent in `mode` needs the administrator confirmation: it runs as administrator and the mode it
 * would really have is Bypass (`skipsAll`: the CLI's own settings skip every prompt, whatever was picked).
 */
export function needsBypassAck(info: SessionInfo, mode: Mode, skipsAll = false): boolean {
  return info.elevated === true && info.agent !== null && effectiveMode(mode, skipsAll) === "bypass";
}

/** How long the "Closed <name>." toast stays, in milliseconds. */
export const TOAST_MS = 10_000;

/**
 * A tab running a harness may be mid-task, so closing it asks first. What runs now decides (`SessionInfo.harness`), not what the
 * tab was launched as: a shell that started a harness asks, a recognised one too, and a launched tab whose harness has gone and
 * a shell stays closes at once, as does any tab that has exited.
 */
export const needsCloseConfirm = (info: SessionInfo): boolean => info.harness != null && info.state.kind === "running";

/** The names the close bar uses for the supported harnesses; the sidebar's own mark names ("OpenAI Codex") are longer than they are known by. */
const CLOSE_BAR_NAMES: Record<string, string> = { claude: "Claude Code", codex: "Codex", antigravity: "Antigravity" };

/** An agent's name in a sentence ("Claude Code"): the only thing about the agent the sheets use. A recognised harness is named as the core's table names it ("Grok Build"); an unknown agent by its id. */
export function agentLabel(agent: string): string {
  return CLOSE_BAR_NAMES[agent] ?? recognisedEntry(agent)?.cli ?? (isAgentId(agent) ? AGENT_NAMES[agent] : agent);
}

/**
 * A close question with nothing left to ask: its tab is gone or is not the one in focus, or the harness it names has left a shell
 * that still runs. A tab whose process has ended keeps its harness, and its question.
 */
export function closeBarStale(s: { id: string; focusedId: string | undefined; infos: SessionInfo[] }): boolean {
  const info = s.infos.find((i) => i.tab_id === s.id);
  return info === undefined || s.id !== s.focusedId || (info.state.kind === "running" && info.harness == null);
}

/** "Claude Code may be mid-task in my-app." The harness is the one running now, and the folder is the last one of the tab's current directory. */
export function closeBarText(info: SessionInfo): string {
  return `${agentLabel(info.harness ?? "")} may be mid-task in ${lastSegment(currentDirOf(info))}.`;
}

/** A terminal named in a bar as its row names it: the last folder of its current directory, then its name. */
const terminalName = (info: SessionInfo) => terminalLabel({ project: lastSegment(currentDirOf(info)), name: info.name });

/** "Restart billing · claude in Bypass? It ends and runs claude --continue --permission-mode bypassPermissions." The command is what the core runs. */
export function restartBarText(info: SessionInfo, mode: Mode, working: boolean, skipsAll = false, command?: string): string {
  const text = `Restart ${terminalName(info)} in ${modeLabel(effectiveMode(mode, skipsAll))}? It ends and runs ${command ?? resumeCommand(info.agent, info.profile_id, mode)}.`;
  return working ? `${text} ${agentLabel(info.agent ?? "")} may be mid-task.` : text;
}

/** The closed row and the CLI setting that makes an administrator Reopen need the Bypass acknowledgement. */
export function reopenBarText(info: SessionInfo | undefined, detection?: Detection, failed = false): string {
  if (!info) return "Reopen the closed terminal as administrator? Antigravity may skip every prompt, so this terminal may run in Bypass.";
  const question = `Reopen ${terminalName(info)} as administrator?`;
  return detection?.skipsAll && !failed
    ? `${question} Antigravity's own ${detection.skipsAll.setting} setting skips every prompt, so it runs in Bypass.`
    : `${question} Marshell couldn't read Antigravity's settings, so it may skip every prompt.`;
}

/**
 * Whether the restart bar has nothing left to ask: its session is gone, a close question is up, or the focus is on
 * another session. `showing` is a session being brought on screen for the bar; until it is focused, that is not a move away.
 */
export function restartBarStale(s: { id: string; closing: string | null; focusedId: string | undefined; ids: string[]; showing: string | null }): boolean {
  if (!s.ids.includes(s.id) || s.closing !== null) return true;
  return s.id !== s.focusedId && s.id !== s.showing;
}

/** "Pause billing · claude? It freezes the program and everything it started. Network connections can time out while it's paused." */
export function pauseBarText(info: SessionInfo): string {
  return `Pause ${terminalName(info)}? It freezes the program and everything it started. Network connections can time out while it's paused.`;
}

/** The typing bar's words: shown when keys are typed into a paused session, which sends none of them. */
export const PAUSED_TYPING_TEXT = "Paused. Continue to type.";

/**
 * Whether a Pause bar has nothing left to ask. The restart bar's rules (session gone, a close question up, focus elsewhere), and
 * the snapshot already agreeing: the confirm bar is moot once the session is paused, the typing bar once it is running again.
 */
export function pauseBarStale(s: { id: string; closing: string | null; focusedId: string | undefined; ids: string[]; showing: string | null; kind: "confirm" | "typing"; paused: boolean }): boolean {
  return restartBarStale(s) || (s.kind === "confirm" ? s.paused : !s.paused);
}


export type Toast = { id: number; text: string; /** Set when the toast offers Reopen for this closed tab. */ reopenId?: string };
export type ActionsState = {
  toast: Toast | null;
  /** A closed elevated row needs acknowledgement before its window-only Reopen can proceed. */
  reopening: { tabId: string | undefined } | null;
  /** The tab whose close bar is up. */
  closing: string | null;
  /** The tab whose restart bar is up, and the mode it would start in. */
  restarting: { id: string; mode: Mode; command?: string } | null;
  /** The tab whose restart command is loading, so Escape and a move away can cancel it before the bar opens. */
  restartLoading: string | null;
  /** The tab whose Pause bar is up: the first-time question, or the "Paused. Continue to type." bar. Never up with a close or restart question. */
  pauseBar: { id: string; kind: "confirm" | "typing" } | null;
  /** The tab whose name is being edited. */
  renaming: string | null;
  /** Bumped when focus should go back to the terminal. */
  focusToken: number;
  /**
   * The tabs with a resume request out. The core announces Running before the new session exists, so a terminal for such a tab
   * must not attach yet: the window holds it back until the response is in.
   */
  resuming: string[];
  /** Per tab, how many times a resume has come back ok. The window keys the tab's terminal on it, so a resumed tab gets a fresh attach. */
  resumed: Record<string, number>;
  /** What the core said Resume will run, for each tab whose Resume bar is up: the plan it shows and sends, or why there is none. */
  resumePlans: Record<string, ResumePlanAnswer>;
  /** The core's sentence for the last Resume it refused, for that tab's bar. */
  resumeRefusals: Record<string, string>;
};

type Api = Pick<typeof sessions, "close" | "reopen" | "rename" | "reorder" | "restart" | "resume" | "pause" | "cont"> & Partial<Pick<typeof sessions, "resumeCommand" | "resumePlan" | "recheckPlan">>;
type Context = {
  detections?: Detection[];
  detectionFailed?: ReadonlySet<string>;
  profiles?: Pick<Profile, "id" | "family">[];
  endpoint: Endpoint | null;
  infos: SessionInfo[];
  /** Recently closed rows, newest first. Missing metadata keeps Reopen conservative. */
  closed?: SessionInfo[];
  selectedId: string | undefined;
  /** True while History, a covering side pane or a full-window sheet hides the terminals: they stay mounted, bars and all. */
  terminalsHidden?: boolean;
  /** False in the rail and focus layouts, which have no row to edit. Left out means expanded. */
  sidebarExpanded?: boolean;
  /** The sidebar's rows while it is grouped by project (left out otherwise): moves follow their displayed order. */
  groupedRows?: RowModel[];
};
type Deps = {
  api: Api;
  context: () => Context;
  select: (tabId: string) => void;
  /** Brings a tab's terminal and Resume bar into view, uncovering them where selecting alone wouldn't. Left out means `select`. */
  reveal?: (tabId: string) => void;
  /** The last measured terminal size, which a resumed session starts at. Left out means the default. */
  size?: () => { cols: number; rows: number };
  /**
   * The settings writer's view of the first-Pause warning (left out means it was never shown and nothing is saved) and of
   * "Allow Marshell to Input", which the Resume bars follow (`followAllowInput`).
   */
  settings?: { readonly pauseWarned: boolean; markPauseWarned(): Promise<void>; readonly allowInput?: boolean | null; subscribe?(listener: () => void): () => void };
  /** Whether the keyboard is on the "Check again" of the tab's Resume bar now. Left out means it never is. */
  checkAgainHasKeys?: (tabId: string) => boolean;
  /** Whether the keyboard is on the Resume of the tab's bar now. Left out means it never is. */
  resumeHasKeys?: (tabId: string) => boolean;
  /** Whether a popup holds the keys now, so a move to a bar's Resume wouldn't stay. Left out means none does. */
  popupHoldsKeys?: () => boolean;
  /** Says a bar's sentence in its turn at the window's announcer: no toast. Left out means nothing is said. */
  say?: SayInTurn;
  /** Tauri's `invoke`, for starting an administrator session through the window (decision 10). Left out means the real one. */
  ask?: Invoke;
};

/**
 * How long after the core refused a live tab's plan its bar asks again, one gap per try, and then it stops until the next
 * prompt or "Check again". A prompt still running its programs is over within the first; the last ones are for a slow profile.
 */
export const RESUME_RETRY_MS: readonly number[] = [500, 1000, 2000, 4000, 8000];

/**
 * The core's words where a program its shell started still runs (`Refusal::Started`). The plan answer carries no kind,
 * only the sentence.
 */
export const PROGRAM_RUNS = "A program runs in the terminal.";

/**
 * How long a press on Resume is ignored after an ask nobody made has changed what it does: a press already on its way, at
 * the old button or at "Check again", must not type or restart something nobody has read. The same after a press that only
 * said the bar's sentence. Never under a second, nor under the announcer's interval and a small margin for the redraw.
 */
export const RESUME_HOLD_MS = Math.max(1000, ANNOUNCE_INTERVAL_MS + 100);

/**
 * How long an ask of a bar's own may be out and still hold the next prompt's ask back: a request has no timeout of its
 * own, so one that never ends would leave a numbered tab's bar unasked until it is made again (#557).
 */
export const RESUME_ASK_WAIT_MS = 10_000;

/**
 * How long the keys must stay on a bar's Resume before its note counts as read with it: a command may take them on within
 * a frame, to the panel it shows, before a word is said (#556).
 */
export const RESUME_KEYS_STAY_MS = 250;

/** What a tab's Resume bar has been told, to see when it must ask again. */
type Bar = {
  /** A press is ignored while set (`RESUME_HOLD_MS` from a change, or from a press that only said the sentence). */
  hold?: ReturnType<typeof setTimeout>;
  /** The shell's command state as the bar last saw it (`promptOf`), none before the first look. */
  seen?: string;
  /** Whether the tab was on screen then. */
  onScreen?: boolean;
  /**
   * For a tab the window draws no terminal for, `resumeTakesKeyboard`: the window gives Resume the keys as this turns
   * true. None for a tab with a terminal.
   */
  takesKeys?: boolean;
  /** A note's turn came under a popup that keeps the keys from Resume: it waits until the window can give them. */
  held?: boolean;
  /** The keys came to Resume, read with `sentence`: whether they stayed is asked when `timer` ends (`readIfKeysStay`). */
  stay?: { sentence: string | undefined; timer: ReturnType<typeof setTimeout> };
  /** An ask came due off screen: it is made when the tab comes back. */
  missed?: boolean;
  /** The retries made since the last ask that wasn't one, and the timer of the next. */
  tried: number;
  retry?: ReturnType<typeof setTimeout>;
  /** A new prompt's ask found a program running, and no answer has landed since: the bar doesn't show it yet. */
  waiting?: boolean;
  /**
   * The answer whose sentence counts as heard: a sentence of the plan on the bar that differs from it hasn't been
   * (`unheard`). It moves when a sentence is said, when there is nothing to hear, and where the keys reading it have stayed
   * on Resume. A recheck of a refused bar sets it to that refusal, heard or not, so the new plan's note is unheard. None
   * before the first answer.
   */
  told?: ResumePlanAnswer;
  /**
   * The person is owed word that a refusal of the core's is over: it has reached them, or it answered their press, and
   * nothing since has told them. A plan with no note then says so (`cleared`, #568). `told` can't say it, which counts
   * refusals nobody heard.
   */
  clearingOwed?: boolean;
  /** The core refused a click, and the reload that follows hasn't landed. */
  refused?: boolean;
  /** "Check again" is out. */
  checking?: boolean;
  /** An ask of the bar's own waits for "Check again", or for one still out (`numbered`): why it is made. */
  owed?: BarAsk;
  /** The bar's own ask now out, loads and "Check again" aside, and whether it was the owed one, whose answer lands. */
  ask?: { lands: boolean; at: number };
  /** The tab's shell numbers its prompts (#554), so they can come faster than the core answers. */
  numbered?: boolean;
  /** The handover of a rechecked plan's note, after the toast that comes before it. */
  due?: ReturnType<typeof setTimeout>;
};

/** A `told` whose sentence no bar says, so whatever one says next is news. */
const NOTHING_TOLD: ResumePlanAnswer = { ok: false, reason: "" };

/**
 * The toast of a press from a menu or the palette that ran nothing and put the tab's bar in sight (#555, #559), and,
 * with no toast, a bar's sentence where a refusal the person heard has cleared by itself (#568).
 */
const PRESS_RESUME = "Press Resume to run what the bar shows.";

/** Whether the tab is there and offers Resume: stopped, or back at its shell. */
const offersResume = (info: SessionInfo | undefined): info is SessionInfo => info !== undefined && (info.state.kind !== "running" || offersLiveResume(info));

/** The sentence a bar says of its tab: why there is no plan, or why Resume restarts it. */
const barSentence = (answer: ResumePlanAnswer | undefined): string | undefined => (answer?.ok === false ? answer.reason : answer?.plan.note);

/** Two answers the bar would draw alike. The core writes a plan's fields in one order. */
const sameAnswer = (a: ResumePlanAnswer | undefined, b: ResumePlanAnswer): boolean => JSON.stringify(a) === JSON.stringify(b);

/** Whether Resume starts or types the same thing, and in the same place, by both plans. */
const sameResume = (a: ResumePlan, b: ResumePlan): boolean => JSON.stringify([a.start, a.directory]) === JSON.stringify([b.start, b.directory]);

/**
 * Why a bar asks: it came up or what it depends on changed, its shell reached a prompt, a refused one came back on
 * screen, or a refusal that can clear is tried again. All but the first are the bar's own doing, unasked.
 */
type BarAsk = "load" | "prompt" | "return" | "retry";

/**
 * A command state as a bar compares it: the last exit is in it, so a command the window never saw run still shows. So is
 * the prompt's number, which an empty Enter or a Ctrl+C changes where the exit stays. Only a change of it means anything.
 */
const promptOf = (command: CommandState): string => (command.kind === "prompt" ? `prompt:${command.last_exit}:${command.number}` : command.kind);

/** The size a resumed session starts at until a terminal has been measured. */
const DEFAULT_SIZE = { cols: 120, rows: 30 };

const reason = (e: unknown): string => (e instanceof ApiError ? e.message : String(e));

const without = <T>(map: Record<string, T>, key: string): Record<string, T> => Object.fromEntries(Object.entries(map).filter(([k]) => k !== key));

/**
 * What the person does to the session list from the keyboard or the sidebar: close (with the busy-agent bar), reopen, rename,
 * reorder, go to a session. It sends the request and shows a toast on a refusal; the session list itself only changes with the
 * core's next snapshot, so nothing here is optimistic. Plain class so it can be tested without a DOM; LiveApp wraps it.
 */
export class SessionActions {
  private state: ActionsState = { toast: null, reopening: null, closing: null, restarting: null, restartLoading: null, pauseBar: null, renaming: null, focusToken: 0, resuming: [], resumed: {}, resumePlans: {}, resumeRefusals: {} };
  /** Per tab, the number of its latest plan request. */
  private planRequests = new Map<string, number>();
  /** The tabs whose Resume bar is up. */
  private bars = new Map<string, Bar>();
  /**
   * The tabs whose bar a press from a menu or the palette has just put in sight, running nothing (#559), until that bar's
   * next answer, which is what the press is told (`answerPress`), or until the tab leaves the screen.
   */
  private shownByPress = new Set<string>();
  /** The answers made up here for a request that failed: no refusal of the core's (#559 ruling 8). */
  private failed = new WeakSet<ResumePlanAnswer>();
  private listeners = new Set<() => void>();
  private timer: ReturnType<typeof setTimeout> | undefined;
  private toastId = 0;
  /** Tabs with a close request in flight. */
  private closingNow = new Set<string>();
  private restartRequest = 0;

  constructor(private deps: Deps) {}

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  getState = (): ActionsState => this.state;

  private set(patch: Partial<ActionsState>): void {
    if ((["closing", "reopening", "restarting", "pauseBar"] as const).some((key) => key in patch && patch[key] !== this.state[key])) {
      this.restartRequest++;
      patch = { restartLoading: null, ...patch };
    }
    this.state = { ...this.state, ...patch };
    this.listeners.forEach((l) => l());
  }

  private refocus(): number {
    return this.state.focusToken + 1;
  }

  /** Hands the focus back to the focused session's terminal (after a sheet that typed into it closes). */
  focusTerminal(): void {
    this.set({ focusToken: this.refocus() });
  }

  /** Shows a receipt as a toast (and the window's announcer says it): a merge or a removal that finished in the Review sheet. */
  notify(text: string): void {
    this.showToast(text);
  }

  /** The number of the last typing said (`sayTypings`). */
  private typingsSaid = 0;

  /**
   * Says each line Marshell typed since the last one said, oldest first, naming its tab. A toast rather than the window's
   * own announcement, which a showing toast ("Resumed") would cover.
   */
  sayTypings(typed: Record<string, TypedMark>): void {
    const fresh = Object.values(typed)
      .filter((m) => m.seq > this.typingsSaid)
      .sort((a, b) => a.seq - b.seq);
    for (const mark of fresh) {
      this.typingsSaid = mark.seq;
      const info = this.deps.context().infos.find((i) => i.tab_id === mark.tab_id);
      if (info) this.notify(`Marshell typed a command into ${terminalName(info)}.`);
    }
  }

  /** Stops the toast timer. Call when the window goes away. */
  dispose(): void {
    this.restartRequest++;
    if (this.state.restartLoading !== null) this.set({ restartLoading: null });
    clearTimeout(this.timer);
    for (const bar of this.bars.values()) {
      clearTimeout(bar.retry);
      clearTimeout(bar.hold);
      clearTimeout(bar.due);
      this.endStay(bar);
      // No ask goes out from a window that has gone.
      bar.owed = undefined;
    }
  }

  private showToast(text: string, reopenId?: string): void {
    clearTimeout(this.timer);
    this.set({ toast: { id: ++this.toastId, text, reopenId } });
    this.timer = setTimeout(() => this.dismissToast(), TOAST_MS);
  }

  dismissToast = (): void => {
    clearTimeout(this.timer);
    if (this.state.toast) this.set({ toast: null });
  };

  /** Runs the shortcut the app took from the terminal. The launcher is the window's own business. */
  handle(shortcut: SessionShortcut): void {
    switch (shortcut.kind) {
      case "close":
        void this.requestClose();
        break;
      case "reopen":
        void this.reopenLast();
        break;
      case "rename":
        this.startRename();
        break;
      case "goto": {
        if (this.deps.context().infos.some((i) => i.tab_id === shortcut.tab)) this.deps.select(shortcut.tab);
        break;
      }
      case "move": {
        const { infos, selectedId, groupedRows } = this.deps.context();
        // Grouped, the list the person sees is the groups one after another, and a move stays inside the session's project.
        const next = selectedId === undefined ? null : groupedRows ? moveWithinGroup(groupedRows, selectedId, shortcut.by) : moveBy(infos.map((i) => i.tab_id), selectedId, shortcut.by);
        if (next) this.reorder(next);
        break;
      }
      // The window opens these, and the terminal jumps between its own prompts. The panes belong to the window's view state.
      case "launcher":
      case "palette":
      case "prompt":
      case "nonePane":
      case "focusMode":
      case "sidebar":
      case "review":
      case "cheatsheet":
        break;
    }
  }

  /** Ctrl+Shift+W on the selected session (or the row menu's Close, on `tabId`): closes it, or puts the bar up when an agent may be mid-task. */
  async requestClose(tabId?: string): Promise<void> {
    const { infos, selectedId } = this.deps.context();
    const info = infos.find((i) => i.tab_id === (tabId ?? selectedId));
    // While the bar is up, the key does nothing: closing must stay a deliberate press on "Close now".
    if (!info || this.state.closing === info.tab_id || this.closingNow.has(info.tab_id)) return;
    if (this.state.reopening !== null) this.set({ reopening: null });
    if (needsCloseConfirm(info)) this.set({ closing: info.tab_id, pauseBar: null });
    else await this.close(info);
  }

  /**
   * "Close now" on the bar. The bar (and the button that had focus) goes away, so focus is handed back to the terminal whether
   * or not the close works; when it was the last session the launcher opens and takes the keys itself.
   */
  async confirmClose(): Promise<void> {
    const { infos } = this.deps.context();
    const info = infos.find((i) => i.tab_id === this.state.closing);
    this.set({ closing: null, focusToken: this.refocus() });
    if (info) await this.close(info);
  }

  /** Cancel or Escape on the bar: the session stays, and focus goes back to its terminal. */
  cancelClose(): void {
    if (this.state.closing !== null) this.set({ closing: null, focusToken: this.refocus() });
  }

  private async close(info: SessionInfo): Promise<void> {
    const { endpoint } = this.deps.context();
    // One close per tab at a time: a second press must not turn the first one's "Closed" receipt into "Couldn't close".
    if (!endpoint || this.closingNow.has(info.tab_id)) return;
    this.closingNow.add(info.tab_id);
    try {
      await this.deps.api.close(endpoint, info.tab_id);
      this.showToast(`Closed ${info.name}.`, info.tab_id);
    } catch {
      this.showToast(`Couldn't close ${info.name}.`);
    } finally {
      this.closingNow.delete(info.tab_id);
    }
  }

  /** Ctrl+Shift+Alt+T: the most recently closed session. */
  async reopenLast(): Promise<void> {
    await this.reopen(undefined);
  }

  /** The toast's Reopen: that very tab. */
  async reopenFromToast(): Promise<void> {
    const id = this.state.toast?.reopenId;
    if (id !== undefined) await this.reopen(id);
  }

  private async reopen(tabId: string | undefined): Promise<void> {
    const { endpoint, closed } = this.deps.context();
    if (!endpoint) return;
    const row = tabId === undefined ? closed?.[0] : closed?.find((info) => info.tab_id === tabId);
    let deferred = false;
    try {
      // No id means "the most recent": the core takes the absence of an id, not an empty one.
      await reopenSession(
        tabId,
        () => (tabId === undefined ? this.deps.api.reopen(endpoint) : this.deps.api.reopen(endpoint, tabId)),
        async (command, args) => {
          // The API's 409 identifies an elevated Reopen. Its closed row tells us whether Manual can really be Bypass;
          // without that metadata, keep asking while Antigravity may skip every prompt.
          if (command === "elevated_reopen" && (row ? needsBypassAck(row, "manual", this.sessionSkipsAll(row)) : this.antigravityMaySkipAll())) {
            deferred = true;
            this.set({ reopening: { tabId }, closing: null, restarting: null, pauseBar: null });
            throw new Error("Reopen needs the administrator Bypass confirmation.");
          }
          return (this.deps.ask ?? invoke)(command, args);
        },
      );
      this.dismissToast();
    } catch (e) {
      if (deferred) return;
      this.showToast(e instanceof ApiError && e.status === 404 ? "Nothing to reopen." : `Couldn't reopen the terminal: ${reason(e)}`);
    }
  }

  /** Cancel the closed row's administrator confirmation without sending its window command. */
  cancelReopen(): void {
    if (this.state.reopening !== null) this.set({ reopening: null, focusToken: this.refocus() });
  }

  /** Only a ticked confirmation can finish a deferred elevated Reopen. The API already refused this exact request. */
  async confirmReopen(acknowledged = false): Promise<void> {
    const pending = this.state.reopening;
    if (!pending || !acknowledged) return;
    this.set({ reopening: null, focusToken: this.refocus() });
    try {
      await (this.deps.ask ?? invoke)("elevated_reopen", { tabId: pending.tabId ?? null });
      this.dismissToast();
    } catch (e) {
      this.showToast(`Couldn't reopen the terminal: ${reason(e)}`);
    }
  }

  /** The core's answer to a plan request, or the sentence for one that never got an answer. */
  private async askPlan(request: (endpoint: Endpoint) => Promise<ResumePlanAnswer>): Promise<ResumePlanAnswer | undefined> {
    const { endpoint } = this.deps.context();
    if (!endpoint) return undefined;
    try {
      return await request(endpoint);
    } catch (e) {
      const failure: ResumePlanAnswer = { ok: false, reason: `Couldn't resume the session: ${reason(e)}` };
      this.failed.add(failure);
      return failure;
    }
  }

  /** Keeps the answer for the tab's bar, unless a later request or the bar going has made it stale. */
  private async keepPlan(
    tabId: string,
    request: (endpoint: Endpoint) => Promise<ResumePlanAnswer>,
    keep = (answer: ResumePlanAnswer) => this.set({ resumePlans: { ...this.state.resumePlans, [tabId]: answer } }),
  ): Promise<ResumePlanAnswer | undefined> {
    const seq = (this.planRequests.get(tabId) ?? 0) + 1;
    this.planRequests.set(tabId, seq);
    const answer = await this.askPlan(request);
    if (answer && this.planRequests.get(tabId) === seq) keep(answer);
    return answer;
  }

  private fetchPlan(endpoint: Endpoint, tabId: string): Promise<ResumePlanAnswer> {
    return (this.deps.api.resumePlan ?? sessions.resumePlan)(endpoint, tabId);
  }

  /** Asks the core what Resume on the tab will run, for its bar to show. */
  async loadResumePlan(tabId: string): Promise<void> {
    if (!this.bars.has(tabId)) this.bars.set(tabId, { tried: 0 });
    await this.askBar(tabId, "load");
  }

  /**
   * Asks the core for the plan of a tab whose bar is up, and keeps trying a refusal that can clear. Nothing starts.
   * `wasOwed`: this is the ask that was owed to an earlier one or to "Check again".
   */
  private async askBar(tabId: string, why: BarAsk, wasOwed = false): Promise<void> {
    const bar = this.bars.get(tabId);
    if (!bar) return;
    // A tab off screen asks nothing on the bar's own account.
    if (why !== "load" && !this.onScreen(tabId)) {
      bar.missed = true;
      return;
    }
    // "Check again" reads more than this does, so its answer lands first.
    if (bar.checking && why !== "load") {
      bar.owed = "prompt";
      return;
    }
    // Guard: a batch file can bring thousands of prompts a second, so a numbered tab's bar asks one at a time, with one
    // owed (#557). The one out was asked before this prompt, so its answer goes unused, as where a later ask overtakes it.
    // The owed one's answer lands all the same: voided too, a stream of prompts would leave the bar with nothing new.
    // A load is no ask of the bar's own: it goes at once, and holds none back. Nor does an ask out too long.
    if (why !== "load" && bar.numbered && bar.ask && Date.now() - bar.ask.at <= RESUME_ASK_WAIT_MS) {
      // A prompt owed stays one: it alone drops what a click was refused for, whatever the answer.
      if (bar.owed !== "prompt") bar.owed = why;
      if (!bar.ask.lands) this.planRequests.set(tabId, (this.planRequests.get(tabId) ?? 0) + 1);
      return;
    }
    clearTimeout(bar.retry);
    bar.missed = false;
    if (why !== "retry") bar.tried = 0;
    // A request that failed says nothing of the tab: unasked, it leaves what the bar shows, if it shows anything yet.
    let answered = false;
    const mine = why === "load" ? undefined : { lands: wasOwed, at: Date.now() };
    if (mine) bar.ask = mine;
    // A prompt's ask covers all that is owed: what a stuck one was owed isn't asked again after it.
    if (why === "prompt") bar.owed = undefined;
    await this.keepPlan(
      tabId,
      async (endpoint) => {
        const answer = await this.fetchPlan(endpoint, tabId);
        answered = true;
        return answer;
      },
      (answer) => {
        // A press waits for this answer (#559), so it is shown and told as it comes, a failed one or a busy shell's too.
        const pressed = this.shownByPress.delete(tabId);
        const kept = this.state.resumePlans[tabId];
        // A request that failed is no refusal: unasked, it leaves what the bar shows, and to a press it leaves a plan,
        // which is what the press is told of (#559).
        if (!answered && kept !== undefined && (pressed ? kept.ok : why !== "load")) {
          // Nor does it say the program has gone, so where the bar is still waiting one out the ladder goes on (#562).
          if (bar.waiting) this.retryLater(tabId, bar);
          if (pressed) this.answerPress(tabId, bar, kept);
          return;
        }
        bar.waiting = false;
        // A click's toast has said its sentence (`refuseResume`), though the retries keep it from the region: it is what the
        // person heard last, and a refusal they are owed the end of, whatever reason the reload gives (#568). Taken as an
        // answer lands, not at the click, where a note already heard would hold the next press back.
        const toasted = bar.refused ? this.state.resumeRefusals[tabId] : undefined;
        if (toasted !== undefined && !answer.ok) {
          bar.told = { ok: false, reason: toasted };
          bar.clearingOwed = true;
        }
        // A prompt still being drawn runs programs of its own, so the bar keeps what it shows and asks again (#562). A bar
        // that shows nothing yet has nothing to keep. Every prompt of this app's core has a number (#554), as #557's bound
        // above takes it.
        // Guard: only a tab at its prompt waits. A command running by now is that program, and its end brings the next
        // prompt, so the refusal is shown as any other.
        const busy = !pressed && why === "prompt" && bar.numbered && bar.seen !== "running" && answered && !answer.ok && answer.reason === PROGRAM_RUNS;
        if (busy && this.state.resumePlans[tabId] !== undefined) return this.waitOutBusy(tabId, bar);
        // A plan takes "Check again" away, and the bar gives its keys to Resume. Read before the bar is redrawn.
        const keysMove = answer.ok && this.deps.checkAgainHasKeys?.(tabId) === true;
        // Read before the plan it is about is replaced. Nothing told and no plan: a press whose tab left before the bar's
        // first answer (`seeResumeBar`), so what comes is unheard too (#559).
        const unheard = this.unheard(tabId) !== undefined || this.cleared(tabId, bar, this.state.resumePlans[tabId]) || (this.state.resumePlans[tabId] === undefined && bar.told === NOTHING_TOLD);
        this.showPlan(tabId, answer, why);
        const again = answered && !answer.ok && this.retryLater(tabId, bar);
        // The first answer to land is what the bar showed from the start, whichever ask it was: nothing has changed yet.
        // A later load is an unasked change like any other (turning "Allow Marshell to Input" off turns a typed line
        // into a Restart). Where the tab has no terminal it says nothing, on screen or off: coming to it puts the keys
        // on Resume, which is read with the note, and a menu resumes it from another tab. An exited tab keeps its
        // terminal, so its note is said (#555). A refused click's reload says it all the same, and the window's own load
        // can overtake that one, so this goes by the bar.
        // Guard: nor is a sentence still unheard counted as heard by such a load (#548).
        const silent = why === "load" && bar.takesKeys !== undefined && !bar.refused && !unheard;
        if (pressed) this.answerPress(tabId, bar, answer);
        else if (bar.told === undefined || silent) this.tell(bar, answer);
        // Guard: a request that failed says nothing, whoever's load it was; a refusal the core gives is said (#555).
        else if (answered && !again) this.settle(tabId, bar, answer, keysMove);
        bar.refused = false;
      },
    );
    // A load owes nothing. Then "Check again" asks what is owed itself, and a bar that has gone owes nothing.
    if (!mine || bar.ask !== mine) return;
    bar.ask = undefined;
    const owed = bar.owed;
    if (!owed || bar.checking || this.bars.get(tabId) !== bar) return;
    bar.owed = undefined;
    void this.askBar(tabId, owed, true);
  }

  /**
   * A press from a menu or the palette has put the tab's bar in sight (#559). The bar asks as it comes there, or as it
   * comes up, and that answer is what the press is told: nothing the bar has shown or asked so far.
   */
  private awaitAnswer(tabId: string): void {
    this.shownByPress.add(tabId);
    // What a click was refused for would pass for said, where the answer refuses for it again.
    this.set({ resumeRefusals: without(this.state.resumeRefusals, tabId) });
    const bar = this.bars.get(tabId);
    if (!bar) return;
    // Guard: the note is unheard until said in answer to this press, so keys that came to Resume have read nothing.
    // Not one waiting for a popup to go either: it would be said ahead of the toast. Nor is a refusal that had gone
    // said beside that toast, whose words are its own (#568).
    Object.assign(bar, { told: NOTHING_TOLD, held: false, clearingOwed: false });
    // Guard: the answer to an ask made before the press would be taken for the one it waits for.
    this.planRequests.set(tabId, (this.planRequests.get(tabId) ?? 0) + 1);
  }

  /**
   * The answer a press waited for (`awaitAnswer`). A plan gives the toast, then its note, on a tab with no terminal too:
   * Resume may have had the keys before there was a note to read. A refusal leaves Resume disabled, as a failed request
   * does where the bar has no plan, so it takes no toast: its reason is said as it lands, though a retry follows.
   */
  private answerPress(tabId: string, bar: Bar, answer: ResumePlanAnswer): void {
    // Only while its tab is still the selected one, and where Resume doesn't wait for the administrator checkbox.
    const toast = answer.ok && this.deps.context().selectedId === tabId && !this.resumeNeedsAck(tabId);
    if (toast) {
      // The toast's words are all a refusal that has gone would be given (#568).
      bar.clearingOwed = false;
      this.showToast(PRESS_RESUME);
    }
    // Whoever pressed asked about this refusal: where it goes before they hear it, they are still told (#568). A request
    // that failed is no refusal.
    if (!answer.ok && !this.failed.has(answer)) bar.clearingOwed = true;
    // A bar with no answer before this has heard nothing. A press made meanwhile may have said the note: not said again.
    bar.told ??= NOTHING_TOLD;
    if (!toast) return this.settle(tabId, bar, answer, false);
    // Guard: the window says the toast in the effect after its redraw, so a note handed over now would be said ahead of
    // it (#555).
    bar.due = setTimeout(() => {
      const now = this.state.resumePlans[tabId];
      if (now) this.settle(tabId, bar, now, false);
    }, 0);
  }

  /**
   * A new prompt's ask found a program running. Nothing the bar shows or says changes: the ask after the ladder's first
   * gap is its first try, so what still stands then is shown, and said when the ladder ends, as any refusal is. The prompt
   * still drops what a click was refused for.
   */
  private waitOutBusy(tabId: string, bar: Bar): void {
    if (tabId in this.state.resumeRefusals) this.set({ resumeRefusals: without(this.state.resumeRefusals, tabId) });
    bar.refused = false;
    bar.waiting = true;
    bar.retry = setTimeout(() => {
      if (!this.onScreen(tabId)) {
        bar.missed = true;
        return;
      }
      if (this.state.resuming.includes(tabId)) return;
      bar.tried++;
      void this.askBar(tabId, "retry");
    }, RESUME_RETRY_MS[0]);
  }

  /** Puts an answer on the tab's bar. An unasked one that changes nothing sets nothing, so nothing redraws or moves. */
  private showPlan(tabId: string, answer: ResumePlanAnswer, why: BarAsk): void {
    const patch: Partial<ActionsState> = {};
    const before = this.state.resumePlans[tabId];
    if (why === "load" || !sameAnswer(before, answer)) patch.resumePlans = { ...this.state.resumePlans, [tabId]: answer };
    const bar = this.bars.get(tabId);
    if (bar) this.endStaleStay(bar, answer);
    if (bar && before && answer.ok && !(before.ok && sameResume(before.plan, answer.plan))) this.holdPresses(bar);
    // What a click was refused for goes at the next prompt, as the core drops what it learned, and once an ask finds it cleared.
    if (tabId in this.state.resumeRefusals && (why === "prompt" || (why !== "load" && answer.ok))) patch.resumeRefusals = without(this.state.resumeRefusals, tabId);
    if (Object.keys(patch).length > 0) this.set(patch);
  }

  /** Ignores a press on the bar's Resume for `RESUME_HOLD_MS` from now: one already on its way. */
  private holdPresses(bar: Bar): void {
    clearTimeout(bar.hold);
    bar.hold = setTimeout(() => (bar.hold = undefined), RESUME_HOLD_MS);
  }

  /** The sentence of the plan on the tab's bar that nobody has heard yet, if it is one: the one place that says so. */
  private unheard(tabId: string): string | undefined {
    const told = this.bars.get(tabId)?.told;
    const sentence = barSentence(this.state.resumePlans[tabId]);
    return told !== undefined && sentence !== barSentence(told) ? sentence : undefined;
  }

  /**
   * The bar isn't a live region, so a sentence its own asking changed is said, once, and only when no further try follows:
   * a prompt still running its programs refuses in passing. Where the keys move to Resume (`keysMove`), its description is
   * what says it, if they stay there (`readIfKeysStay`). The bar shows the sentence already, so it takes no toast: there
   * is one toast, and it is for what the person did ("Closed A." and its Reopen). It waits its turn at the announcer too,
   * behind what answers the person.
   */
  private settle(tabId: string, bar: Bar, answer: ResumePlanAnswer, keysMove: boolean): void {
    // A refusal that has gone is no note: it is said as one, but holds no press back (`unheard`).
    const cleared = this.cleared(tabId, bar, answer);
    const sentence = cleared ? PRESS_RESUME : barSentence(answer);
    // A refused click's toast has just said this one.
    const toasted = sentence !== undefined && sentence === this.state.resumeRefusals[tabId];
    const changed = !toasted && sentence !== barSentence(bar.told);
    // Nobody was there to hear it: the bar asks again when the tab comes back. A sentence that went leaves nothing unheard
    // to show for that, so the ask is noted.
    if (!this.onScreen(tabId)) {
      bar.missed ||= changed;
      return;
    }
    if (sentence === undefined || !changed || !this.deps.say) {
      this.tell(bar, answer);
      return;
    }
    // Guard: not said twice, as a note and again as the description of the button the keys land on (#548). That of a
    // refusal gone isn't the plan's, so its stay has no sentence.
    if (keysMove) return this.readIfKeysStay(tabId, bar, cleared ? undefined : sentence);
    this.deps.say(tabId, sentence, () => {
      // Its bar has gone or left the screen since, the plan says something else, or it has been heard another way.
      if (this.bars.get(tabId) !== bar || !this.onScreen(tabId)) return false;
      if (cleared ? !this.cleared(tabId, bar, this.state.resumePlans[tabId]) || bar.stay !== undefined : this.unheard(tabId) !== sentence) return false;
      // Guard: the keys are on Resume, whose description is this: the timer says it if they don't stay (#556).
      if (bar.stay?.sentence === sentence) return false;
      // Guard: the popup gives the keys back to Resume as it goes, where the note is read: said now too, it is heard
      // twice. `seeResumeBar` says it if they don't get there (#556).
      if (bar.takesKeys === false && this.deps.popupHoldsKeys?.() === true && this.state.resumePlans[tabId]?.ok) {
        bar.held = true;
        return false;
      }
      const now = this.state.resumePlans[tabId]!;
      this.tell(bar, now);
      if (!now.ok && !this.failed.has(now)) bar.clearingOwed = true;
      // Guard: its words have only begun, so a press already on its way must not run what nobody has heard yet (#555).
      if (!cleared) this.holdPresses(bar);
      return true;
    });
  }

  /** The person has `answer`, or there is nothing in it to hear. A plan's means any refusal they heard is over. */
  private tell(bar: Bar, answer: ResumePlanAnswer): void {
    bar.told = answer;
    if (answer.ok) bar.clearingOwed = false;
  }

  /**
   * Whether all there is to say of `answer` is that a refusal the person heard has gone (#568): a plan with no note, on a
   * bar whose Resume can be pressed, so one whose shell profile is there and which doesn't wait for the administrator
   * checkbox. Not while "Check again" is out: the press that asked has words of its own (#555).
   */
  private cleared(tabId: string, bar: Bar, answer: ResumePlanAnswer | undefined): boolean {
    if (bar.clearingOwed !== true || bar.checking || answer?.ok !== true || answer.plan.note !== undefined) return false;
    const { infos, profiles = [] } = this.deps.context();
    const info = infos.find((i) => i.tab_id === tabId);
    return info !== undefined && resumeBlockedReason(info.profile_id, profiles) === undefined && !this.resumeNeedsAck(tabId);
  }

  /**
   * The keys have come to Resume, whose description is `sentence`, the bar's. It counts as read only if they are still
   * there `RESUME_KEYS_STAY_MS` later, and is said in its turn if they aren't. Until then it is unheard, so a press says
   * it and runs nothing (#556).
   */
  private readIfKeysStay(tabId: string, bar: Bar, sentence: string | undefined): void {
    this.endStay(bar);
    const timer = setTimeout(() => {
      bar.stay = undefined;
      // A stay ends with its bar and with its sentence (`endStaleStay`), so this is the plan the keys came to.
      const now = this.state.resumePlans[tabId];
      if (!now) return;
      if (this.deps.resumeHasKeys?.(tabId) === true) this.tell(bar, now);
      else this.settle(tabId, bar, now, false);
    }, RESUME_KEYS_STAY_MS);
    bar.stay = { sentence, timer };
  }

  private endStay(bar: Bar): void {
    clearTimeout(bar.stay?.timer);
    bar.stay = undefined;
  }

  /**
   * A stay belongs to the sentence on the bar: an answer that says something else ends it before the old one counted.
   * Where that one hadn't been heard, nothing the bar says from here is a repeat, the refusal before it included (#556).
   */
  private endStaleStay(bar: Bar, answer: ResumePlanAnswer): void {
    const stay = bar.stay;
    if (!stay || barSentence(answer) === stay.sentence) return;
    this.endStay(bar);
    if (barSentence(bar.told) !== stay.sentence) bar.told = NOTHING_TOLD;
  }

  /**
   * The tab's Resume bar is on screen: as the bar last said, and by the window's count now, which a timer or an answer can
   * reach before the bar's effect has run.
   */
  private onScreen(tabId: string): boolean {
    return this.inFront(tabId) && this.bars.get(tabId)?.onScreen !== false;
  }

  /** The window's own count: the tab is the selected one and nothing hides the terminals. */
  private inFront(tabId: string): boolean {
    const { selectedId, terminalsHidden } = this.deps.context();
    return selectedId === tabId && terminalsHidden !== true;
  }

  /**
   * Asks again shortly after the core refused a live tab's plan: a shell marks its prompt before the prompt has finished,
   * and some mark none. Only for a bar on screen, and not for an administrator tab, nor with "Allow Marshell to Input"
   * off: their plan is a Restart, and a refusal of it stays.
   */
  private retryLater(tabId: string, bar: Bar): boolean {
    const info = this.deps.context().infos.find((i) => i.tab_id === tabId);
    // While a command runs there is nothing to try and nothing to say: its end brings a prompt, which asks again.
    if (info?.state.kind === "running" && bar.seen === "running") return true;
    const gap = RESUME_RETRY_MS[bar.tried];
    if (gap === undefined || !this.onScreen(tabId) || info?.state.kind !== "running" || info.elevated || this.deps.settings?.allowInput === false) return false;
    bar.retry = setTimeout(() => {
      // The tab may have left the screen, or a Resume gone out, since.
      if (!this.onScreen(tabId) || this.state.resuming.includes(tabId)) return;
      bar.tried++;
      void this.askBar(tabId, "retry");
    }, gap);
    return true;
  }

  /**
   * What the tab's Resume bar sees now: its shell's command state, whether it is on screen (`resumeBarOnScreen`), and
   * for a tab with no terminal `resumeTakesKeyboard` (`takesKeys`, left out for one with a terminal). A shell that
   * reaches a prompt, a repeated one too (#557), may have a new plan for Resume (the core reads it then), and a refused
   * bar that comes back on screen may be stale, so the bar asks again. It only replaces what the bar shows, and starts
   * nothing.
   */
  seeResumeBar(tabId: string, command: CommandState, onScreen: boolean, takesKeys?: boolean): void {
    const bar = this.bars.get(tabId);
    if (!bar) return;
    const seen = promptOf(command);
    const reached = bar.seen !== undefined && bar.seen !== seen && command.kind === "prompt";
    const wasOff = bar.onScreen === false;
    bar.seen = seen;
    bar.numbered ||= command.kind === "prompt" && command.number !== undefined;
    // Only what the bar was given: its effect runs when that changes, so nothing stored here can be left behind.
    bar.onScreen = onScreen;
    // Guard: a press is told of nothing once another tab is selected (#559): a later look is no answer to it. A cover
    // over its own tab isn't leaving. The note stays unheard.
    const left = !onScreen && this.deps.context().selectedId !== tabId;
    if (left && this.shownByPress.delete(tabId)) bar.told ??= NOTHING_TOLD;
    // Nor is a press that was answered owed anything more: the end of a refusal it never heard. A refusal heard is what
    // was last told; a note there is one a second press said before the answer came (#568).
    if (left && (bar.told === NOTHING_TOLD || bar.told?.ok)) bar.clearingOwed = false;
    // Where the window gives a bar with no terminal the keys, Resume is read with its plan's note: that is hearing it, so
    // it isn't said beside it. The bar's own effects have run by now, so this asks where the keys are: an overlay that
    // goes may leave them elsewhere (#555, #556).
    // Guard: under a popup the keys don't stay on Resume, so nothing reads the note there.
    const plan = this.state.resumePlans[tabId];
    // Guard: nor where a press waits for the bar's answer: what it shows until then isn't what the press is told (#559).
    const awaited = this.shownByPress.has(tabId);
    const landed = !awaited && bar.takesKeys === false && takesKeys && plan?.ok && this.deps.popupHoldsKeys?.() !== true && this.deps.resumeHasKeys?.(tabId) === true;
    bar.takesKeys = takesKeys;
    // A bar off screen has no keys to keep.
    if (!onScreen) this.endStay(bar);
    if (landed) this.readIfKeysStay(tabId, bar, barSentence(plan));
    // Guard: only a plan's note. A load may have failed while it waited, and that says nothing; a refusal the core gives
    // was said as it came (#555).
    else if (bar.held && takesKeys && plan?.ok) this.settle(tabId, bar, plan, false);
    if (takesKeys) bar.held = false;
    const back = wasOff && bar.onScreen;
    // A tab that leaves in the wait still shows what it did before the prompt, so it asks when it is back.
    if (!bar.onScreen && bar.waiting) bar.missed = true;
    if (!bar.onScreen || command.kind === "running") {
      clearTimeout(bar.retry);
      bar.waiting = false;
    }
    // While Resume is out what the bar shows stays. A menu's Resume of a refused bar is a "Check again", though, which
    // holds the ask until its own answer is in.
    if (this.state.resuming.includes(tabId) && !bar.checking) return;
    if (reached || (back && bar.missed)) void this.askBar(tabId, "prompt");
    // A note the keys are on their way to reading asks nothing more: its timer says it or counts it.
    // A refusal gone, whose turn came while the tab was away, is still to be said (#568).
    else if (back && !bar.stay && (awaited || this.state.resumePlans[tabId]?.ok === false || this.unheard(tabId) !== undefined || this.cleared(tabId, bar, this.state.resumePlans[tabId]))) void this.askBar(tabId, "return");
  }

  /**
   * A live tab's plan depends on "Allow Marshell to Input" (typed, or a restart), so every bar asks again when it changes,
   * and what was refused under the old setting goes. A tab with Resume out is left alone: its bar asks when the hold ends.
   * The first read is no change. Returns the function that stops following.
   */
  followAllowInput(): () => void {
    const settings = this.deps.settings;
    if (!settings?.subscribe) return () => {};
    let last = settings.allowInput ?? null;
    return settings.subscribe(() => {
      const next = settings.allowInput ?? null;
      if (next === null || next === last) return;
      const changed = last !== null;
      last = next;
      if (!changed) return;
      for (const tabId of this.bars.keys()) {
        if (this.state.resuming.includes(tabId)) continue;
        this.set({ resumeRefusals: without(this.state.resumeRefusals, tabId) });
        void this.loadResumePlan(tabId);
      }
    });
  }

  /**
   * "Check again" on a bar the core refused: it drops what earlier clicks found and checks afresh. An administrator tab asks
   * through the window. The bar is no live region, so a reason that stays is said, and so is a new plan's note
   * unless the keys move to Resume and stay, as they do for the bar's own button (`fromButton`) with no popup up. Keys
   * already there don't move, so the note is said (#556).
   */
  async recheckResumePlan(tabId: string, fromButton = false): Promise<void> {
    (await this.recheck(tabId, fromButton))?.();
  }

  /** The check itself. Returns what is left to say of a new plan, so a caller with a toast of its own shows that first. */
  private async recheck(tabId: string, fromButton: boolean): Promise<(() => void) | undefined> {
    const elevated = this.deps.context().infos.find((i) => i.tab_id === tabId)?.elevated === true;
    const bar = this.bars.get(tabId);
    if (bar) {
      clearTimeout(bar.retry);
      clearTimeout(bar.hold);
      bar.hold = undefined;
      bar.tried = 0;
      bar.waiting = false;
      bar.checking = true;
      bar.refused = false;
    }
    this.set({ resumeRefusals: without(this.state.resumeRefusals, tabId) });
    let answered = false;
    let note: (() => void) | undefined;
    const answer = await this.keepPlan(
      tabId,
      async (endpoint) => {
        const fresh = await (elevated ? recheckElevated(tabId, this.deps.ask) : (this.deps.api.recheckPlan ?? sessions.recheckPlan)(endpoint, tabId));
        answered = true;
        return fresh;
      },
      (fresh) => {
        // Read before the bar is redrawn.
        // Guard: a popup takes the keys straight back from Resume, so nothing reads the note there (#555).
        // Guard: nor does anything where the keys are on Resume already, since focus doesn't move (#556).
        const keysMove = fresh.ok && this.deps.popupHoldsKeys?.() !== true && this.deps.resumeHasKeys?.(tabId) !== true && (fromButton || this.deps.checkAgainHasKeys?.(tabId) === true);
        const shown = this.state.resumePlans[tabId];
        this.set({ resumePlans: { ...this.state.resumePlans, [tabId]: fresh } });
        if (!bar) return;
        if (!fresh.ok) {
          // The toast below says it. A request that failed is no refusal, and leaves what one before it started (#568).
          bar.told = fresh;
          if (answered) {
            bar.clearingOwed = true;
            this.retryLater(tabId, bar);
          }
          return;
        }
        // The press that asked keeps what it gives (#555), so a refusal gone by it is no news of the bar's own (#568).
        bar.clearingOwed = false;
        // The bar showed a refusal until now, so this plan's note is news, whatever was heard before it: a press says
        // it until it has been said (#555).
        if (shown?.ok === false) bar.told = shown;
        note = () => {
          // Of what the bar shows by then, so a later answer isn't talked over by this one.
          const now = this.state.resumePlans[tabId];
          if (now?.ok) this.settle(tabId, bar, now, keysMove);
        };
      },
    );
    if (answer && !answer.ok) this.showToast(answer.reason);
    if (!bar) return;
    bar.checking = false;
    if (bar.owed) {
      bar.owed = undefined;
      void this.askBar(tabId, "prompt", true);
    }
    return note;
  }

  /** The tab's bar went: its plan is no longer on screen, so no click may send it. */
  forgetResumePlan(tabId: string): void {
    clearTimeout(this.bars.get(tabId)?.retry);
    clearTimeout(this.bars.get(tabId)?.due);
    clearTimeout(this.bars.get(tabId)?.stay?.timer);
    this.bars.delete(tabId);
    this.endPresses();
    this.planRequests.set(tabId, (this.planRequests.get(tabId) ?? 0) + 1);
    this.set({ resumePlans: without(this.state.resumePlans, tabId), resumeRefusals: without(this.state.resumeRefusals, tabId) });
  }

  /**
   * A press waits for a bar's answer only while its tab offers that Resume (#559). The window calls this as the tabs
   * change, since a bar that never came up is never forgotten either.
   */
  endPresses(): void {
    const { infos } = this.deps.context();
    // Guard: a bar only made again (a new key, StrictMode's second mount) keeps its press, whose tab still offers Resume.
    for (const tabId of this.shownByPress) if (!offersResume(infos.find((i) => i.tab_id === tabId))) this.shownByPress.delete(tabId);
  }

  /**
   * Resume (the bar's button, the menu, the palette): a stopped tab starts again, and a live one whose harness exited has its
   * line typed or restarts, as the core's plan says. What the bar showed goes with the click, untouched. One request per tab at
   * a time: a second press while one is out does nothing. A refusal is announced in the core's own words; the button keeps its
   * focus. Only a response that says ok frees the tab's terminal to attach (see `resuming`).
   */
  async resume(tabId: string, acknowledged = false, fromBar = false): Promise<void> {
    const { endpoint, infos, selectedId, terminalsHidden } = this.deps.context();
    const info = infos.find((i) => i.tab_id === tabId);
    // Gone, or a harness still running: there is nothing to start.
    if (!endpoint || !offersResume(info) || this.state.resuming.includes(tabId)) return;
    const shown = this.state.resumePlans[tabId];
    // A live tab is typed into or restarted, and a stopped administrator one started (#541), only once its bar has shown
    // what that does. From a menu or the palette that means a bar on screen: the tab in focus, with nothing hiding the
    // terminals, since a kept terminal's bar holds a plan nobody sees.
    const needsBar = info.state.kind === "running" || info.elevated;
    const offScreen = !fromBar && (selectedId !== tabId || terminalsHidden === true);
    // The bar shows a refusal: Resume from the palette or a menu is the keyboard's "Check again", and starts nothing unseen.
    if (shown?.ok === false) {
      // Guard: whatever the tab's state, its toast is about that tab, and "Press Resume to run what the bar shows." is only
      // true of a bar in sight (#555).
      if (offScreen) this.showBar(tabId);
      // Held meanwhile, so a second press waits and the window's hold on the row ends with it.
      this.set({ resuming: [...this.state.resuming, tabId] });
      const note = await this.recheck(tabId, false);
      // Guard: that toast says to press Resume, so not once another tab is selected, and not while the administrator checkbox
      // holds it (#559). Read anew, not by what is on screen: the press may still be uncovering its own tab.
      const toast = this.state.resumePlans[tabId]?.ok && this.deps.context().selectedId === tabId && !this.resumeNeedsAck(tabId);
      this.endResume(tabId, toast ? { toast: PRESS_RESUME } : {});
      const bar = this.bars.get(tabId);
      // The toast's words are all a refusal that has gone would be given (#568), though a load that overtook this check's
      // answer is what cleared it, off screen, and left the sentence owed.
      if (toast && bar) bar.clearingOwed = false;
      // Guard: the window says that toast in the effect after its redraw, so a note handed over now would be said ahead of
      // it. A turn later it waits behind (#555).
      if (note && bar) bar.due = setTimeout(note, 0);
      return;
    }
    // Guard: a sentence still unheard is not said at a tab nobody can see, where the press would show nothing for it: the
    // press shows the bar, whatever the tab's state (#555).
    const unseen = (needsBar && (!shown || offScreen)) || (offScreen && this.unheard(tabId) !== undefined);
    if ((this.resumeNeedsAck(tabId) && !acknowledged) || unseen) {
      this.showBar(tabId);
      // A press that only put the bar in sight runs nothing: it is told of what the bar then asks (#559).
      if (offScreen) this.awaitAnswer(tabId);
      return;
    }
    const bar = this.bars.get(tabId);
    // Guard: what Resume does has just changed by itself, so this press was aimed at something else (#548).
    if (bar?.hold !== undefined) return;
    // Guard: the bar's sentence about what Resume does hasn't been heard, so this press says it, now, and runs nothing: the
    // next one runs it (#548).
    const unheard = this.unheard(tabId);
    if (bar && unheard !== undefined) {
      this.tell(bar, shown!);
      // Guard: a double-click's second press, or a held Enter, must not run what this one only says (#548).
      this.holdPresses(bar);
      this.deps.say?.(tabId, unheard, () => true, true);
      return;
    }
    // An earlier refusal's reload, still out, goes unused: the next load isn't taken for it. Nor is an owed ask made: it
    // would replace what was pressed on, and drop what this click may be refused for. What follows asks for itself: a
    // refusal and a request that threw ask again, a restart takes the bar away, and a typed line brings its own prompt.
    if (bar) {
      clearTimeout(bar.retry);
      // The person has pressed Resume, so a refusal that has gone is no news to them now (#568).
      Object.assign(bar, { refused: false, owed: undefined, waiting: false, clearingOwed: false });
      // What was pressed on is what was last told from here: a refusal that had gone unsaid is news if it is back (#568).
      if (shown) bar.told = shown;
    }
    // Guard: nothing is told to an earlier press while a Resume is out (#559).
    this.shownByPress.delete(tabId);
    this.set({ resuming: [...this.state.resuming, tabId], resumeRefusals: without(this.state.resumeRefusals, tabId) });
    // An ask of the bar's still out would replace what was just pressed on: its answer goes unused.
    if (shown) this.planRequests.set(tabId, (this.planRequests.get(tabId) ?? 0) + 1);
    const answer = shown ?? (await this.askPlan((ep) => this.fetchPlan(ep, tabId)));
    if (!answer?.ok) return this.endResume(tabId, answer ? { toast: answer.reason } : {});
    try {
      const size = this.deps.size?.() ?? DEFAULT_SIZE;
      let plan = answer.plan;
      let step = resumeStepOf(info, plan);
      if (step === "type") {
        const typed = await typeResume(tabId, plan, this.deps.ask);
        if (typed.ok) return this.endResume(tabId, { toast: "Resumed", focus: true });
        // The core says the tab restarts instead where Marshell may not type (#410): by the Restart plan it now shows.
        if (typed.kind !== "off" && typed.kind !== "elevated") return this.refuseResume(tabId, typed.reason);
        await this.loadResumePlan(tabId);
        const fresh = this.state.resumePlans[tabId];
        step = fresh?.ok ? resumeStepOf(info, fresh.plan) : undefined;
        if (!fresh?.ok || step !== "restart" || (this.resumeNeedsAck(tabId) && !acknowledged)) return this.endResume(tabId, { toast: typed.reason });
        plan = fresh.plan;
      }
      // A shell plan on a live tab is the one shown while it was stopped: the bar asks for what it offers now.
      if (step === undefined) {
        await this.loadResumePlan(tabId);
        return this.endResume(tabId, {});
      }
      const elevated = info.elevated === true;
      const mode = plan.start.kind === "harness" ? plan.start.mode : undefined;
      // An administrator row starts only through the window: the API refuses it.
      const result =
        step === "restart"
          ? await restartSession(elevated, tabId, mode, size, () => this.deps.api.restart(endpoint, tabId, mode, size, plan), this.deps.ask, plan)
          : await resumeSession(elevated, tabId, size, () => this.deps.api.resume(endpoint, tabId, size, plan), this.deps.ask, plan);
      if (!result.ok) return this.refuseResume(tabId, result.reason);
      // A restart takes the bar, and the button that had the keys, away.
      this.endResume(tabId, { toast: "Resumed", started: true, focus: step === "restart" });
    } catch (e) {
      this.endResume(tabId, { toast: `Couldn't resume the session: ${reason(e)}` });
      // The ask this click overtook is made again, as an unasked one: failing too, it leaves the bar as it was.
      void this.askBar(tabId, "return");
    }
  }

  private showBar(tabId: string): void {
    (this.deps.reveal ?? this.deps.select)(tabId);
  }

  /** The core refused: its sentence stays on the bar, and the bar asks again, since what it shows may have changed. */
  private refuseResume(tabId: string, sentence: string): void {
    this.set({ resumeRefusals: { ...this.state.resumeRefusals, [tabId]: sentence } });
    this.endResume(tabId, { toast: sentence });
    const bar = this.bars.get(tabId);
    if (!bar || !this.state.resumePlans[tabId]) return;
    bar.refused = true;
    void this.loadResumePlan(tabId);
  }

  /** One change frees the tab and, when it `started`, moves the key of its terminal: the terminal mounts after the response, never before. */
  private endResume(tabId: string, { toast, started, focus }: { toast?: string; started?: boolean; focus?: boolean }): void {
    this.set({
      resuming: this.state.resuming.filter((id) => id !== tabId),
      ...(started ? { resumed: { ...this.state.resumed, [tabId]: (this.state.resumed[tabId] ?? 0) + 1 } } : {}),
      ...(focus ? { focusToken: this.refocus() } : {}),
    });
    if (toast !== undefined) this.showToast(toast);
  }

  /**
   * Mode ▸ (the row menu, the header chip, or a palette Mode command): puts the restart bar up for `id` in `mode`. It does nothing,
   * and says false, for a plain shell (it has no mode), an unknown tab, and the mode the session is already in; the caller then
   * keeps the focus where it is. One question at a time: a new one replaces the one up.
   */
  askRestart(id: string, mode: Mode): boolean {
    const { endpoint, infos } = this.deps.context();
    const info = infos.find((i) => i.tab_id === id);
    if (!info || info.agent === null || info.mode === mode) return false;
    if (endpoint && this.deps.api.resumeCommand) {
      this.set({ restarting: null, restartLoading: id, closing: null, pauseBar: null, reopening: null });
      const request = ++this.restartRequest;
      void fetchSessionCommand(endpoint, id, { for: "restart", mode }, this.deps.api.resumeCommand).then((command) => {
        // A later question, cancellation or changed tab must never be replaced by an older response.
        if (request !== this.restartRequest) return;
        const current = this.deps.context();
        if (current.endpoint !== endpoint || !current.infos.some((i) => i.tab_id === id && i.mode === info.mode && i.agent === info.agent && i.profile_id === info.profile_id && i.preset === info.preset && i.elevated === info.elevated && i.cwd === info.cwd)) {
          this.set({ restartLoading: null });
          return;
        }
        this.set({ restarting: { id, mode, command }, pauseBar: null, reopening: null });
      });
    } else {
      this.set({ restarting: { id, mode }, pauseBar: null, reopening: null });
    }
    return true;
  }

  /** Whether the restart bar that is up must hold the administrator checkbox. */
  restartNeedsAck(): boolean {
    const ask = this.state.restarting;
    const { infos } = this.deps.context();
    const info = ask && infos.find((i) => i.tab_id === ask.id);
    return Boolean(ask && info && needsBypassAck(info, ask.mode, this.sessionSkipsAll(info)));
  }

  /** A failed Antigravity settings read is treated as possibly skipping every prompt; Windows settings do not apply to WSL. */
  sessionSkipsAll(info: SessionInfo): boolean {
    const { profiles, detections } = this.deps.context();
    if (profiles?.find((p) => p.id === info.profile_id)?.family === "wsl") return false;
    return Boolean(detections?.some((d) => d.cli === info.agent && d.skipsAll !== undefined) || (info.agent === "antigravity" && this.antigravityMaySkipAll()));
  }

  private antigravityMaySkipAll(): boolean {
    const { detections, detectionFailed } = this.deps.context();
    const detection = detections?.find((d) => d.cli === "antigravity");
    return detectionFailed?.has("antigravity") === true || detection === undefined || detection.skipsAll !== undefined;
  }

  /**
   * Elevated Resume/Reopen starts in Manual, which the agent's own setting can turn into Bypass. The agent is the one the plan
   * the bar shows starts, and before there is a plan the one that ran when the tab stopped.
   */
  resumeNeedsAck(tabId: string): boolean {
    const info = this.deps.context().infos.find((i) => i.tab_id === tabId);
    if (!info) return false;
    const shown = this.state.resumePlans[tabId];
    const starts = { ...info, agent: shown?.ok ? planHarness(shown.plan) : (info.harness ?? info.agent) };
    return needsBypassAck(starts, "manual", this.sessionSkipsAll(starts));
  }

  /** Cancel or Escape on the restart bar: nothing is sent, and focus goes back to the session's terminal. */
  cancelRestart(): void {
    this.restartRequest++;
    if (this.state.restarting !== null || this.state.restartLoading !== null) this.set({ restarting: null, restartLoading: null, focusToken: this.refocus() });
  }

  /**
   * "Restart" on the bar. The bar goes away at once, and focus goes to the terminal whether or not it works. On success the tab's
   * `resumed` count moves, so the window gives it a new terminal, attached after the response; a refusal (the core's 409) shows
   * its own words in the toast and changes nothing.
   */
  async confirmRestart(acknowledged = false): Promise<void> {
    const ask = this.state.restarting;
    const { endpoint, infos } = this.deps.context();
    if (!ask) return;
    // Bypass as administrator goes only with the ticked box; without it the bar stays up and nothing is sent.
    if (this.restartNeedsAck() && !acknowledged) return;
    this.set({ restarting: null, focusToken: this.refocus() });
    if (!endpoint) return;
    await this.sendRestart(endpoint, ask.id, ask.mode, infos.find((i) => i.tab_id === ask.id)?.elevated === true, true);
  }

  private async sendRestart(endpoint: Endpoint, id: string, mode: Mode, elevated: boolean, refocus: boolean): Promise<boolean> {
    try {
      const size = this.deps.size?.() ?? DEFAULT_SIZE;
      const result = await restartSession(elevated, id, mode, size, () => this.deps.api.restart(endpoint, id, mode, size), this.deps.ask);
      if (!result.ok) {
        this.showToast(result.reason);
        return false;
      }
      this.set({ resumed: { ...this.state.resumed, [id]: (this.state.resumed[id] ?? 0) + 1 }, ...(refocus ? { focusToken: this.refocus() } : {}) });
      return true;
    } catch (e) {
      this.showToast(`Couldn't restart the terminal: ${reason(e)}`);
      return false;
    }
  }

  /**
   * Pause (the row menu or the palette). The first Pause ever puts the confirm bar up and says "asked"; after that it sends at once
   * and says "sent". Null for a session that is not running, already paused, or unknown: nothing happens. One question at a time:
   * the bar replaces a close or restart question.
   */
  pause(id: string): "asked" | "sent" | null {
    const info = this.deps.context().infos.find((i) => i.tab_id === id);
    // Pause is unavailable as administrator (a non-elevated app can't freeze that process tree); the menu says why.
    if (!info || info.state.kind !== "running" || info.paused || info.elevated === true) return null;
    if (this.state.reopening !== null) this.set({ reopening: null });
    if (this.deps.settings?.pauseWarned !== true) {
      this.set({ pauseBar: { id, kind: "confirm" }, closing: null, restarting: null });
      return "asked";
    }
    void this.sendPause(id);
    return "sent";
  }

  /** "Pause" on the confirm bar: the warning is remembered first, then the request goes. A settings write that fails does not stop it; the person confirmed. */
  async confirmPause(): Promise<void> {
    const ask = this.state.pauseBar;
    if (ask?.kind !== "confirm") return;
    this.set({ pauseBar: null, focusToken: this.refocus() });
    try {
      await this.deps.settings?.markPauseWarned();
    } catch {
      // Asked again next time; nothing to tell the person now.
    }
    await this.sendPause(ask.id);
  }

  private async sendPause(id: string): Promise<void> {
    const { endpoint } = this.deps.context();
    if (!endpoint) return;
    try {
      const result = await this.deps.api.pause(endpoint, id);
      if (!result.ok) this.showToast(`Couldn't pause the terminal: ${result.reason}`);
    } catch (e) {
      this.showToast(`Couldn't pause the terminal: ${reason(e)}`);
    }
  }

  /** Continue (the row menu, the palette, or the typing bar). Nothing happens for a session that is not paused. The row follows the core's next snapshot. */
  async cont(id: string): Promise<void> {
    const { endpoint, infos } = this.deps.context();
    const info = infos.find((i) => i.tab_id === id);
    if (!endpoint || !info || !info.paused) return;
    try {
      const result = await this.deps.api.cont(endpoint, id);
      if (!result.ok) this.showToast(`Couldn't continue the terminal: ${result.reason}`);
    } catch (e) {
      this.showToast(`Couldn't continue the terminal: ${reason(e)}`);
    }
  }

  /**
   * Keys were typed into paused session `id`: puts the "Paused. Continue to type." bar up. A close or restart question that is
   * already up stays; a dismissed bar comes back with the next key.
   */
  showPausedBar(id: string): void {
    const info = this.deps.context().infos.find((i) => i.tab_id === id);
    const bar = this.state.pauseBar;
    if (!info || !info.paused || this.state.closing !== null || this.state.restarting !== null || this.state.reopening !== null) return;
    if (bar?.id === id && bar.kind === "typing") return;
    this.set({ pauseBar: { id, kind: "typing" } });
  }

  /** "Continue" on the typing bar. The bar stays until the snapshot says the session is running (LiveApp then cancels it, which hands the focus back). */
  async continueFromBar(): Promise<void> {
    const bar = this.state.pauseBar;
    if (bar?.kind === "typing") await this.cont(bar.id);
  }

  /** Cancel, Dismiss or Escape on either Pause bar: nothing is sent, and focus goes back to the terminal. */
  cancelPause(): void {
    if (this.state.pauseBar !== null) this.set({ pauseBar: null, focusToken: this.refocus() });
  }

  /** F2 on the selected session (or the row menu's Rename, on `tabId`). It does nothing where the sidebar is not expanded: there is no row to turn into a text box. */
  startRename(tabId?: string): void {
    const { infos, selectedId, sidebarExpanded = true } = this.deps.context();
    const id = tabId ?? selectedId;
    if (sidebarExpanded && infos.some((i) => i.tab_id === id)) this.set({ renaming: id ?? null });
  }

  async commitRename(tabId: string, name: string): Promise<void> {
    const { endpoint } = this.deps.context();
    this.set({ renaming: null, focusToken: this.refocus() });
    if (!endpoint) return;
    try {
      await this.deps.api.rename(endpoint, tabId, name);
    } catch (e) {
      this.showToast(`Couldn't rename the terminal: ${reason(e)}`);
    }
  }

  /** Escape (refocus the terminal) or blur (the person went elsewhere; leave focus where they put it). */
  cancelRename({ refocus = true }: { refocus?: boolean } = {}): void {
    if (this.state.renaming === null) return;
    this.set({ renaming: null, ...(refocus ? { focusToken: this.refocus() } : {}) });
  }

  /** Sends a new order (a drop, or a keyboard move). The list on screen follows the core's next snapshot. */
  reorder(tabIds: string[]): void {
    const { endpoint } = this.deps.context();
    if (!endpoint) return;
    this.deps.api.reorder(endpoint, tabIds).catch((e) => this.showToast(`Couldn't move the terminal: ${reason(e)}`));
  }
}

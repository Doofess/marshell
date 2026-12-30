import type { Endpoint } from "../../generated/Endpoint";
import type { SessionInfo } from "../../generated/SessionInfo";

/** A shell, by the core that runs it and its tab id there. */
export type ShellRef = { endpoint: Endpoint; tabId: string };

/**
 * The shell the panel draws. `cwd` is the full folder the core chose; `profileName` is the running shell's, for the header, and
 * `generation` its number, for its terminal.
 */
export type PanelShell = ShellRef & { cwd: string; profileName?: string; generation?: number };

export type ShellPanelState = {
  panel: PanelShell | null;
  /**
   * The shells the core has turned into tabs, or may have (`notFound`), oldest first, each waiting to be listed so the window
   * can show it. More than one only when a shell is pressed while the list is still behind on the one before it.
   */
  waiting: readonly ShellRef[];
  /** The tabs already handed over. The core never gives an id out again. */
  handedOverIds: readonly string[];
};

export const NO_SHELL: ShellPanelState = { panel: null, waiting: [], handedOverIds: [] };

export type ShellPanelAction =
  | { type: "started"; shell: PanelShell }
  /** The core turned this shell into a tab: the answer to "Open as a session", or the list's event (`handedOff`). */
  | ({ type: "adopted" } & ShellRef)
  | { type: "handedOver"; tabId: string }
  /** A waited-for shell that is never a tab: it ended, or its core was replaced. */
  | { type: "neverListed"; tabId: string }
  /** The shell ended. */
  | { type: "dropped"; tabId: string }
  /** A press was answered with a 404: the core has no panel shell. It adopted it already (a harness started in it) and the list is still to come, or it ended. */
  | ({ type: "notFound" } & ShellRef);

const without = (s: ShellPanelState, tabId: string): PanelShell | null => (s.panel?.tabId === tabId ? null : s.panel);

const waitFor = (s: ShellPanelState, { endpoint, tabId }: ShellRef): ShellPanelState =>
  s.handedOverIds.includes(tabId) || s.waiting.some((w) => w.tabId === tabId) ? s : { ...s, waiting: [...s.waiting, { endpoint, tabId }] };

const stopWaiting = (s: ShellPanelState, tabId: string): readonly ShellRef[] => s.waiting.filter((w) => w.tabId !== tabId);

// The event and the answer both say a shell was adopted, in either order, and the second may arrive after the panel has its
// next shell (#752). So a tab is handed over once, and the panel is only ever emptied of the tab that is named: an unnamed
// clear drops the next shell, and the panel stays empty.
export function shellPanelReducer(s: ShellPanelState, a: ShellPanelAction): ShellPanelState {
  switch (a.type) {
    case "started":
      return { ...s, panel: a.shell };
    case "adopted":
      return waitFor(s, a);
    // The panel needs a new shell either way, but this one may be a tab already, so it is still waited for like an adopted one.
    case "notFound":
      return waitFor({ ...s, panel: without(s, a.tabId) }, a);
    case "handedOver":
      return { panel: without(s, a.tabId), waiting: stopWaiting(s, a.tabId), handedOverIds: [...s.handedOverIds, a.tabId] };
    case "neverListed":
      return { ...s, waiting: stopWaiting(s, a.tabId) };
    case "dropped":
      return { ...s, panel: without(s, a.tabId) };
  }
}

/**
 * The shell panel's tab id once the core has handed it off to the session list (it ran a known agent), else null. Null too while
 * an "Open as a session" adopt of that tab is already pending, so the two paths never both act.
 */
export function handedOff(panelTabId: string | undefined, adoptedTabId: string | undefined, infos: SessionInfo[]): string | null {
  if (panelTabId === undefined || panelTabId === adoptedTabId) return null;
  return infos.some((i) => i.tab_id === panelTabId) ? panelTabId : null;
}

/**
 * The tab id the Sidebar Shell's tabs are under, for their pages and tab maps: the oldest shell still waited for, else the
 * panel's. It stays with a pressed shell for as long as its tab may still come, though the panel has its next one by then, so
 * a page is not loaded again on the way to its new tab (docs/PLAN.md, slice 6v decision 10).
 */
export function shellPagesId(s: ShellPanelState, endpoint: Endpoint | null): string | null {
  return [...s.waiting, s.panel].find((shell) => shell?.endpoint === endpoint)?.tabId ?? null;
}

/** Whether the list has shown the shell as a tab, then or now. */
export const shellOpened = (s: ShellPanelState, infos: SessionInfo[], tabId: string): boolean =>
  s.handedOverIds.includes(tabId) || infos.some((i) => i.tab_id === tabId);

/**
 * How long "couldn't open" is held back. The core sends the list as soon as it changes, and a dropped events socket has
 * tried three times to come back by 1.75 s (lib/api/events.ts).
 */
export const OPEN_FAILED_WAIT_MS = 3000;

/** A press's request failed: it is said only when the shell wasn't opened after all (the owner's ruling on #752). */
export function sayUnlessOpened(opened: () => boolean, say: () => void): void {
  setTimeout(() => {
    if (!opened()) say();
  }, OPEN_FAILED_WAIT_MS);
}

/**
 * What the window does next for the panel's shell, given the core it talks to and what that core's last list frame held: its
 * tabs, and the panel shell it names (`corePanel`). Null for nothing. For `handedOver` the window first moves what is the
 * shell's to the tab. LiveApp and the tests both run this.
 */
export function nextStep(s: ShellPanelState, endpoint: Endpoint | null, infos: SessionInfo[], corePanel: string | undefined): ShellPanelAction | null {
  const listed = (id: string) => infos.some((i) => i.tab_id === id);
  const [first, ...later] = s.waiting;
  if (first) {
    const { tabId } = first;
    if (first.endpoint !== endpoint) return { type: "neverListed", tabId };
    if (listed(tabId)) return { type: "handedOver", tabId };
    // The core takes a shell out of the panel and lists it in one step, before it can have the next one there. So a frame that
    // has a later shell and not this one proves this one ended, and no time limit is needed.
    if ([...later, s.panel].some((next) => next && next.tabId !== tabId && (next.tabId === corePanel || listed(next.tabId)))) return { type: "neverListed", tabId };
  }
  // The core adopted the panel's shell because it runs a known agent: its tab is listed, so treat it like "Open as a session".
  const panel = s.panel?.endpoint === endpoint ? s.panel.tabId : undefined;
  const handed = handedOff(panel, s.waiting.find((w) => w.tabId === panel)?.tabId, infos);
  return handed !== null && endpoint ? { type: "adopted", endpoint, tabId: handed } : null;
}

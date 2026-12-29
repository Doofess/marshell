import type { Endpoint } from "../../generated/Endpoint";
import type { SessionInfo } from "../../generated/SessionInfo";

/** A shell, by the core that runs it and its tab id there. */
export type ShellRef = { endpoint: Endpoint; tabId: string };

/** The shell the panel draws. `cwd` is the full folder the core chose; `profileName` is the running shell's, for the header. */
export type PanelShell = ShellRef & { cwd: string; profileName?: string };

export type ShellPanelState = {
  panel: PanelShell | null;
  /** The shell the core has turned into a tab, or may have (`notFound`), waiting to be listed so the window can show it. */
  adopted: ShellRef | null;
  /** The tabs already handed over. The core never gives an id out again. */
  handedOverIds: readonly string[];
};

export const NO_SHELL: ShellPanelState = { panel: null, adopted: null, handedOverIds: [] };

export type ShellPanelAction =
  | { type: "started"; shell: PanelShell }
  /** The core turned this shell into a tab: the answer to "Open as a session", or the list's event (`handedOff`). */
  | ({ type: "adopted" } & ShellRef)
  | { type: "handedOver"; tabId: string }
  /** The shell ended. */
  | { type: "dropped"; tabId: string }
  /** A press was answered with a 404: the core has no panel shell. It adopted it already (a harness started in it) and the list is still to come, or it ended. */
  | ({ type: "notFound" } & ShellRef)
  /** The core was replaced, so what it adopted won't be listed. */
  | { type: "coreReplaced" };

const without = (s: ShellPanelState, tabId: string): PanelShell | null => (s.panel?.tabId === tabId ? null : s.panel);

// The event and the answer both say a shell was adopted, in either order, and the second may arrive after the panel has its
// next shell (#752). So a tab is handed over once, and the panel is only ever emptied of the tab that is named: an unnamed
// clear drops the next shell, and the panel stays empty.
export function shellPanelReducer(s: ShellPanelState, a: ShellPanelAction): ShellPanelState {
  switch (a.type) {
    case "started":
      return { ...s, panel: a.shell };
    case "adopted":
      return s.handedOverIds.includes(a.tabId) ? s : { ...s, adopted: { endpoint: a.endpoint, tabId: a.tabId } };
    // The panel needs a new shell either way, but this one may be a tab already, so it is still waited for like an adopted one.
    // One that ended is never listed and holds nothing up: the next adopted shell takes its place.
    case "notFound":
      return s.handedOverIds.includes(a.tabId) ? s : { ...s, panel: without(s, a.tabId), adopted: { endpoint: a.endpoint, tabId: a.tabId } };
    case "handedOver":
      return { panel: without(s, a.tabId), adopted: null, handedOverIds: [...s.handedOverIds, a.tabId] };
    case "dropped":
      return { ...s, panel: without(s, a.tabId) };
    case "coreReplaced":
      return { ...s, adopted: null };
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
 * The tab id the Sidebar Shell's browser pages are under: the panel shell's, and with no panel, the one still waited for.
 * A page must not load again on the way to its new tab (docs/PLAN.md, slice 6v decision 10).
 */
export function shellPagesId(s: ShellPanelState, endpoint: Endpoint | null): string | null {
  const shell = s.panel ?? s.adopted;
  return shell && shell.endpoint === endpoint ? shell.tabId : null;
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
 * What the window does next for the panel's shell, given the core it talks to and the tabs that core lists; null for nothing.
 * For `handedOver` the window first moves what is the shell's to the tab. LiveApp and the tests both run this.
 */
export function nextStep(s: ShellPanelState, endpoint: Endpoint | null, infos: SessionInfo[]): ShellPanelAction | null {
  if (s.adopted) {
    const { tabId } = s.adopted;
    if (s.adopted.endpoint !== endpoint) return { type: "coreReplaced" };
    if (infos.some((i) => i.tab_id === tabId)) return { type: "handedOver", tabId };
  }
  // The core adopted the panel's shell because it runs a known agent: its tab is listed, so treat it like "Open as a session".
  const listed = handedOff(s.panel?.endpoint === endpoint ? s.panel.tabId : undefined, s.adopted?.tabId, infos);
  return listed !== null && endpoint ? { type: "adopted", endpoint, tabId: listed } : null;
}

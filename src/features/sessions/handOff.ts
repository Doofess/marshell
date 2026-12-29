import type { Endpoint } from "../../generated/Endpoint";
import type { SessionInfo } from "../../generated/SessionInfo";

/** The shell the panel draws. `cwd` is the full folder the core chose; `profileName` is the running shell's, for the header. */
export type PanelShell = { endpoint: Endpoint; tabId: string; cwd: string; profileName?: string };

export type ShellPanelState = {
  panel: PanelShell | null;
  /** The shell the core has turned into a tab, waiting to be listed so the window can show it. */
  adopted: { endpoint: Endpoint; tabId: string } | null;
  /** The tabs already handed over. The core never gives an id out again. */
  done: readonly string[];
};

export const NO_SHELL: ShellPanelState = { panel: null, adopted: null, done: [] };

export type ShellPanelAction =
  | { type: "started"; shell: PanelShell }
  /** The core turned this shell into a tab: the answer to "Open as a session", or the list's event (`handedOff`). */
  | { type: "adopted"; endpoint: Endpoint; tabId: string }
  | { type: "handedOver"; tabId: string }
  /** The shell ended, or the core answered that the panel has none. */
  | { type: "dropped"; tabId: string }
  /** The core was replaced, so what it adopted won't be listed. */
  | { type: "forget" };

// The event and the answer both say a shell was adopted, in either order, and the second may arrive after the panel has its
// next shell (#752). So a tab is handed over once, and the panel is only ever emptied of the tab that is named: an unnamed
// clear drops the next shell, and the panel stays empty.
export function shellPanelReducer(s: ShellPanelState, a: ShellPanelAction): ShellPanelState {
  switch (a.type) {
    case "started":
      return { ...s, panel: a.shell };
    case "adopted":
      return s.done.includes(a.tabId) ? s : { ...s, adopted: { endpoint: a.endpoint, tabId: a.tabId } };
    case "handedOver":
      return { panel: s.panel?.tabId === a.tabId ? null : s.panel, adopted: null, done: [...s.done, a.tabId] };
    case "dropped":
      return s.panel?.tabId === a.tabId ? { ...s, panel: null } : s;
    case "forget":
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

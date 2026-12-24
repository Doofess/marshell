/**
 * What the shell panel asks the core for: the focused tab's folder and id, the default folder (null), or nothing yet. The core starts a
 * fresh panel in that tab's current directory, and else in the folder. `ready` is the window settled and loaded; the panel being shown
 * or not does not matter.
 */
export function shellPanelAsk(i: {
  ready: boolean;
  sessions: number;
  focused: { tab_id: string; cwd: string } | undefined;
}): { cwd: string | null; tabId?: string } | null {
  if (!i.ready) return null;
  if (i.focused !== undefined) return { cwd: i.focused.cwd, tabId: i.focused.tab_id };
  // Sessions exist but none is focused yet: wait for its folder rather than jump to the default folder.
  if (i.sessions === 0) return { cwd: null };
  return null;
}

/** The pane's key for the shell panel's tab set (`SHELL_OWNER` in crates/core/src/layout.rs). */
export const SHELL_OWNER = "shell";
/** Whose tabs the pane shows: `key` keys the pane state, `tabId` is the core's tab (null while the panel's shell isn't there). */
export type PaneOwner = { key: string; tabId: string | null; shell: boolean };

/** The selected tab, whatever has the keyboard; with no tab open, the Sidebar Shell (#491). */
export function paneOwner(i: { focusedId: string | undefined; panelTabId: string | undefined }): PaneOwner {
  if (i.focusedId === undefined) return { key: SHELL_OWNER, tabId: i.panelTabId ?? null, shell: true };
  return { key: i.focusedId, tabId: i.focusedId, shell: false };
}

/** The pane key a core tab id is under: the shell's while it is the panel's shell, else the id itself. */
export function ownerKeyOf(tabId: string, panelTabId: string | undefined): string {
  return panelTabId !== undefined && tabId === panelTabId ? SHELL_OWNER : tabId;
}

/** A tab's key for pages and the tab maps: a shell's id (`shellPagesId`, sessions/handOff.ts) stands in for the shell's key; with none, `shell/<tab>`. */
export function ownerPageKey(key: string, paneTab: string, panelTabId: string | undefined): string {
  return `${key === SHELL_OWNER && panelTabId !== undefined ? panelTabId : key}/${paneTab}`;
}

/** `set` with `from` replaced by `to` (for the sessions told of the tab limit); the same set when `from` isn't in it. */
export function renamed(set: ReadonlySet<string>, from: string, to: string): ReadonlySet<string> {
  if (!set.has(from)) return set;
  return new Set([...set].map((k) => (k === from ? to : k)));
}

/** Where the shell's tabs deliver: the panel, through the clipboard (it has no prompt line). The name starts the lines that use it. */
export const SHELL_DELIVERY: { name: string; via: "clipboard" } = { name: "The Sidebar Shell", via: "clipboard" };

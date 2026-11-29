import type { NavContext, NavLayout } from "./types";

/**
 * A window as the navigation layer sees it: a top bar (brand, palette, sidebar button), a sidebar with five sessions
 * (ids tab-1, tab-2, tab-3, tab-5, tab-6), and four panes in a 2 by 2 grid. Used by the tests and the stories.
 */
export const GRID_LAYOUT: NavLayout = [
  { target: { kind: "top", id: "brand" }, rect: { x: 0, y: 0, w: 120, h: 40 } },
  { target: { kind: "top", id: "palette" }, rect: { x: 130, y: 0, w: 140, h: 40 } },
  { target: { kind: "top", id: "sidebar" }, rect: { x: 800, y: 0, w: 60, h: 40 } },
  ...[1, 2, 3, 5, 6].map((n, i) => ({ target: { kind: "row" as const, id: `tab-${n}` }, rect: { x: 0, y: 40 + i * 56, w: 288, h: 56 } })),
  { target: { kind: "pane", index: 0 }, rect: { x: 288, y: 40, w: 300, h: 300 } },
  { target: { kind: "pane", index: 1 }, rect: { x: 588, y: 40, w: 300, h: 300 } },
  { target: { kind: "pane", index: 2 }, rect: { x: 288, y: 340, w: 300, h: 300 } },
  { target: { kind: "pane", index: 3 }, rect: { x: 588, y: 340, w: 300, h: 300 } },
];

/** The same window with the three panel buttons at the right of the top bar. Apart from GRID_LAYOUT: an extra target changes where arrows land at its edges. */
export const GRID_WITH_PANEL_BUTTONS: NavLayout = [
  ...GRID_LAYOUT,
  { target: { kind: "top", id: "panel-browser" }, rect: { x: 880, y: 0, w: 60, h: 40 } },
  { target: { kind: "top", id: "panel-files" }, rect: { x: 950, y: 0, w: 60, h: 40 } },
  { target: { kind: "top", id: "panel-changes" }, rect: { x: 1020, y: 0, w: 60, h: 40 } },
];

export const NAMES: Record<string, string> = { "tab-1": "billing", "tab-2": "infra", "tab-3": "api-server", "tab-5": "docs-site", "tab-6": "scratch", "tab-7": "PowerShell" };

/** Terminals tab-1, tab-2, tab-3 and tab-6 are on screen in slots 0 to 3; tab-5 is only in the sidebar. */
export const GRID_CONTEXT: NavContext = { panes: ["tab-1", "tab-2", "tab-3", "tab-6"], layout: GRID_LAYOUT, names: NAMES };

import type { ViewReport } from "../../lib/api/ui";
import type { PaneMode } from "../window/paneLayout";

/**
 * Everything drawn over the window that the report has to tell apart. The first six cover the whole window (Settings, the Departures
 * board, the Doctor, Instructions, the Review sheet, onboarding) and hide both terminals. The others leave a terminal's last line
 * drawn underneath, so they never hide it: a dimmed sheet or a small dialog, the command palette, a menu, the launcher, the
 * shortcuts sheet, and the request drawer (which covers only the window's right side).
 */
export type Layer =
  | "settings"
  | "departures"
  | "doctor"
  | "instructions"
  | "review"
  | "onboarding"
  | "palette"
  | "menu"
  | "launcher"
  | "shortcuts"
  | "dialog"
  | "drawer";

const HIDING: ReadonlySet<Layer> = new Set(["settings", "departures", "doctor", "instructions", "review", "onboarding"]);

/** The window's state, as far as what it draws goes. */
export type OnScreenFacts = {
  /** What the main area shows: the terminals, or History. */
  mainView: "sessions" | "history";
  /** The layers open over the window now. A layer left out of the list is not open. */
  layers: readonly Layer[];
  /** How the side pane sits: "cover" (a narrow window, or an expanded panel) takes the main area's place. */
  paneMode: PaneMode;
  /** The terminal the main area would draw, and whether it shows its last line (null: it has no terminal drawn). */
  selected: string | null;
  selectedAtLastLine: boolean | null;
  /** The shell panel's terminal, and whether it shows its last line (null: the panel isn't drawn open). */
  panel: string | null;
  panelAtLastLine: boolean | null;
  windowFocused: boolean;
};

/** Whether something hides the whole main area: a full-window sheet, History, or a side pane covering it. */
export function mainAreaHidden(f: Pick<OnScreenFacts, "mainView" | "layers" | "paneMode">): boolean {
  return f.layers.some((l) => HIDING.has(l)) || f.mainView !== "sessions" || f.paneMode === "cover";
}

/**
 * What the window tells the core it shows. `visible_tabs` are the terminals drawn at their last line with nothing hiding them: the
 * main area's and the shell panel's, whatever the window's focus (the core counts them only while it has focus). `main_tab` is the
 * terminal the main area draws whatever its scroll, or null while something hides the main area, so Mark unread's hold can tell
 * "another view and back" from a scroll. Peek and `marshell send` never take part: they draw no terminal in the app.
 */
export function onScreenReport(f: OnScreenFacts): ViewReport {
  const windowHidden = f.layers.some((l) => HIDING.has(l));
  const main = mainAreaHidden(f) ? null : f.selected;
  const visible: string[] = [];
  if (main !== null && f.selectedAtLastLine === true) visible.push(main);
  if (!windowHidden && f.panel !== null && f.panelAtLastLine === true) visible.push(f.panel);
  return { window_focused: f.windowFocused, visible_tabs: visible, main_tab: main };
}

/**
 * The selected terminal when the core counts it seen: it is in the report's `visible_tabs` (drawn at its last line, nothing hiding
 * it), else null. Next unread skips only this one: a terminal scrolled up, or under Settings, keeps its unread cycle and may be picked.
 * The window's focus is left out: a key press or the palette is a focused window's.
 */
export function selectedOnScreen(f: OnScreenFacts): string | null {
  if (f.selected === null) return null;
  return onScreenReport({ ...f, windowFocused: true }).visible_tabs.includes(f.selected) ? f.selected : null;
}

import type { Endpoint } from "../../generated/Endpoint";
import { api } from "./client";

/** What the window tells the core about itself, so it can tell a banner worth showing from one the person is already looking at. */
export type ViewReport = {
  window_focused: boolean;
  /** The terminals drawn at their last line with nothing hiding them: the main area's and the shell panel's. */
  visible_tabs: string[];
  /** The terminal the main area draws, whatever its scroll; null while something hides the main area. */
  main_tab: string | null;
  /** The selected tab, also while something hides the main area; left out with none selected. */
  selected_tab?: string;
};

export const ui = {
  /** Reports whether the window has focus and which sessions are on screen. */
  putView: (ep: Endpoint, report: ViewReport) => api<void>(ep, "PUT", "/v1/ui/view", report),
};

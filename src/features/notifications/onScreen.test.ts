import { describe, expect, it } from "vitest";
import { mainAreaHidden, onScreenReport, selectedOnScreen, type Layer, type OnScreenFacts } from "./onScreen";

/** A window showing terminal "a" in the main area at its last line, with a shell panel "p" drawn at its last line. */
const base: OnScreenFacts = {
  mainView: "sessions",
  layers: [],
  paneMode: "hidden",
  selected: "a",
  selectedAtLastLine: true,
  panel: "p",
  panelAtLastLine: true,
  windowFocused: true,
};
const report = (over: Partial<OnScreenFacts> = {}) => onScreenReport({ ...base, ...over });

describe("the main-area terminal", () => {
  it("is on screen at its last line, in a focused window, and is the main tab", () => {
    expect(report({ panel: null })).toEqual({ window_focused: true, visible_tabs: ["a"], main_tab: "a", selected_tab: "a" });
  });

  it("is the main tab but not on screen while scrolled up", () => {
    expect(report({ selectedAtLastLine: false, panel: null })).toEqual({ window_focused: true, visible_tabs: [], main_tab: "a", selected_tab: "a" });
  });

  it("is not on screen with no terminal behind it, and still the main tab", () => {
    expect(report({ selectedAtLastLine: null, panel: null })).toEqual({ window_focused: true, visible_tabs: [], main_tab: "a", selected_tab: "a" });
  });

  it("is named with the window unfocused, and the report says so", () => {
    expect(report({ windowFocused: false, panel: null })).toEqual({ window_focused: false, visible_tabs: ["a"], main_tab: "a", selected_tab: "a" });
  });

  it("is nothing when no terminal is selected", () => {
    expect(report({ selected: null, selectedAtLastLine: null, panel: null })).toEqual({ window_focused: true, visible_tabs: [], main_tab: null });
  });
});

describe("what hides the main-area terminal", () => {
  it.each<Layer>(["settings", "departures", "instructions", "review", "onboarding"])("%s hides it", (layer) => {
    expect(report({ layers: [layer], panel: null })).toEqual({ window_focused: true, visible_tabs: [], main_tab: null, selected_tab: "a" });
  });

  it("History hides it", () => {
    expect(report({ mainView: "history", panel: null })).toEqual({ window_focused: true, visible_tabs: [], main_tab: null, selected_tab: "a" });
  });

  it.each(["cover"] as const)("a side pane in %s mode hides it (an expanded panel, or a narrow window)", (paneMode) => {
    expect(report({ paneMode, panel: null })).toEqual({ window_focused: true, visible_tabs: [], main_tab: null, selected_tab: "a" });
  });

  it.each(["hidden", "beside", "fill"] as const)("a side pane in %s mode leaves it", (paneMode) => {
    expect(report({ paneMode, panel: null })).toEqual({ window_focused: true, visible_tabs: ["a"], main_tab: "a", selected_tab: "a" });
  });

  it.each<Layer>(["palette", "menu", "launcher", "shortcuts", "dialog", "drawer"])("%s leaves it", (layer) => {
    expect(report({ layers: [layer], panel: null })).toEqual({ window_focused: true, visible_tabs: ["a"], main_tab: "a", selected_tab: "a" });
  });

  it("a hiding layer among the harmless ones still hides it", () => {
    expect(report({ layers: ["palette", "settings", "drawer"], panel: null }).visible_tabs).toEqual([]);
  });
});

describe("the selected tab (#800)", () => {
  it("is named beside the main tab, whatever its scroll and the window's focus", () => {
    expect(report().selected_tab).toBe("a");
    expect(report({ selectedAtLastLine: false, windowFocused: false }).selected_tab).toBe("a");
  });

  it("is named whatever covers the main area, where there is no main tab", () => {
    const covers: Partial<OnScreenFacts>[] = [
      { paneMode: "cover" },
      { mainView: "history" },
      ...(["settings", "departures", "instructions", "review", "onboarding"] as const).map((layer) => ({ layers: [layer] })),
    ];
    for (const cover of covers) {
      const { main_tab, selected_tab } = report({ ...cover, selected: "b" });
      expect({ main_tab, selected_tab }).toEqual({ main_tab: null, selected_tab: "b" });
    }
  });

  it("is left out when nothing is selected, and never the shell panel's", () => {
    expect(report({ selected: null, selectedAtLastLine: null })).not.toHaveProperty("selected_tab");
  });
});

describe("whether anything hides the main area (mainAreaHidden)", () => {
  // A tab's Resume bar is under its terminal: a press that needs the bar seen asks this (#541).
  it("is true under History, a side pane covering the terminals and a full-window sheet", () => {
    expect(mainAreaHidden({ ...base, mainView: "history" })).toBe(true);
    expect(mainAreaHidden({ ...base, paneMode: "cover" })).toBe(true);
    for (const layer of ["settings", "departures", "instructions", "review", "onboarding"] as const) expect(mainAreaHidden({ ...base, layers: [layer] })).toBe(true);
  });

  it("is false with the pane beside, or under a layer that leaves the terminal drawn", () => {
    expect(mainAreaHidden({ ...base, paneMode: "beside" })).toBe(false);
    expect(mainAreaHidden({ ...base, layers: ["palette", "menu", "launcher", "shortcuts", "dialog", "drawer"] })).toBe(false);
    // A scrolled-up terminal still has its bar under it.
    const scrolled: OnScreenFacts = { ...base, selectedAtLastLine: false };
    expect(mainAreaHidden(scrolled)).toBe(false);
  });
});

describe("the shell panel's terminal", () => {
  it("counts beside the main one while drawn at its last line", () => {
    expect(report()).toEqual({ window_focused: true, visible_tabs: ["a", "p"], main_tab: "a", selected_tab: "a" });
  });

  it("counts with no terminal in the main area", () => {
    expect(report({ selected: null, selectedAtLastLine: null }).visible_tabs).toEqual(["p"]);
  });

  it("does not count while scrolled up, or when it has no terminal drawn", () => {
    expect(report({ panelAtLastLine: false }).visible_tabs).toEqual(["a"]);
    expect(report({ panelAtLastLine: null }).visible_tabs).toEqual(["a"]);
  });

  it("is never the main tab", () => {
    expect(report({ selected: null, selectedAtLastLine: null }).main_tab).toBeNull();
  });

  it.each<Layer>(["settings", "departures", "instructions", "review", "onboarding"])("%s hides it too", (layer) => {
    expect(report({ layers: [layer] }).visible_tabs).toEqual([]);
  });

  it("stays under History and a covering side pane, which cover only the main area", () => {
    expect(report({ mainView: "history" })).toEqual({ window_focused: true, visible_tabs: ["p"], main_tab: null, selected_tab: "a" });
    expect(report({ paneMode: "cover" })).toEqual({ window_focused: true, visible_tabs: ["p"], main_tab: null, selected_tab: "a" });
  });

  it("stays under the harmless layers", () => {
    expect(report({ layers: ["palette", "launcher", "shortcuts", "dialog", "menu", "drawer"] }).visible_tabs).toEqual(["a", "p"]);
  });
});

describe("the selected terminal Next unread skips (selectedOnScreen)", () => {
  const shown = (over: Partial<OnScreenFacts> = {}) => selectedOnScreen({ ...base, ...over });

  it("is the selected terminal while it is drawn at its last line", () => {
    expect(shown()).toBe("a");
  });

  it("is none while it is scrolled up, or has no terminal drawn", () => {
    expect(shown({ selectedAtLastLine: false })).toBeNull();
    expect(shown({ selectedAtLastLine: null })).toBeNull();
  });

  it.each<Layer>(["settings", "departures", "instructions", "review", "onboarding"])("is none under %s", (layer) => {
    expect(shown({ layers: [layer] })).toBeNull();
  });

  it("is none under History and a covering side pane", () => {
    expect(shown({ mainView: "history" })).toBeNull();
    expect(shown({ paneMode: "cover" })).toBeNull();
  });

  it("stays under the harmless layers, and in an unfocused window (the key press brings the focus)", () => {
    expect(shown({ layers: ["palette", "launcher", "drawer"] })).toBe("a");
    expect(shown({ windowFocused: false })).toBe("a");
  });

  it("is none with no terminal selected, and never the shell panel's", () => {
    expect(shown({ selected: null, selectedAtLastLine: null })).toBeNull();
  });
});

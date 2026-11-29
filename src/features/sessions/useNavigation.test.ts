import { readFileSync } from "node:fs";
import { afterEach, describe, expect, it } from "vitest";
import { interpretBlur } from "../../lib/navigation/keys";
import { reduce } from "../../lib/navigation/machine";
import { GRID_CONTEXT, GRID_LAYOUT, NAMES } from "../../lib/navigation/fixtures";
import { INITIAL_NAV } from "../../lib/navigation/types";
import { dispatchPage } from "../browser/pageStore";
import { claimsKey, focusKindOf, labelOf, navNames, setNavState, step, subscribeNav, topAction, topName } from "./useNavigation";

const key = (code: string, mods: { ctrl?: boolean; shift?: boolean } = { ctrl: true, shift: true }) => ({ code, key: code, ctrlKey: mods.ctrl ?? false, shiftKey: mods.shift ?? false, altKey: false, metaKey: false });

/** A stand-in for an element: `closest` and `matches` answer from the selectors it is said to match. */
const el = (matches: string[], tagName = "DIV", extra: Record<string, unknown> = {}) =>
  ({
    tagName,
    readOnly: false,
    matches: (s: string) => s.split(",").some((p) => matches.includes(p.trim())),
    closest: (s: string) => (s.split(",").some((p) => matches.includes(p.trim())) ? {} : null),
    ...extra,
  }) as unknown as Element;

afterEach(() => setNavState(INITIAL_NAV));

describe("topAction", () => {
  it("knows the two panel buttons, as well as the palette, sidebar and launcher", () => {
    for (const id of ["palette", "launcher", "sidebar", "panel-browser", "panel-files", "panel-changes"]) expect(topAction(id), id).toBe(id);
    expect(topAction("pane")).toBeNull();
    expect(topAction("nothing")).toBeNull();
  });
  it("names a panel's button for the cursor's hint", () => {
    expect(topName("panel-browser")).toBe("Browser");
    expect(topName("panel-files")).toBe("Files");
    expect(topName("panel-changes")).toBe("Changes");
  });
});

describe("labelOf", () => {
  it("the cursor's hint on a panel is its name", () => {
    const ctx = { ...GRID_CONTEXT, side: [{ id: "browser", name: "Browser" }, { id: "files", name: "Files" }] };
    expect(labelOf({ kind: "side", panel: "browser" }, ctx, {})).toBe("Browser");
    expect(labelOf({ kind: "side", panel: "files" }, ctx, {})).toBe("Files");
  });
  it("a row is named by its label, or Terminal when there is none", () => {
    const ctx = { panes: [null], layout: [], names: { "tab-a": "billing · api" } };
    const drawn = { "tab-a": "billing · api" };
    expect(labelOf({ kind: "row", id: "tab-a" }, ctx, drawn)).toBe("billing · api");
    expect(labelOf({ kind: "row", id: "tab-z" }, ctx, drawn)).toBe("Terminal");
    expect(labelOf({ kind: "pane", index: 0 }, { ...ctx, panes: ["tab-a"] }, drawn)).toBe("billing · api");
  });
  it("the hint draws a repeated name without its place, which only the receipts say", () => {
    const pwsh = { project: "billing", name: "pwsh" };
    const { spoken, drawn } = navNames([{ ...pwsh, id: "a", twin: { index: 1, of: 2 } }, { ...pwsh, id: "b", twin: { index: 2, of: 2 } }, { project: "", name: "api", id: "c" }]);
    expect(spoken).toEqual({ a: "billing · pwsh, 1 of 2", b: "billing · pwsh, 2 of 2", c: "api" });
    expect(drawn).toEqual({ a: "billing · pwsh", b: "billing · pwsh", c: "api" });
    const ctx = { panes: ["b"], layout: [], names: spoken };
    expect(labelOf({ kind: "row", id: "b" }, ctx, drawn)).toBe("billing · pwsh");
    expect(labelOf({ kind: "pane", index: 0 }, ctx, drawn)).toBe("billing · pwsh");
  });
});

describe("focusKindOf", () => {
  it("is a terminal inside xterm, a text box for an input, a control for a button, and nothing for null", () => {
    expect(focusKindOf(el([".xterm"], "TEXTAREA"))).toBe("terminal");
    expect(focusKindOf(el([], "INPUT"))).toBe("editable");
    expect(focusKindOf(el(["button"], "BUTTON"))).toBe("control");
    expect(focusKindOf(el([], "DIV"))).toBe("none");
    expect(focusKindOf(null)).toBe("none");
  });

  it("is a text box in the editor, whose text is an editable element and no input: Esc, Tab and the word-selecting chords stay its own", () => {
    expect(focusKindOf(el([], "DIV", { isContentEditable: true }))).toBe("editable");
    expect(focusKindOf(el([], "DIV", { isContentEditable: false }))).toBe("none");
  });

  it("is a control on a select or a details summary, so Tab moves on from them instead of selecting a terminal", () => {
    expect(focusKindOf(el(["select"], "SELECT"))).toBe("control");
    expect(focusKindOf(el(["summary"], "SUMMARY"))).toBe("control");
  });

  it("is a control, in the side pane and not in a terminal, while a page has the keyboard, wherever document.activeElement says", () => {
    dispatchPage({ type: "opening", key: "s/p" });
    dispatchPage({ type: "focus", key: "s/p", focused: true });
    try {
      expect(focusKindOf(el([".xterm"], "TEXTAREA"))).toBe("control");
      expect(focusKindOf(null)).toBe("control");
    } finally {
      dispatchPage({ type: "gone" });
    }
    expect(focusKindOf(el([".xterm"], "TEXTAREA"))).toBe("terminal");
  });
});

describe("navigation state changes", () => {
  it("tells a subscriber when the state is replaced, and stops after it unsubscribes", () => {
    let calls = 0;
    const stop = subscribeNav(() => calls++);
    setNavState({ ...INITIAL_NAV, engaged: true });
    expect(calls).toBe(1);
    stop();
    setNavState(INITIAL_NAV);
    expect(calls).toBe(1);
  });
});

describe("claimsKey", () => {
  it("leaves Ctrl+Shift+arrow to the terminal until a Tab has started navigation", () => {
    expect(claimsKey(key("ArrowLeft"), "windows", "terminal")).toBe(false);
    const down = reduce(INITIAL_NAV, { type: "modifier-down" }, GRID_CONTEXT).state;
    setNavState(reduce(down, { type: "tab" }, GRID_CONTEXT).state);
    expect(claimsKey(key("ArrowLeft"), "windows", "terminal")).toBe(true);
  });
  it("takes Ctrl+Shift+Backspace anywhere", () => {
    for (const focus of ["terminal", "editable", "control", "none"] as const) expect(claimsKey(key("Backspace"), "windows", focus), focus).toBe(true);
  });
  it("never takes a plain key from the terminal", () => {
    expect(claimsKey(key("Tab", {}), "windows", "terminal")).toBe(false);
    expect(claimsKey(key("ArrowLeft", {}), "windows", "terminal")).toBe(false);
  });
});

describe("the terminal", () => {
  it("lets a claimed chord through to the window instead of typing it", () => {
    const src = readFileSync(new URL("../terminal/TerminalView.tsx", import.meta.url), "utf8");
    expect(src).toMatch(/claimsKey\(e, osOfPlatform\(endpoint\.platform\), "terminal"\)\) return false/);
  });
});

describe("step", () => {
  it("cancels the cursor when the window loses focus mid-hold: nothing is selected or brought into view", () => {
    const ctx = { ...GRID_CONTEXT, layout: GRID_LAYOUT };
    // Tab selects the first terminal (slot 0); the arrow leaves it for its own row.
    const held = step(INITIAL_NAV, [{ type: "modifier-down" }, { type: "tab" }, { type: "arrow", dir: "left" }], ctx);
    expect(held.state.cursor?.kind).toBe("row");
    const blurred = step(held.state, interpretBlur(held.state), ctx);
    expect(blurred.effects.some((e) => e.type === "bring-into-view" || e.type === "select-pane")).toBe(false);
    expect(blurred.effects).toContainEqual({ type: "announce", text: "Cancelled" });
    expect(blurred.state.held).toBe(false);
  });
  it("brings a session that is not on screen into the selected pane on release", () => {
    const layout = [...GRID_LAYOUT.filter((l) => l.target.kind !== "pane"), { target: { kind: "row" as const, id: "tab-7" }, rect: { x: 0, y: 320, w: 288, h: 56 } }];
    const ctx = { panes: ["tab-3", "tab-5"], layout, names: NAMES };
    const r = step({ ...INITIAL_NAV, selectedPane: 1, held: true, engaged: true, cursor: { kind: "row", id: "tab-7" } }, [{ type: "modifier-up" }], ctx);
    expect(r.effects).toContainEqual({ type: "bring-into-view", id: "tab-7", pane: 1 });
  });
});

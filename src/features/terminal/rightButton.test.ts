import { readFileSync } from "node:fs";
import { describe, expect, it, vi } from "vitest";
import { at, CLAUDE, mouseTerminal } from "./mouseFixtures";
import { holdRightButton } from "./rightButton";

const RIGHT = { button: 2, buttons: 2 };
const RIGHT_UP = { button: 2, buttons: 0 };

/** A terminal whose right button is StackADE's. */
async function held(modes = CLAUDE) {
  const t = await mouseTerminal(modes);
  holdRightButton(t.term, "windows", t.element as unknown as HTMLElement, t.screen as unknown as HTMLElement);
  return t;
}

describe("the right button in a program that reads the mouse", () => {
  it("is needed: xterm alone reports its press, drag and release, on which Claude Code pastes", async () => {
    const { screen, reports } = await mouseTerminal(CLAUDE);
    screen.fire("mousedown", { ...at(4), ...RIGHT });
    screen.fire("mousemove", { ...at(5), buttons: 2 });
    screen.fire("mouseup", { ...at(5), ...RIGHT_UP });
    expect(reports, "xterm changed: if it now keeps the right button from the program itself, delete holdRightButton").toEqual(["\x1b[<2;5;1M", "\x1b[<34;6;1M", "\x1b[<2;6;1m"]);
  });

  it("reports neither the press, the drag nor the release, and the terminal takes the keyboard", async () => {
    const { screen, focus, reports } = await held();
    const prevented = screen.fire("mousedown", { ...at(4), ...RIGHT });
    screen.fire("mousemove", { ...at(5), buttons: 2 });
    screen.fire("mouseup", { ...at(5), ...RIGHT_UP });
    expect(reports).toEqual([]);
    expect(prevented).toBe(true);
    expect(focus).toHaveBeenCalledTimes(1);
  });

  it("reports none of a right-click beside the cells, in the padding or under the last row", async () => {
    const { element, gutter, focus, reports } = await held();
    for (const place of [element, gutter]) {
      place.fire("mousedown", { ...at(0, 9), ...RIGHT });
      place.fire("mouseup", { ...at(0, 9), ...RIGHT_UP });
    }
    expect(reports).toEqual([]);
    expect(focus).toHaveBeenCalledTimes(2);
  });

  it("reports only the left button when the right one is pressed and released during a left drag", async () => {
    const { screen, reports } = await held();
    screen.fire("mousedown", { ...at(4), button: 0, buttons: 1 });
    screen.fire("mousedown", { ...at(4), button: 2, buttons: 3 });
    screen.fire("mousemove", { ...at(5), buttons: 3 });
    screen.fire("mouseup", { ...at(5), button: 2, buttons: 1 });
    screen.fire("mousemove", { ...at(6), buttons: 1 });
    screen.fire("mouseup", { ...at(6), button: 0 });
    expect(reports).toEqual(["\x1b[<0;5;1M", "\x1b[<32;6;1M", "\x1b[<32;7;1M", "\x1b[<0;7;1m"]);
  });

  it("reports no drag of the right button that outlasts the left one, and nothing of a later press elsewhere", async () => {
    const { screen, outside, reports } = await held();
    screen.fire("mousedown", { ...at(4), button: 0, buttons: 1 });
    screen.fire("mousedown", { ...at(4), button: 2, buttons: 3 });
    screen.fire("mouseup", { ...at(4), button: 0, buttons: 2 });
    screen.fire("mousemove", { ...at(5), buttons: 2 });
    screen.fire("mouseup", { ...at(5), ...RIGHT_UP });
    expect(reports.splice(0)).toEqual(["\x1b[<0;5;1M", "\x1b[<0;5;1m"]);
    // xterm listens on the document until no button is left: it must have let go, or it reports a drag in the sidebar.
    outside.fire("mousedown", { ...at(0), button: 0, buttons: 1 });
    outside.fire("mousemove", { ...at(1), buttons: 1 });
    outside.fire("mouseup", { ...at(1), button: 0 });
    expect(reports).toEqual([]);
  });

  it.each([
    ["left", 0, 1],
    ["middle", 1, 4],
  ])("reports the press, the drag and the release of the %s button pressed while the right one is down", async (_name, button, bit) => {
    const { screen, outside, reports } = await held();
    screen.fire("mousedown", { ...at(4), ...RIGHT });
    screen.fire("mousedown", { ...at(4), button, buttons: 2 | bit });
    screen.fire("mousemove", { ...at(5), buttons: 2 | bit });
    screen.fire("mouseup", { ...at(5), button, buttons: 2 });
    screen.fire("mousemove", { ...at(6), buttons: 2 });
    screen.fire("mouseup", { ...at(6), ...RIGHT_UP });
    expect(reports.splice(0)).toEqual([`\x1b[<${button};5;1M`, `\x1b[<${32 + button};6;1M`, `\x1b[<${button};6;1m`]);
    outside.fire("mouseup", { ...at(1), button });
    expect(reports).toEqual([]);
  });

  it("reports no right release on its own after the menu swallowed the left one's", async () => {
    const { screen, reports } = await held();
    screen.fire("mousedown", { ...at(4), button: 0, buttons: 1 });
    reports.splice(0);
    screen.fire("mousedown", { ...at(4), ...RIGHT });
    screen.fire("mousemove", { ...at(5), buttons: 2 });
    screen.fire("mouseup", { ...at(5), ...RIGHT_UP });
    expect(reports).toEqual([]);
  });

  it.each([
    ["presses only (9)", "\x1b[?9h"],
    ["buttons (1000)", "\x1b[?1000h"],
    ["buttons and drags (1002)", "\x1b[?1002h"],
    ["any motion (1003)", "\x1b[?1003h"],
  ])("reports nothing of it in the mode for %s, in either encoding", async (_name, mode) => {
    for (const encoding of ["", "\x1b[?1006h"]) {
      const { screen, reports } = await held(mode + encoding);
      screen.fire("mousedown", { ...at(4), ...RIGHT });
      screen.fire("mousemove", { ...at(5), buttons: 2 });
      screen.fire("mouseup", { ...at(5), ...RIGHT_UP });
      expect(reports).toEqual([]);
    }
  });

  it("reports nothing when the program turns the mouse on or off while the button is down", async () => {
    const { screen, reports, write } = await held("");
    screen.fire("mousedown", { ...at(4), ...RIGHT });
    await write(CLAUDE);
    screen.fire("mousemove", { ...at(5), buttons: 2 });
    screen.fire("mouseup", { ...at(5), ...RIGHT_UP });
    screen.fire("mousedown", { ...at(4), ...RIGHT });
    await write("\x1b[?1003l\x1b[?1002l\x1b[?1000l");
    screen.fire("mouseup", { ...at(4), ...RIGHT_UP });
    expect(reports).toEqual([]);
  });

  it("leaves the left and middle buttons and their drags as they were", async () => {
    const plain = await mouseTerminal(CLAUDE);
    const ours = await held();
    for (const { screen, gutter } of [plain, ours]) {
      for (const [button, bit] of [[0, 1], [1, 4]] as const) {
        screen.fire("mousemove", at(3));
        screen.fire("mousedown", { ...at(4), button, buttons: bit });
        screen.fire("mousemove", { ...at(5), buttons: bit });
        screen.fire("mouseup", { ...at(5), button });
        gutter.fire("mousedown", { ...at(0, 9), button, buttons: bit });
        gutter.fire("mouseup", { ...at(0, 9), button });
      }
    }
    expect(plain.reports).toHaveLength(12);
    expect(ours.reports).toEqual(plain.reports);
  });

  it("keeps the right button's release from the document only while xterm listens there", async () => {
    const { doc, screen, outside, write } = await held();
    const heard = vi.fn();
    doc.addEventListener("mouseup", (e) => heard(e.button));
    outside.fire("mouseup", RIGHT_UP);
    screen.fire("mousedown", { ...at(4), button: 0, buttons: 1 });
    screen.fire("mouseup", { ...at(4), button: 0 });
    outside.fire("mouseup", RIGHT_UP);
    // A press with Shift is xterm's own selection, which ends on any release.
    screen.fire("mousedown", { ...at(4), button: 0, buttons: 1, shiftKey: true });
    outside.fire("mouseup", { button: 2, buttons: 1 });
    screen.fire("mouseup", { ...at(4), button: 0, shiftKey: true });
    // The program leaves in the middle of a click.
    screen.fire("mousedown", { ...at(4), button: 0, buttons: 1 });
    await write("\x1b[?1003l\x1b[?1002l\x1b[?1000l");
    outside.fire("mouseup", RIGHT_UP);
    expect(heard.mock.calls.flat()).toEqual([2, 0, 2, 2, 0, 2]);
  });

  it("leaves the press to xterm where no program reads the mouse", async () => {
    const { doc, screen, focus } = await held("");
    const heard = vi.fn();
    doc.addEventListener("mousedown", heard);
    screen.fire("mousedown", { ...at(4), ...RIGHT });
    expect(heard).toHaveBeenCalledTimes(1);
    // Once, by xterm itself.
    expect(focus).toHaveBeenCalledTimes(1);
  });
});

describe("the right-click menu in a program that reads the mouse", () => {
  /** A right-click with `selected` as the terminal's selection, up to the menu's event. */
  async function rightClick(t: Awaited<ReturnType<typeof mouseTerminal>>, selected: string) {
    await t.select(selected);
    t.screen.fire("mousedown", { ...at(4), ...RIGHT });
    t.screen.fire("mouseup", { ...at(4), ...RIGHT_UP });
    const prevented = t.screen.fire("contextmenu", { ...at(4), button: 2, clientX: 40, clientY: 10 });
    return { prevented, copies: t.textarea.value, focused: t.focus.mock.calls.length, place: t.textarea.style };
  }

  it("is needed: the report clears the selection, so the menu has nothing to copy", async () => {
    expect((await rightClick(await mouseTerminal(CLAUDE), "some words")).copies).toBe("");
  });

  it("opens as it does where none reads it: over xterm's focused text field, with the selection to copy", async () => {
    const without = await rightClick(await mouseTerminal(""), "some words");
    expect(without).toMatchObject({ prevented: false, copies: "some words", focused: 2, place: { left: "30px", top: "0px" } });
    expect(await rightClick(await held(), "some words")).toEqual(without);
  });

  it("pastes once, through its own Paste", async () => {
    const t = await held();
    await rightClick(t, "");
    expect(t.reports).toEqual([]);
    t.textarea.fire("paste", { clipboardData: { getData: () => "pasted" } });
    expect(t.reports).toEqual(["pasted"]);
  });
});

// No DOM here, so TerminalView's effect never runs; the source is checked instead.
describe("TerminalView: the right button", () => {
  const src = readFileSync(new URL("./TerminalView.tsx", import.meta.url), "utf8");
  it("is held from xterm's element and its screen, once xterm listens there", () => {
    expect(src).toMatch(/holdRightButton\(term, endpoint\.platform, term\.element, screen\)/);
    expect(src.indexOf("holdRightButton(term")).toBeGreaterThan(src.indexOf("term.open(el)"));
  });
});

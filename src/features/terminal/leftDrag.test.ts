import { readFileSync } from "node:fs";
import type { ILink, ILinkProvider } from "@xterm/xterm";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Endpoint } from "../../generated/Endpoint";
import { trackHighlight } from "./highlight";
import { holdLeftDrag } from "./leftDrag";
import { holdLinkClicks } from "./linkClick";
import { at, CLAUDE, mouseTerminal } from "./mouseFixtures";
import { holdRightButton } from "./rightButton";
import { copyKey } from "./terminalKeys";

// Never the real clipboard: the app's command, which Windows copies through, is a stand-in.
const written = vi.hoisted(() => vi.fn<(command: string, copy: { text: string }) => Promise<void>>());
vi.mock("@tauri-apps/api/core", () => ({ invoke: written }));
beforeEach(() => {
  written.mockReset().mockResolvedValue(undefined);
  vi.stubGlobal("WheelEvent", { DOM_DELTA_PIXEL: 0, DOM_DELTA_LINE: 1, DOM_DELTA_PAGE: 2 });
});
afterEach(() => vi.unstubAllGlobals());

const settled = () => new Promise<void>((done) => setTimeout(done));
const copied = () => written.mock.calls.map(([, copy]) => copy.text);

const CTRL_C = { code: "KeyC", key: "c", keyCode: 67, ctrlKey: true };
const NO_MOUSE = "\x1b[?9l\x1b[?1000l\x1b[?1002l\x1b[?1003l";

/** What a program can ask for: which events, and in which encoding. */
const MODES = [
  ["presses only (9)", "\x1b[?9h"],
  ["buttons (1000)", "\x1b[?1000h"],
  ["buttons and drags (1002)", "\x1b[?1002h"],
  ["any motion (1003)", "\x1b[?1003h"],
] as const;
const ENCODINGS = ["", "\x1b[?1006h", "\x1b[?1016h"];

/** A terminal as TerminalView makes one, with the setting off unless `on`, after its program wrote `output`. */
async function terminal(output = `some words${CLAUDE}`, { on = false, platform = "windows" as Endpoint["platform"] } = {}) {
  const t = await mouseTerminal("");
  const setting = { on };
  const element = t.element as unknown as HTMLElement;
  const screen = t.screen as unknown as HTMLElement;
  const links = holdLinkClicks(platform);
  links.attach(t.term, screen);
  holdRightButton(t.term, platform, element, screen);
  const highlight = trackHighlight(t.term, platform, element, () => setting.on, () => {});
  const stop = holdLeftDrag(t.term, platform, element, screen, () => setting.on, links.opens);
  const takes = copyKey("windows", highlight.copy);
  t.term.attachCustomKeyEventHandler((e) => !takes(e));
  await t.write(output);
  const click = (place = at(4), over: Record<string, unknown> = {}) => t.drag(place, place, over);
  return { ...t, setting, links, highlight, stop, click };
}

describe("a left drag with the setting off, in a program that reads the mouse", () => {
  it.each(MODES)("is the terminal's highlight, and the program hears nothing of it, in the mode for %s", async (_name, mode) => {
    for (const encoding of ENCODINGS) {
      const t = await terminal(`some words${mode}${encoding}`);
      t.drag(at(0), at(4));
      expect(t.term.getSelection()).toBe("some");
      expect(t.reports).toEqual([]);
    }
  });

  it("copies nothing until Ctrl+C, which copies it as it was at the release and clears it, and sends nothing", async () => {
    const t = await terminal();
    t.drag(at(0), at(4));
    await t.write("\x1b[Hother text");
    expect(copied()).toEqual([]);
    t.textarea.fire("keydown", CTRL_C);
    await settled();
    expect(copied()).toEqual(["some"]);
    expect(t.term.hasSelection()).toBe(false);
    expect(t.reports).toEqual([]);
  });

  it("starts beside the cells too", async () => {
    const t = await terminal();
    t.gutter.fire("mousedown", { ...at(0), buttons: 1 });
    t.screen.fire("mousemove", { ...at(4), buttons: 1 });
    t.screen.fire("mouseup", at(4));
    expect(t.term.getSelection()).toBe("some");
    expect(t.reports).toEqual([]);
  });

  it("is found by the menu's Copy after a right-click over it, with the pointer moving on the way there", async () => {
    const t = await terminal();
    t.drag(at(0), at(4));
    t.screen.fire("mousemove", at(2));
    t.screen.fire("mousedown", { ...at(2), button: 2, buttons: 2 });
    t.screen.fire("mouseup", { ...at(2), button: 2 });
    expect(t.screen.fire("contextmenu", { ...at(2), button: 2 })).toBe(false);
    expect(t.textarea.value).toBe("some");
    let text = "";
    t.textarea.fire("copy", { clipboardData: { setData: (_type: string, data: string) => (text = data) } });
    expect(text).toBe("some");
    expect(t.reports).toEqual([]);
  });

  it("keeps the middle button pressed during it from the program too, its release and the drag after it", async () => {
    const t = await terminal();
    t.screen.fire("mousedown", { ...at(0), buttons: 1 });
    t.screen.fire("mousemove", { ...at(4), buttons: 1 });
    expect(t.screen.fire("mousedown", { ...at(4), button: 1, buttons: 5 })).toBe(true);
    t.screen.fire("mousemove", { ...at(5), buttons: 5 });
    t.screen.fire("mouseup", { ...at(5), button: 1, buttons: 1 });
    t.screen.fire("mousemove", { ...at(6), buttons: 1 });
    t.screen.fire("mouseup", at(6));
    expect(t.reports).toEqual([]);
    expect(t.term.hasSelection()).toBe(true);
    // The middle button alone is the program's.
    t.screen.fire("mousedown", { ...at(4), button: 1, buttons: 4 });
    t.screen.fire("mouseup", { ...at(4), button: 1 });
    expect(t.reports).toEqual(["\x1b[<1;5;1M", "\x1b[<1;5;1m"]);
  });
});

describe("a click with the setting off, in a program that reads the mouse", () => {
  const SGR = ["\x1b[<0;5;1M", "\x1b[<0;5;1m"];
  // Column 5, row 1; the old encoding adds 32 to each number and calls every release 3.
  const OLD = ["\x1b[M %!", "\x1b[M#%!"];
  it.each([
    ["presses only (9)", "\x1b[?9h", 1],
    ["buttons (1000)", "\x1b[?1000h", 2],
    ["buttons and drags (1002)", "\x1b[?1002h", 2],
    ["any motion (1003)", "\x1b[?1003h", 2],
  ])("reaches it as one press and one release once the button is up, in its encoding, in the mode for %s", async (_name, mode, count) => {
    for (const [encoding, sent] of [["", OLD], ["\x1b[?1006h", SGR], ["\x1b[?1016h", ["\x1b[<0;40;10M", "\x1b[<0;40;10m"]]] as const) {
      const t = await terminal(`some words${mode}${encoding}`);
      t.screen.fire("mousedown", { ...at(4), buttons: 1 });
      expect(t.reports).toEqual([]);
      t.screen.fire("mouseup", at(4));
      expect(t.reports).toEqual(sent.slice(0, count));
      // xterm listens no longer: a press elsewhere in the window is nobody's.
      t.outside.fire("mousemove", { ...at(9), buttons: 1 });
      t.outside.fire("mouseup", at(9));
      expect(t.reports).toHaveLength(count);
    }
  });

  it("is one while it moves 4 px or less, at the place of the press, and highlights nothing on the way", async () => {
    const t = await terminal();
    for (const from of [43, 47]) {
      const [press, end] = [{ ...at(0), clientX: from }, { ...at(0), clientX: from + 4 }];
      t.screen.fire("mousedown", { ...press, buttons: 1 });
      t.screen.fire("mousemove", { ...end, buttons: 1 });
      expect(t.term.hasSelection()).toBe(false);
      t.screen.fire("mouseup", end);
      expect(t.term.hasSelection()).toBe(false);
      expect(t.reports.splice(0)).toEqual(SGR);
      // One pixel more, and a drag has begun: here into the next letter, which it highlights, or into the next cell.
      t.drag(press, { ...end, clientX: from + 5 });
      expect(t.reports).toEqual([]);
    }
  });

  it("is one in the cell of the press however far it moved, with nothing highlighted; into another cell it is a drag", async () => {
    const t = await terminal();
    const place = (clientX: number, clientY: number) => ({ clientX, clientY });
    // Across the cell, down it, and out of it and back.
    t.drag(place(46, 2), place(49, 19));
    expect(t.reports.splice(0)).toEqual(SGR);
    t.screen.fire("mousedown", { ...at(4), buttons: 1 });
    t.screen.fire("mousemove", { ...at(9), buttons: 1 });
    t.screen.fire("mousemove", { ...at(4), buttons: 1 });
    t.screen.fire("mouseup", at(4));
    expect(t.reports.splice(0)).toEqual(SGR);
    // Beside the cells a press counts for the nearest one, as xterm has it.
    t.drag(place(-9, 2), place(-1, 19));
    expect(t.reports.splice(0)).toEqual(["\x1b[<0;1;1M", "\x1b[<0;1;1m"]);
    // 5 px, but over the edge of the cell: half a letter highlights none.
    t.drag(place(46, 10), place(51, 10));
    expect(t.term.hasSelection()).toBe(false);
    expect(t.reports).toEqual([]);
  });

  it("clears an earlier highlight, and moves reach the program again", async () => {
    const t = await terminal();
    t.drag(at(0), at(4));
    t.click();
    expect(t.term.hasSelection()).toBe(false);
    t.screen.fire("mousemove", at(6));
    expect(t.reports).toEqual([...SGR, "\x1b[<35;7;1M"]);
  });

  it("has Ctrl with it where no link is, and a drag with Ctrl there is the terminal's", async () => {
    const t = await terminal();
    t.click(at(4), { ctrlKey: true });
    expect(t.reports.splice(0)).toEqual(["\x1b[<16;5;1M", "\x1b[<16;5;1m"]);
    t.drag(at(0), at(4), { ctrlKey: true });
    expect(t.term.getSelection()).toBe("some");
    expect(t.reports).toEqual([]);
  });

  it("highlights a word when double, a line when triple, as in a shell; the program hears only the first of them", async () => {
    const t = await terminal();
    t.click(at(6));
    expect(t.reports.splice(0)).toEqual(["\x1b[<0;7;1M", "\x1b[<0;7;1m"]);
    t.click(at(6), { detail: 2 });
    expect(t.term.getSelection()).toBe("words");
    t.click(at(6), { detail: 3 });
    expect(t.term.getSelection()).toBe("some words");
    expect(t.reports).toEqual([]);
    expect(copied()).toEqual([]);
  });

  it("is reported beside a right button that is down, and the terminal takes the keyboard once at the press", async () => {
    const t = await terminal();
    t.screen.fire("mousedown", { ...at(4), button: 2, buttons: 2 });
    t.focus.mockClear();
    expect(t.screen.fire("mousedown", { ...at(4), buttons: 3 })).toBe(true);
    expect(t.focus).toHaveBeenCalledTimes(1);
    t.screen.fire("mouseup", { ...at(4), buttons: 2 });
    t.screen.fire("mousemove", { ...at(5), buttons: 2 });
    t.screen.fire("mouseup", { ...at(5), button: 2 });
    expect(t.reports).toEqual(SGR);
  });
});

describe("moves and the wheel with the setting off", () => {
  it.each(ENCODINGS)("holds moves back while something is highlighted, however it was, and no longer (%j)", async (encoding) => {
    const t = await terminal(`some words\x1b[?1003h${encoding}`);
    for (const highlight of [() => t.drag(at(0), at(4)), () => t.drag(at(0), at(4), { shiftKey: true }), () => t.term.select(0, 0, 4)]) {
      t.screen.fire("mousemove", at(8));
      t.screen.fire("mousemove", at(9));
      expect(t.reports.splice(0)).toHaveLength(2);
      highlight();
      t.screen.fire("mousemove", at(5));
      t.gutter.fire("mousemove", at(6, 9));
      expect(t.term.getSelection()).toBe("some");
      expect(t.reports).toEqual([]);
      t.term.clearSelection();
    }
  });

  it("lets xterm's own code on the screen hear a move that is held back: its links go by it", async () => {
    const t = await terminal();
    const heard = vi.fn();
    t.screen.addEventListener("mousemove", heard);
    t.drag(at(0), at(4));
    heard.mockClear();
    t.screen.fire("mousemove", at(5));
    expect(heard).toHaveBeenCalledTimes(1);
  });

  it("sends the wheel to the program, highlight or not", async () => {
    const t = await terminal();
    const down = { ...at(4), deltaY: 100, deltaMode: 1 };
    t.screen.fire("wheel", down);
    t.drag(at(0), at(4));
    t.screen.fire("wheel", { ...down, deltaY: -100 });
    expect(t.reports).toEqual(["\x1b[<65;5;1M", "\x1b[<64;5;1M"]);
  });
});

describe("what stays as it was with the setting off", () => {
  it("Shift+drag highlights, and a press with Alt is the program's from the press on", async () => {
    const t = await terminal();
    t.drag(at(0), at(4), { shiftKey: true });
    expect(t.term.getSelection()).toBe("some");
    expect(t.reports).toEqual([]);
    t.drag(at(0), at(4), { altKey: true });
    expect(t.reports).toEqual(["\x1b[<8;1;1M", "\x1b[<40;5;1M", "\x1b[<8;5;1m"]);
  });

  it("a Ctrl+click on a link StackADE opens is told to nobody", async () => {
    const t = await terminal();
    const provider: ILinkProvider = {
      provideLinks: (_y, callback) => callback([{ text: "https://a.example", range: { start: { x: 1, y: 1 }, end: { x: 17, y: 1 } }, activate() {} }]),
    };
    const link = await new Promise<ILink>((done) => t.links.provider(provider).provideLinks(1, (links) => done(links![0]!)));
    link.hover!({} as MouseEvent, link.text);
    t.click(at(4), { ctrlKey: true });
    t.drag(at(0), at(4), { ctrlKey: true });
    expect(t.reports).toEqual([]);
    expect(t.term.hasSelection()).toBe(false);
    // Without Ctrl the link is text like any other.
    t.drag(at(0), at(4));
    expect(t.term.getSelection()).toBe("some");
    t.click();
    expect(t.reports).toEqual(["\x1b[<0;5;1M", "\x1b[<0;5;1m"]);
  });

  it("a left press that joins the program's middle button is the program's, press and release", async () => {
    const t = await terminal();
    t.screen.fire("mousedown", { ...at(4), button: 1, buttons: 4 });
    t.screen.fire("mousedown", { ...at(4), buttons: 5 });
    t.screen.fire("mouseup", { ...at(4), buttons: 4 });
    t.screen.fire("mouseup", { ...at(4), button: 1 });
    expect(t.reports).toEqual(["\x1b[<1;5;1M", "\x1b[<0;5;1M", "\x1b[<0;5;1m", "\x1b[<1;5;1m"]);
  });

  it("a shell's drags and clicks are xterm's own", async () => {
    const t = await terminal("some words");
    t.drag(at(0), at(4));
    expect(t.term.getSelection()).toBe("some");
    // Shift goes on from there, as xterm has it only with no program reading the mouse.
    t.click(at(7), { shiftKey: true });
    expect(t.term.getSelection()).toBe("some wo");
    t.click();
    expect(t.term.hasSelection()).toBe(false);
    expect(t.reports).toEqual([]);
  });

  // xterm takes this machine for no Mac, so what it does there with a plain press is not seen here.
  it("macOS keeps presses with Ctrl (a right-click) and Alt for the program; a plain one gets xterm's own way to select there, for itself alone", async () => {
    const t = await terminal(undefined, { platform: "macos" });
    t.click(at(4), { ctrlKey: true });
    expect(t.reports.splice(0)).toHaveLength(3);
    t.click(at(4), { altKey: true });
    expect(t.reports.splice(0)).toHaveLength(3);
    const seen: unknown[] = [];
    t.screen.addEventListener("mousedown", (e) => seen.push(e.altKey, t.term.options.macOptionClickForcesSelection));
    t.screen.fire("mousedown", { ...at(4), buttons: 1 });
    expect(seen).toEqual([true, true]);
    expect(t.term.options.macOptionClickForcesSelection).toBe(false);
  });
});

describe("the setting on", () => {
  it("leaves the drag, the clicks and the moves to the program, with something highlighted too", async () => {
    const t = await terminal(undefined, { on: true });
    t.drag(at(0), at(4));
    t.click(at(4), { detail: 2 });
    expect(t.reports.splice(0)).toEqual(["\x1b[<0;1;1M", "\x1b[<32;5;1M", "\x1b[<0;5;1m", "\x1b[<0;5;1M", "\x1b[<32;5;1M", "\x1b[<0;5;1m"]);
    t.drag(at(0), at(4), { shiftKey: true });
    t.screen.fire("mousemove", at(6));
    expect(t.reports).toEqual(["\x1b[<35;7;1M"]);
    expect(copied()).toEqual(["some"]);
  });

  it("counts from the next press when it changes, in a program that already reads the mouse; a press that is down ends as it began", async () => {
    const t = await terminal();
    t.drag(at(0), at(4));
    t.setting.on = true;
    t.drag(at(0), at(4));
    expect(t.reports.splice(0)).toHaveLength(3);
    t.screen.fire("mousedown", { ...at(0), buttons: 1 });
    t.setting.on = false;
    t.screen.fire("mousemove", { ...at(4), buttons: 1 });
    t.screen.fire("mouseup", at(4));
    expect(t.reports.splice(0)).toEqual(["\x1b[<0;1;1M", "\x1b[<32;5;1M", "\x1b[<0;5;1m"]);
    t.screen.fire("mousedown", { ...at(0), buttons: 1 });
    t.setting.on = true;
    t.screen.fire("mousemove", { ...at(4), buttons: 1 });
    t.screen.fire("mouseup", at(4));
    expect(t.term.getSelection()).toBe("some");
    expect(t.reports).toEqual([]);
  });
});

describe("a press that ends oddly", () => {
  it("ends wherever the button comes up: outside the terminal the highlight stands, and a click there is one", async () => {
    const t = await terminal();
    t.screen.fire("mousedown", { ...at(0), buttons: 1 });
    t.outside.fire("mousemove", { ...at(4), buttons: 1 });
    t.outside.fire("mouseup", at(4));
    expect(t.term.getSelection()).toBe("some");
    expect(t.reports).toEqual([]);
    t.gutter.fire("mousedown", { ...at(0), buttons: 1 });
    t.outside.fire("mouseup", { ...at(0), clientX: -3 });
    expect(t.reports).toEqual(["\x1b[<0;1;1M", "\x1b[<0;1;1m"]);
  });

  it("ends at the next move with the button up when its release never came: the highlight stays, and the program hears nothing", async () => {
    const t = await terminal();
    t.screen.fire("mousedown", { ...at(0), buttons: 1 });
    t.screen.fire("mousemove", { ...at(4), buttons: 1 });
    t.screen.fire("mousemove", at(8));
    t.screen.fire("mousemove", at(9));
    await t.write("\x1b[Hother text");
    t.textarea.fire("keydown", CTRL_C);
    expect(copied()).toEqual(["some"]);
    await settled();
    // One that had not moved is no click either: nobody knows when it ended.
    t.screen.fire("mousedown", { ...at(4), buttons: 1 });
    t.screen.fire("mousemove", at(4));
    expect(t.reports.filter((r) => !r.startsWith("\x1b[<35;"))).toEqual([]);
  });

  it("ends at the next press when its release never came, and that one is a press of its own", async () => {
    const t = await terminal();
    t.screen.fire("mousedown", { ...at(0), buttons: 1 });
    t.screen.fire("mousemove", { ...at(4), buttons: 1 });
    t.screen.fire("mousedown", { ...at(4), button: 1, buttons: 4 });
    t.screen.fire("mousemove", { ...at(5), buttons: 4 });
    t.screen.fire("mouseup", { ...at(5), button: 1 });
    expect(t.reports.splice(0)).toEqual(["\x1b[<1;5;1M", "\x1b[<33;6;1M", "\x1b[<1;6;1m"]);
    t.screen.fire("mousedown", { ...at(0), buttons: 1 });
    t.click();
    expect(t.reports).toEqual(["\x1b[<0;5;1M", "\x1b[<0;5;1m"]);
  });

  it("gives the program the release it still waits for, of a press from before the setting went off, and then nothing of the drag", async () => {
    const t = await terminal(undefined, { on: true });
    t.screen.fire("mousedown", { ...at(0), buttons: 1 });
    t.setting.on = false;
    t.drag(at(0), at(4));
    expect(t.reports).toEqual(["\x1b[<0;1;1M", "\x1b[<0;1;1m"]);
    expect(t.term.getSelection()).toBe("some");
  });

  it("is no click for a program that let the mouse go meanwhile, and none for one that began to read it", async () => {
    const t = await terminal();
    t.screen.fire("mousedown", { ...at(4), buttons: 1 });
    await t.write(NO_MOUSE);
    t.screen.fire("mouseup", at(4));
    t.screen.fire("mousedown", { ...at(4), buttons: 1 });
    await t.write(CLAUDE);
    t.screen.fire("mouseup", at(4));
    expect(t.reports).toEqual([]);
    // The next one is.
    t.click();
    expect(t.reports).toHaveLength(2);
  });

  it("goes on when the program lets the mouse go in the middle of a drag, and tells nobody when it asks for it anew", async () => {
    const t = await terminal();
    t.screen.fire("mousedown", { ...at(0), buttons: 1 });
    t.screen.fire("mousemove", { ...at(2), buttons: 1 });
    await t.write(NO_MOUSE);
    t.screen.fire("mousemove", { ...at(4), buttons: 1 });
    t.screen.fire("mouseup", at(4));
    expect(t.term.getSelection()).toBe("some");
    await t.write(CLAUDE);
    t.screen.fire("mousedown", { ...at(0), buttons: 1 });
    t.screen.fire("mousemove", { ...at(2), buttons: 1 });
    // xterm clears the highlight here.
    await t.write(CLAUDE);
    t.screen.fire("mousemove", { ...at(4), buttons: 1 });
    t.screen.fire("mouseup", at(4));
    expect(t.reports).toEqual([]);
  });

  it("sends nothing once the terminal is gone", async () => {
    const t = await terminal();
    t.screen.fire("mousedown", { ...at(4), buttons: 1 });
    t.stop();
    t.outside.fire("mouseup", at(4));
    expect(t.reports).toEqual([]);
    t.drag(at(0), at(4));
    expect(t.reports).toHaveLength(3);
  });
});

// No DOM here, so TerminalView's effect never runs; the source is checked instead. The Sidebar Shell is a TerminalView too.
describe("TerminalView: the left drag", () => {
  const src = readFileSync(new URL("./TerminalView.tsx", import.meta.url), "utf8");
  it("is held behind the highlight's own listeners, by the setting as it is at each press, and ends with the terminal", () => {
    expect(src).toMatch(/holdLeftDrag\(term, endpoint\.platform, term\.element, screen, \(\) => pastesRef\.current, linkClicks\.opens\)/);
    expect(src.indexOf("holdLeftDrag(term")).toBeGreaterThan(src.indexOf("trackHighlight(term"));
    expect(/return \(\) => \{\s*void stopCoreEvents[\s\S]*?term\.dispose\(\);/.exec(src)?.[0]).toContain("stopLeftDrag?.();");
  });
});

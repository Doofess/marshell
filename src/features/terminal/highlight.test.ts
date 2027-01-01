import { readFileSync } from "node:fs";
import { inspect } from "node:util";
import { afterEach, beforeEach, describe, expect, it, onTestFinished, vi } from "vitest";
import type { Endpoint } from "../../generated/Endpoint";
import { osOfPlatform } from "../../lib/keymap";
import { trackHighlight } from "./highlight";
import { at, CLAUDE, mouseTerminal } from "./mouseFixtures";
import { holdRightButton } from "./rightButton";
import { copyKey } from "./terminalKeys";

// Never the real clipboard: the app's command, which Windows copies through, and the browser's write are both stand-ins.
const written = vi.hoisted(() => vi.fn<(command: string, copy: { text: string; order: number }) => Promise<void>>());
vi.mock("@tauri-apps/api/core", () => ({ invoke: written }));
const browserWrote = vi.fn<(text: string) => Promise<void>>();
beforeEach(() => {
  written.mockReset().mockResolvedValue(undefined);
  browserWrote.mockReset().mockResolvedValue(undefined);
  vi.stubGlobal("navigator", { clipboard: { writeText: browserWrote } });
});
afterEach(() => vi.unstubAllGlobals());

const settled = () => new Promise<void>((done) => setTimeout(done));
const copied = () => written.mock.calls.map(([, copy]) => copy.text);

/** Ctrl+C as the browser reports it on a US keyboard. */
const CTRL_C = { code: "KeyC", key: "c", keyCode: 67, ctrlKey: true };
const SHIFT = { shiftKey: true };

/** A terminal as TerminalView makes one, with the setting off unless `on`, after its program wrote `output`. */
async function terminal(output = "some words", { on = false, platform = "windows" as Endpoint["platform"], track = trackHighlight } = {}) {
  const t = await mouseTerminal("");
  const setting = { on };
  const tell = vi.fn<(text: string) => void>();
  const element = t.element as unknown as HTMLElement;
  holdRightButton(t.term, "windows", element, t.screen as unknown as HTMLElement);
  const highlight = track(t.term, platform, element, () => setting.on, tell);
  const takes = copyKey(osOfPlatform(platform), highlight.copy);
  t.term.attachCustomKeyEventHandler((e) => !takes(e));
  await t.write(output);
  /** A key press; true when the browser does nothing of its own on it. */
  const press = (over: Record<string, unknown> = {}) => t.textarea.fire("keydown", { ...CTRL_C, ...over });
  const letGo = (over: Record<string, unknown> = {}) => t.textarea.fire("keyup", { ...CTRL_C, ...over });
  return { ...t, setting, tell, highlight, press, letGo };
}

describe("Ctrl+C with a highlight", () => {
  it("is needed: xterm alone copies nothing, sends ^C, clears the highlight and keeps the key from the browser's own copy", async () => {
    const t = await mouseTerminal("");
    await t.write("some words");
    t.drag(at(0), at(4));
    expect(t.term.getSelection()).toBe("some");
    expect(t.textarea.fire("keydown", CTRL_C)).toBe(true);
    expect(t.reports).toEqual(["\x03"]);
    expect(t.term.hasSelection()).toBe(false);
  });

  it.each([
    ["a shell", "some words", {}],
    ["a program that reads the mouse, highlighted with Shift", `some words${CLAUDE}`, SHIFT],
  ])("copies it and clears it, and sends nothing, on both sides of the setting, in %s", async (_name, output, held) => {
    for (const on of [false, true]) {
      const t = await terminal(output, { on });
      t.drag(at(0), at(4), held);
      written.mockClear();
      expect(t.press()).toBe(true);
      await settled();
      expect(copied()).toEqual(["some"]);
      expect(t.term.hasSelection()).toBe(false);
      expect(t.reports).toEqual([]);
      expect(t.tell).not.toHaveBeenCalled();
    }
  });

  it("sends nothing while the key is held down either, also once Ctrl was let go first; the next Ctrl+C is the program's", async () => {
    const t = await terminal();
    t.drag(at(0), at(4));
    t.press();
    expect(t.press({ repeat: true })).toBe(true);
    await settled();
    expect(t.press({ repeat: true })).toBe(true);
    // Cancelled, so the browser types no letter.
    expect(t.press({ repeat: true, ctrlKey: false })).toBe(true);
    t.letGo({ ctrlKey: false });
    expect(t.reports).toEqual([]);
    expect(copied()).toEqual(["some"]);
    t.press();
    t.press({ repeat: true });
    expect(t.reports).toEqual(["\x03", "\x03"]);
  });

  it("leaves another key pressed while C is still down to the program", async () => {
    const t = await terminal();
    t.drag(at(0), at(4));
    t.press();
    t.press({ code: "KeyD", key: "d", keyCode: 68, repeat: true });
    expect(t.reports).toEqual(["\x04"]);
  });

  it("goes by the letter C, and by its key where the layout has no Latin letter; no other chord copies", async () => {
    const t = await terminal();
    const press = (over: Record<string, unknown>) => {
      t.term.select(0, 0, 4);
      t.press({ getModifierState: () => false, ...over });
      t.letGo(over);
      return copied().length;
    };
    expect(press({ key: "C" }), "Caps Lock").toBe(1);
    expect(press({ code: "KeyI" }), "Dvorak").toBe(2);
    expect(press({ key: "ב" }), "Hebrew").toBe(3);
    expect(press({ code: "KeyC", key: "j", keyCode: 74 }), "Dvorak's J").toBe(3);
    expect(press({ shiftKey: true, key: "C" }), "Ctrl+Shift+C").toBe(3);
    expect(press({ altKey: true }), "Ctrl+Alt+C").toBe(3);
    expect(press({ metaKey: true }), "Ctrl+Win+C").toBe(3);
    expect(press({ getModifierState: (k: string) => k === "AltGraph" }), "AltGr+C").toBe(3);
  });

  it("is ⌘C on macOS, where Ctrl+C stays the program's", async () => {
    const t = await terminal("some words", { platform: "macos" });
    t.drag(at(0), at(4));
    expect(t.press({ ctrlKey: false, metaKey: true })).toBe(true);
    await settled();
    expect(browserWrote.mock.calls).toEqual([["some"]]);
    expect(t.term.hasSelection()).toBe(false);
    t.letGo();
    t.drag(at(0), at(5));
    t.press();
    expect(t.reports).toEqual(["\x03"]);
    expect(browserWrote.mock.calls).toEqual([["some"]]);
  });

  it("keeps the highlight when the copy fails, and says so without the text", async () => {
    written.mockRejectedValue(new Error("some"));
    const t = await terminal();
    t.drag(at(0), at(4));
    t.press();
    await settled();
    expect(t.term.getSelection()).toBe("some");
    expect(t.tell.mock.calls).toEqual([["Couldn't copy."]]);
    expect(t.reports).toEqual([]);
  });

  it("leaves a highlight made while the copy was under way, of the same words too", async () => {
    const t = await terminal();
    t.drag(at(0), at(4));
    t.press();
    t.drag(at(0), at(4));
    await settled();
    expect(t.term.getSelection()).toBe("some");
  });

  it("clears cells that hold no text and leaves the clipboard and the program alone; spaces are text", async () => {
    const t = await terminal("some words\r\n   ");
    for (const [from, to] of [[at(0, 3), at(9, 3)], [at(20, 3), at(9, 5)]] as const) {
      t.drag(from, to);
      expect(t.term.hasSelection()).toBe(true);
      expect(t.press()).toBe(true);
      t.letGo();
      await settled();
      expect(t.term.hasSelection()).toBe(false);
    }
    expect(copied()).toEqual([]);
    t.drag(at(0, 1), at(3, 1));
    t.press();
    expect(copied()).toEqual(["   "]);
    expect(t.reports).toEqual([]);
  });

  it("says nothing once the terminal is gone", async () => {
    written.mockRejectedValue(new Error());
    const t = await terminal();
    t.drag(at(0), at(4));
    t.press();
    t.highlight.stop();
    await settled();
    expect(t.tell).not.toHaveBeenCalled();
  });
});

describe("who writes the copy", () => {
  /** One copy at the button's release, then one with the key, whose browser event is `key`. */
  const both = async (platform: Endpoint["platform"], key = {}) => {
    const t = await terminal("some words", { on: true, platform });
    t.drag(at(0), at(4));
    await settled();
    t.press(key);
    await settled();
    return t;
  };

  it("is the app on Windows, at the button's release and for Ctrl+C: the browser's own write never settles after a long hold", async () => {
    const t = await both("windows");
    expect(written.mock.calls).toEqual(Array(2).fill(["write_clipboard_text", { text: "some", order: expect.any(Number) }]));
    expect(browserWrote).not.toHaveBeenCalled();
    expect(t.term.hasSelection()).toBe(false);
  });

  it.each([
    ["macos", { ctrlKey: false, metaKey: true }],
    ["linux", {}],
  ] as const)("is the browser on %s, as before", async (platform, key) => {
    await both(platform, key);
    expect(browserWrote.mock.calls).toEqual([["some"], ["some"]]);
    expect(written).not.toHaveBeenCalled();
  });

  it("gets one number a copy from the whole window, which starts at the time the page was loaded and goes up by one, whichever terminal copies", async () => {
    vi.resetModules();
    const clock = vi.spyOn(Date, "now").mockReturnValue(1_700_000_000_000);
    const { trackHighlight: track } = await import("./highlight");
    clock.mockRestore();
    const first = await terminal("some words", { on: true, track });
    const second = await terminal("some words", { on: true, track });
    first.drag(at(0), at(4));
    second.drag(at(5), at(10));
    second.press();
    first.press();
    expect(written.mock.calls.map(([, copy]) => [copy.text, copy.order])).toEqual([
      ["some", 1_700_000_000_000],
      ["words", 1_700_000_000_001],
      ["words", 1_700_000_000_002],
      ["some", 1_700_000_000_003],
    ]);
  });

  it("is told as one text when it fails, never the app's own reason", async () => {
    written.mockRejectedValue("The clipboard is busy.");
    const t = await both("windows");
    expect(t.tell.mock.calls).toEqual([["Couldn't copy."], ["Couldn't copy."]]);
    expect(t.term.getSelection()).toBe("some");
  });

  it("never logs the text, of a copy that works or of one the app refuses, whose reason isn't logged either", async () => {
    const methods = (Object.keys(console) as (keyof Console)[]).filter((name) => typeof console[name] === "function");
    expect(methods).toEqual(expect.arrayContaining(["log", "info", "debug", "warn", "error", "trace", "dir", "table"]));
    const spies = methods.map((name) => vi.spyOn(console, name as "log").mockImplementation(() => {}));
    onTestFinished(() => spies.forEach((spy) => spy.mockRestore()));
    const t = await terminal("hunter2 words", { on: true });
    t.drag(at(0), at(7));
    await settled();
    written.mockRejectedValue(new Error("hunter2"));
    t.drag(at(0), at(7));
    await settled();
    expect(copied()).toEqual(["hunter2", "hunter2"]);
    expect(t.tell.mock.calls).toEqual([["Couldn't copy."]]);
    // As the console would print each argument, an object's fields and an error's message too.
    expect(inspect(spies.map((spy) => spy.mock.calls), { depth: null })).not.toContain("hunter2");
  });
});

describe("Ctrl+C with no highlight", () => {
  it("reaches PowerShell when the text was highlighted with Shift+arrows: that highlight is PSReadLine's, which copies it on ^C", async () => {
    for (const on of [false, true]) {
      const t = await terminal("PS> some words", { on });
      t.press({ code: "ArrowLeft", key: "ArrowLeft", keyCode: 37, ctrlKey: false, shiftKey: true });
      // PSReadLine draws its highlight itself, in reverse video.
      await t.write("\x1b[D\x1b[7ms\x1b[0m");
      expect(t.press()).toBe(true);
      expect(t.reports).toEqual(["\x1b[1;2D", "\x03"]);
      expect(copied()).toEqual([]);
    }
  });

  it("goes to the program as before, on both sides of the setting, after a plain click too", async () => {
    for (const on of [false, true]) {
      const t = await terminal("some words", { on });
      t.press();
      t.letGo();
      t.drag(at(2), at(2));
      t.press();
      expect(t.reports).toEqual(["\x03", "\x03"]);
      expect(copied()).toEqual([]);
    }
  });
});

describe("the text of a highlight", () => {
  it("is what it was when the button was let go, though the program has redrawn those lines since", async () => {
    const t = await terminal();
    t.drag(at(0), at(4));
    await t.write("\x1b[Hother text");
    t.press();
    await settled();
    expect(copied()).toEqual(["some"]);
    t.letGo();
    // The same cells again, whose range xterm tells nobody of a second time.
    t.drag(at(0), at(4));
    await t.write("\x1b[2J");
    t.press();
    await settled();
    expect(copied()).toEqual(["some", "othe"]);
  });

  it("is what is drawn there now while the button is still down, never an earlier highlight's", async () => {
    const t = await terminal();
    t.drag(at(0), at(4));
    t.screen.fire("mousedown", { ...at(5), buttons: 1 });
    t.screen.fire("mousemove", { ...at(8), buttons: 1 });
    t.press();
    expect(copied()).toEqual(["wor"]);
  });

  it("is taken wherever the button comes up, and for a double click, a triple click and a click with Shift", async () => {
    const t = await terminal();
    t.screen.fire("mousedown", { ...at(0), buttons: 1 });
    t.screen.fire("mousemove", { ...at(4), buttons: 1 });
    t.outside.fire("mouseup", at(4));
    const redrawn = async () => {
      await t.write("\x1b[Hxxxx xxxxx");
      t.press();
      t.letGo();
      await settled();
      await t.write("\x1b[Hsome words");
      return copied().at(-1);
    };
    expect(await redrawn()).toBe("some");
    t.drag(at(6), at(6), { detail: 2 });
    expect(await redrawn()).toBe("words");
    t.drag(at(6), at(6), { detail: 3 });
    expect(await redrawn()).toBe("some words");
    t.drag(at(2), at(2));
    t.drag(at(7), at(7), SHIFT);
    expect(await redrawn()).toBe("me wo");
  });
});

describe("the menu's Copy", () => {
  /** What the browser's own Copy puts on the clipboard: what xterm's text field has selected, unless a listener says otherwise. */
  const menuCopy = (t: Awaited<ReturnType<typeof terminal>>) => {
    let text = t.textarea.value;
    const own = !t.textarea.fire("copy", { clipboardData: { setData: (_type: string, data: string) => (text = data) } });
    return { text, own };
  };

  it.each([
    ["a shell", "some words", {}],
    ["a program that reads the mouse, highlighted with Shift", `some words${CLAUDE}`, SHIFT],
  ])("gives what was highlighted when the button was let go, though those lines are blank by now, in %s", async (_name, output, held) => {
    const t = await terminal(output);
    const selected = vi.spyOn(t.textarea, "select");
    t.drag(at(0), at(4), held);
    await t.write("\x1b[2J");
    t.screen.fire("mousedown", { ...at(2), button: 2, buttons: 2 });
    t.screen.fire("mouseup", { ...at(2), button: 2 });
    expect(t.screen.fire("contextmenu", { ...at(2), button: 2 })).toBe(false);
    // The menu offers Copy only for text that is selected in the field under it.
    expect(t.textarea.value).toBe("some");
    expect(selected).toHaveBeenCalledTimes(2);
    await t.write("\x1b[Hother text");
    expect(menuCopy(t)).toEqual({ text: "some", own: false });
    expect(t.term.hasSelection()).toBe(true);
    expect(t.reports).toEqual([]);
  });

  it("is the browser's own with no highlight", async () => {
    const t = await terminal();
    t.screen.fire("contextmenu", { ...at(2), button: 2 });
    expect(menuCopy(t)).toEqual({ text: "", own: true });
  });
});

// No DOM here, so TerminalView's effect never runs; the source is checked instead. The Sidebar Shell is a TerminalView too.
describe("TerminalView: the highlight", () => {
  const src = readFileSync(new URL("./TerminalView.tsx", import.meta.url), "utf8");
  it("is followed on xterm's element once xterm listens there, by the setting as it is at each release, and ends with the terminal", () => {
    expect(src).toMatch(/highlight = trackHighlight\(term, endpoint\.platform, term\.element \?\? el, \(\) => pastesRef\.current, \(text\) => announceRef\.current\?\.\(text\)\)/);
    expect(src.indexOf("trackHighlight(term")).toBeGreaterThan(src.indexOf("term.open(el)"));
    expect(/return \(\) => \{\s*void stopCoreEvents[\s\S]*?term\.dispose\(\);/.exec(src)?.[0]).toContain("highlight.stop();");
  });
  it("has Ctrl+C in xterm's key handler, after the app's own shortcuts", () => {
    expect(src).toContain("const takeCopyKey = copyKey(osOfPlatform(endpoint.platform), highlight.copy);");
    const handler = /attachCustomKeyEventHandler\(\(e\) => \{[\s\S]*?\n    \}\);/.exec(src)?.[0] ?? "";
    expect(handler).toContain("if (takeCopyKey(e)) return false;");
    expect(handler.indexOf("takeCopyKey(e)")).toBeGreaterThan(handler.indexOf("shortcutOwner(e"));
  });
});

describe("letting go of the button with the setting on", () => {
  it("copies the highlight and leaves it, a second time for the same cells too", async () => {
    const t = await terminal("some words", { on: true });
    t.drag(at(0), at(4));
    expect(copied()).toEqual(["some"]);
    t.drag(at(0), at(4));
    expect(copied()).toEqual(["some", "some"]);
    await settled();
    expect(t.term.getSelection()).toBe("some");
    expect(t.tell).not.toHaveBeenCalled();
  });

  it("copies a word and a line highlighted with a double and a triple click, and nothing for a plain click or another button", async () => {
    const t = await terminal("some words", { on: true });
    t.drag(at(6), at(6));
    expect(copied()).toEqual([]);
    t.drag(at(6), at(6), { detail: 2 });
    t.drag(at(6), at(6), { detail: 3 });
    expect(copied()).toEqual(["words", "some words"]);
    t.screen.fire("mousedown", { ...at(6), button: 1, buttons: 4 });
    t.screen.fire("mouseup", { ...at(6), button: 1 });
    t.outside.fire("mousedown", { ...at(6), buttons: 1 });
    t.outside.fire("mouseup", at(6));
    expect(copied()).toHaveLength(2);
  });

  it("copies nothing of blank cells", async () => {
    const t = await terminal("some words\r\n   ", { on: true });
    t.drag(at(0, 3), at(9, 3));
    t.drag(at(20, 3), at(9, 5));
    t.drag(at(0, 1), at(3, 1));
    expect(t.term.hasSelection()).toBe(true);
    expect(copied()).toEqual([]);
  });

  it("leaves a plain drag to a program that reads the mouse, and copies one with Shift", async () => {
    const t = await terminal(`some words${CLAUDE}`, { on: true });
    t.drag(at(0), at(4));
    expect(t.reports.splice(0)).toEqual(["\x1b[<0;1;1M", "\x1b[<32;5;1M", "\x1b[<0;5;1m"]);
    expect(copied()).toEqual([]);
    t.drag(at(0), at(4), SHIFT);
    expect(copied()).toEqual(["some"]);
    expect(t.reports).toEqual([]);
  });

  it("says when the copy failed, never the text, and keeps the highlight", async () => {
    written.mockRejectedValue(new Error("some"));
    const t = await terminal("some words", { on: true });
    t.drag(at(0), at(4));
    await settled();
    expect(t.tell.mock.calls).toEqual([["Couldn't copy."]]);
    expect(t.term.getSelection()).toBe("some");
  });

  it("copies nothing with the setting off, and a change counts from the next release in the open terminal", async () => {
    const t = await terminal();
    t.drag(at(0), at(4));
    expect(copied()).toEqual([]);
    t.setting.on = true;
    t.drag(at(0), at(4));
    expect(copied()).toEqual(["some"]);
    t.setting.on = false;
    t.drag(at(5), at(10));
    expect(copied()).toEqual(["some"]);
  });

  it("copies nothing more once the terminal is gone", async () => {
    const t = await terminal("some words", { on: true });
    t.screen.fire("mousedown", { ...at(0), buttons: 1 });
    t.screen.fire("mousemove", { ...at(4), buttons: 1 });
    t.highlight.stop();
    t.outside.fire("mouseup", at(4));
    expect(copied()).toEqual([]);
  });
});

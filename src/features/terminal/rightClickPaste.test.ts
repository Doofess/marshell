import { readFileSync } from "node:fs";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { trackHeldLines } from "./heldPaste";
import { at, CLAUDE, mouseTerminal } from "./mouseFixtures";
import { holdRightButton } from "./rightButton";
import { takeRightClick } from "./rightClickPaste";

// Never the real clipboard: the app's command and the browser's write are both stand-ins.
const clipboard = vi.hoisted(() => ({ read: vi.fn<(command: string) => Promise<string>>(), write: vi.fn<(text: string) => Promise<void>>() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: clipboard.read }));

beforeEach(() => {
  clipboard.read.mockReset().mockResolvedValue("pasted");
  clipboard.write.mockReset().mockResolvedValue(undefined);
  vi.stubGlobal("navigator", { clipboard: { writeText: clipboard.write } });
});
afterEach(() => vi.unstubAllGlobals());

const settled = () => new Promise<void>((done) => setTimeout(done));

/** A terminal as TerminalView makes one, with "Right-click pastes" on, after its program wrote `output`. */
async function terminal(output = "", on = true) {
  const t = await mouseTerminal("");
  const lines = trackHeldLines(t.term);
  await t.write(output);
  const setting = { on };
  const tell = vi.fn<(text: string) => void>();
  const host = t.element as unknown as HTMLElement;
  holdRightButton(t.term, "windows", host, t.screen as unknown as HTMLElement);
  const stop = takeRightClick(host, t.term, lines, () => setting.on, tell);
  /** One click: the press, the release, and the event that opens the menu. True when no menu opens. */
  const rightClick = (place = t.screen) => {
    place.fire("mousedown", { ...at(4), button: 2, buttons: 2 });
    place.fire("mouseup", { ...at(4), button: 2 });
    return place.fire("contextmenu", { ...at(4), button: 2, clientX: 40, clientY: 10 });
  };
  return { ...t, setting, tell, stop, rightClick };
}

describe("a right-click with Right-click pastes on", () => {
  it.each([
    ["a plain shell", "", "pasted"],
    ["a program that asked for bracketed paste", "\x1b[?2004h", "\x1b[200~pasted\x1b[201~"],
    ["a program that reads the mouse too, as Claude Code does", `${CLAUDE}\x1b[?2004h`, "\x1b[200~pasted\x1b[201~"],
  ])("pastes the clipboard's text once and opens no menu, in %s", async (_name, output, sent) => {
    const t = await terminal(output);
    expect(t.rightClick()).toBe(true);
    await settled();
    expect(t.reports).toEqual([sent]);
    expect(clipboard.read.mock.calls).toEqual([["read_clipboard_text"]]);
    expect(clipboard.write).not.toHaveBeenCalled();
    expect(t.tell).not.toHaveBeenCalled();
  });

  it("does so in the padding beside the cells too, and gives the terminal the keyboard", async () => {
    const t = await terminal(CLAUDE);
    t.focus.mockClear();
    expect(t.gutter.fire("contextmenu", { ...at(0, 9), button: 2 })).toBe(true);
    expect(t.focus).toHaveBeenCalled();
    await settled();
    expect(t.reports).toEqual(["pasted"]);
  });

  it("pastes twice for two quick clicks", async () => {
    const t = await terminal();
    t.rightClick();
    t.rightClick();
    await settled();
    expect(t.reports).toEqual(["pasted", "pasted"]);
  });

  it("holds several lines at PowerShell's prompt, with no Enter, and brackets them in a program that asks", async () => {
    clipboard.read.mockResolvedValue("one\r\ntwo\n");
    const nonce = "0123456789abcdef0123456789abcdef";
    const t = await terminal(`\x1b]633;D;0;${nonce}\x1b\\\x1b]633;A;${nonce}\x1b\\PS> \x1b]633;P;MarshellAddLine=1;${nonce}\x1b\\`);
    t.rightClick();
    await settled();
    const br = String.fromCharCode(0xfdd0);
    expect(t.reports.splice(0)).toEqual([`one${br}two${br}`]);
    await t.write(`\x1b]633;C;${nonce}\x1b\\\x1b[?2004h`);
    t.rightClick();
    await settled();
    expect(t.reports).toEqual(["\x1b[200~one\rtwo\r\x1b[201~"]);
  });

  it("sends nothing when the clipboard has no text: empty brackets are how a program hears of an image", async () => {
    clipboard.read.mockResolvedValue("");
    const t = await terminal("\x1b[?2004h");
    expect(t.rightClick()).toBe(true);
    await settled();
    expect(t.reports).toEqual([]);
    expect(t.tell).not.toHaveBeenCalled();
  });

  it("says why when the clipboard can't be read, and pastes nothing", async () => {
    clipboard.read.mockRejectedValue("The clipboard is busy.");
    const t = await terminal();
    t.rightClick();
    await settled();
    expect(t.reports).toEqual([]);
    expect(t.tell.mock.calls).toEqual([["Couldn't paste: The clipboard is busy."]]);
  });

  it("pastes nothing, and says nothing, when the terminal went away while the clipboard was read", async () => {
    const t = await terminal();
    t.rightClick();
    clipboard.read.mockRejectedValueOnce("The clipboard is busy.");
    t.rightClick();
    t.stop();
    await settled();
    expect(t.reports).toEqual([]);
    expect(t.tell).not.toHaveBeenCalled();
    expect(t.rightClick()).toBe(false);
  });

  it("copies the selected text and clears the selection, and pastes nothing; the next click pastes", async () => {
    const t = await terminal(CLAUDE);
    t.select("some words");
    expect(t.rightClick()).toBe(true);
    await settled();
    expect(clipboard.write.mock.calls).toEqual([["some words"]]);
    expect(t.term.hasSelection()).toBe(false);
    expect(clipboard.read).not.toHaveBeenCalled();
    expect(t.reports).toEqual([]);
    t.rightClick();
    await settled();
    expect(t.reports).toEqual(["pasted"]);
  });

  it("keeps the selection when the copy fails, and says so without the text", async () => {
    clipboard.write.mockRejectedValue(new Error("some words"));
    const t = await terminal();
    t.select("some words");
    t.rightClick();
    await settled();
    expect(t.term.getSelection()).toBe("some words");
    expect(t.tell.mock.calls).toEqual([["Couldn't copy."]]);
    expect(t.reports).toEqual([]);
  });

  it("leaves the clipboard as it is when only blank cells are selected", async () => {
    const t = await terminal();
    const cleared = vi.spyOn(t.term, "clearSelection");
    vi.spyOn(t.term, "hasSelection").mockReturnValue(true);
    t.rightClick();
    await settled();
    expect(clipboard.write).not.toHaveBeenCalled();
    expect(cleared).toHaveBeenCalledTimes(1);
    expect(t.reports).toEqual([]);
  });

  it("leaves a selection made while the copy was under way", async () => {
    const t = await terminal();
    t.select("some words");
    t.rightClick();
    t.select("other words");
    await settled();
    expect(t.term.getSelection()).toBe("other words");
  });

  it("leaves the menu to the keyboard: the Menu key and Shift+F10 open it", async () => {
    const t = await terminal();
    // The browser's event for either key has no button.
    expect(t.textarea.fire("contextmenu", { ...at(0), button: 0, clientX: 0, clientY: 0 })).toBe(false);
    await settled();
    expect(t.reports).toEqual([]);
    expect(clipboard.read).not.toHaveBeenCalled();
  });
});

describe("a right-click with Right-click pastes off", () => {
  it("opens the menu with the selection to copy, as before, until the setting turns on in the open terminal", async () => {
    const t = await terminal(CLAUDE, false);
    t.select("some words");
    expect(t.rightClick()).toBe(false);
    await settled();
    expect(t.textarea.value).toBe("some words");
    expect(t.term.getSelection()).toBe("some words");
    expect(t.reports).toEqual([]);
    expect(clipboard.read).not.toHaveBeenCalled();
    expect(clipboard.write).not.toHaveBeenCalled();
    t.term.clearSelection();
    t.setting.on = true;
    expect(t.rightClick()).toBe(true);
    await settled();
    expect(t.reports).toEqual(["pasted"]);
    t.setting.on = false;
    expect(t.rightClick()).toBe(false);
  });
});

// No DOM here, so TerminalView's effect never runs; the source is checked instead.
describe("the setting in every open terminal", () => {
  const src = readFileSync(new URL("./TerminalView.tsx", import.meta.url), "utf8");
  const app = readFileSync(new URL("../sessions/LiveApp.tsx", import.meta.url), "utf8");

  it("is read by the terminal itself at each click, so a change needs no restart", () => {
    expect(src).toMatch(/pastesRef\.current = useRightClickPastes\(\)\.on === true;/);
    expect(src).toMatch(/takeRightClick\(el, term, heldLines, \(\) => pastesRef\.current, \(text\) => announceRef\.current\?\.\(text\)\)/);
  });
  it("stops with the terminal", () => {
    expect(/return \(\) => \{\s*void stopCoreEvents[\s\S]*?term\.dispose\(\);/.exec(src)?.[0]).toContain("stopRightClick();");
  });
  it("has a way to tell a failure from a tab and from the Sidebar Shell", () => {
    const views = app.split("<TerminalView").slice(1).map((v) => v.slice(0, v.indexOf("/>")));
    expect(views).toHaveLength(2);
    for (const v of views) expect(v).toContain("announce={announce}");
  });
});

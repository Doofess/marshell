import { Terminal } from "@xterm/xterm";
import { describe, expect, it, vi } from "vitest";
import type { Os } from "../../lib/keymap";
import { altGraphHeld, shortcutOwner, takePasteKey } from "./terminalKeys";

type Key = Parameters<typeof shortcutOwner>[0];
const key = (code: string, mods: { ctrl?: boolean; shift?: boolean; alt?: boolean; altGraph?: boolean } = {}): Key => ({
  type: "keydown",
  code,
  ctrlKey: mods.ctrl ?? false,
  shiftKey: mods.shift ?? false,
  altKey: mods.alt ?? false,
  metaKey: false,
  getModifierState: (k: string) => k === "AltGraph" && mods.altGraph === true,
});
// Reopen closed terminal: Ctrl+Shift+Alt+T on Windows. AltGr arrives as Ctrl and Alt together, with the AltGraph modifier state.
const reopen = { ctrl: true, shift: true, alt: true };

describe("altGraphHeld", () => {
  it("reads the AltGraph modifier state", () => {
    expect(altGraphHeld(key("KeyT", { ...reopen, altGraph: true }))).toBe(true);
    expect(altGraphHeld(key("KeyT", reopen))).toBe(false);
  });
  it("does not take Ctrl and Alt together for AltGr: that is Reopen's own chord", () => {
    const ctrlAlt = { ctrlKey: true, altKey: true, getModifierState: () => false };
    expect(altGraphHeld(ctrlAlt)).toBe(false);
  });
});

describe("shortcutOwner, the terminal's key handler", () => {
  it("gives Reopen's chord to the app", () => {
    expect(shortcutOwner(key("KeyT", reopen), "windows")).toBe("app");
  });
  it("leaves Reopen's chord to the terminal when AltGr is held: AltGr+Shift+T types a character on some layouts", () => {
    expect(shortcutOwner(key("KeyT", { ...reopen, altGraph: true }), "windows")).toBe("terminal");
  });
  it("gives Next unread's chord to the app, and leaves it to the terminal when AltGr is held: AltGr+Shift+N types a character on some layouts", () => {
    const nextUnread = { ctrl: true, shift: true, alt: true };
    expect(shortcutOwner(key("KeyN", nextUnread), "windows")).toBe("app");
    expect(shortcutOwner(key("KeyN", { ...nextUnread, altGraph: true }), "windows")).toBe("terminal");
    expect(shortcutOwner({ ...key("KeyN", { alt: true }), metaKey: true }, "mac")).toBe("app");
    expect(shortcutOwner({ ...key("KeyN", { alt: true, altGraph: true }), metaKey: true }, "mac")).toBe("terminal");
  });
  it("leaves any app shortcut pressed with AltGr to the terminal", () => {
    expect(shortcutOwner(key("KeyT", { ctrl: true, shift: true }), "windows")).toBe("app");
    expect(shortcutOwner(key("KeyT", { ctrl: true, shift: true, altGraph: true }), "windows")).toBe("terminal");
  });
  it("has nothing to say about AltGr+Shift+T as current Chromium reports it, AltGraph without Ctrl and Alt: it is no shortcut", () => {
    expect(shortcutOwner(key("KeyT", { shift: true, altGraph: true }), "windows")).toBeNull();
  });
  it("has nothing to say about a key that is no app shortcut, or about a key release", () => {
    expect(shortcutOwner(key("KeyT"), "windows")).toBeNull();
    expect(shortcutOwner(key("KeyT", { ctrl: true, alt: true, altGraph: true }), "windows")).toBeNull();
    expect(shortcutOwner({ ...key("KeyT", reopen), type: "keyup" }, "windows")).toBeNull();
  });
});

/** A key press as the browser reports it: Ctrl+V on a US keyboard unless `over` says otherwise. */
const press = (over: Partial<Pick<KeyboardEvent, "type" | "code" | "key" | "keyCode" | "ctrlKey" | "shiftKey" | "altKey" | "metaKey">> & { altGraph?: boolean } = {}) => {
  const { altGraph = false, ...fields } = over;
  return {
    type: "keydown",
    code: "KeyV",
    key: "v",
    keyCode: 86,
    ctrlKey: true,
    shiftKey: false,
    altKey: false,
    metaKey: false,
    ...fields,
    getModifierState: (k: string) => k === "AltGraph" && altGraph,
    preventDefault: vi.fn(),
    stopPropagation: vi.fn(),
  };
};

/** What the program in a real xterm.js gets for a key press, with `takePasteKey` in xterm's key handler as in TerminalView. */
function programGets(e: ReturnType<typeof press>, os: Os): string {
  const term = new Terminal({ allowProposedApi: true });
  let sent = "";
  term.onData((d) => (sent += d));
  term.attachCustomKeyEventHandler((k) => !takePasteKey(k, os));
  // xterm hears keys on its textarea, which it has only in a DOM: the press goes to that listener, with what draws left out.
  const core = (term as unknown as { _core: { _keyDown(k: unknown): void } })._core;
  Object.assign(core, { _compositionHelper: { keydown: () => true }, _showCursor: () => {}, updateCursorStyle: () => {} });
  core._keyDown(e);
  term.dispose();
  return sent;
}

describe("takePasteKey: Ctrl+V is the terminal's paste", () => {
  it("keeps Ctrl+V from the program and leaves it to the browser, whose own paste then runs", () => {
    for (const os of ["windows", "linux"] as const) {
      const e = press();
      expect(programGets(e, os), os).toBe("");
      expect(e.preventDefault, os).not.toHaveBeenCalled();
    }
  });
  it("goes by the letter, as a dictation tool's own Ctrl+V does: with Caps Lock, on Dvorak, and with no physical key named", () => {
    for (const e of [press({ key: "V" }), press({ code: "Period" }), press({ code: "" }), press({ code: "Unidentified" })]) {
      expect(programGets(e, "windows"), `${e.key} ${e.code}`).toBe("");
      expect(e.preventDefault).not.toHaveBeenCalled();
    }
  });
  it("leaves Dvorak's K, on the key where QWERTY has V, to the program as Ctrl+K", () => {
    expect(programGets(press({ key: "k", keyCode: 75 }), "windows")).toBe("\x0b");
  });
  it("leaves the key where QWERTY has V alone on a Latin layout that types an accent or a point there", () => {
    for (const k of ["é", ".", "Dead"]) expect(takePasteKey(press({ key: k, keyCode: 190 }), "windows"), k).toBe(false);
  });
  it("goes by the physical V where the layout's letter isn't Latin: Hebrew, Cyrillic, Arabic", () => {
    for (const k of ["ה", "м", "ر"]) expect(programGets(press({ key: k }), "windows"), k).toBe("");
  });
  it("knows V on such a layout by its key code when a synthetic key names no physical key", () => {
    expect(programGets(press({ key: "ה", code: "" }), "windows")).toBe("");
    expect(programGets(press({ key: "ס", code: "", keyCode: 88 }), "windows")).toBe("\x18");
  });
  it("cancels Ctrl+Shift+V, which the browser would paste on: nothing is pasted and nothing typed", () => {
    for (const os of ["windows", "linux"] as const)
      for (const e of [press({ key: "V", shiftKey: true }), press({ key: "V", code: "", shiftKey: true }), press({ key: "ה", shiftKey: true })]) {
        expect(programGets(e, os), os).toBe("");
        expect(e.preventDefault, os).toHaveBeenCalled();
      }
  });
  it("leaves a V pressed with AltGr alone: it is the character the layout types", () => {
    // Current Chromium reports AltGr without Ctrl and Alt, older builds with both; Ctrl held as well is the third case.
    for (const mods of [{ ctrlKey: false }, { altKey: true }, {}]) expect(takePasteKey(press({ key: "“", altGraph: true, ...mods }), "windows")).toBe(false);
    expect(takePasteKey(press({ key: "V", shiftKey: true, altGraph: true }), "windows")).toBe(false);
  });
  it("takes no other chord on V, and no key release", () => {
    for (const mods of [{ ctrlKey: false }, { altKey: true }, { metaKey: true }, { ctrlKey: false, altKey: true }, { shiftKey: true, altKey: true }, { type: "keyup" }])
      expect(takePasteKey(press(mods), "windows"), JSON.stringify(mods)).toBe(false);
  });
  it("leaves macOS as it is: Ctrl+V reaches the program, and ⌘V is the system's paste", () => {
    expect(programGets(press(), "mac")).toBe("\x16");
    const paste = press({ ctrlKey: false, metaKey: true });
    expect(takePasteKey(paste, "mac")).toBe(false);
    expect(paste.preventDefault).not.toHaveBeenCalled();
  });
});

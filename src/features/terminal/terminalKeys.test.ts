import { describe, expect, it } from "vitest";
import { altGraphHeld, shortcutOwner } from "./terminalKeys";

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

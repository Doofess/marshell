import { describe, expect, it } from "vitest";
import { ownerKeyOf, ownerPageKey, paneOwner, renamed, SHELL_DELIVERY } from "./paneOwner";

describe("paneOwner", () => {
  it("no tab open gives the shell", () => {
    expect(paneOwner({ focusedId: undefined, panelTabId: "t9" })).toEqual({ key: "shell", tabId: "t9", shell: true });
  });
  it("a selected tab owns the pane, the panel's shell there or not", () => {
    expect(paneOwner({ focusedId: "s1", panelTabId: "t9" })).toEqual({ key: "s1", tabId: "s1", shell: false });
    expect(paneOwner({ focusedId: "s2", panelTabId: undefined })).toEqual({ key: "s2", tabId: "s2", shell: false });
  });
  it("a shell not there yet has no tab id", () => {
    expect(paneOwner({ focusedId: undefined, panelTabId: undefined }).tabId).toBeNull();
  });
});

describe("keys", () => {
  it("ownerKeyOf", () => {
    expect(ownerKeyOf("t9", "t9")).toBe("shell");
    expect(ownerKeyOf("s1", "t9")).toBe("s1");
    expect(ownerKeyOf("t9", undefined)).toBe("t9");
  });
  it("ownerPageKey", () => {
    expect(ownerPageKey("shell", "p1", "t9")).toBe("t9/p1");
    expect(ownerPageKey("s1", "p1", "t9")).toBe("s1/p1");
    expect(ownerPageKey("shell", "p1", undefined)).toBe("shell/p1");
  });
  it("renamed", () => {
    expect(renamed(new Set(["shell", "s1"]), "shell", "t9")).toEqual(new Set(["t9", "s1"]));
    const s = new Set(["s1"]);
    expect(renamed(s, "shell", "t9")).toBe(s);
  });
  it("SHELL_DELIVERY", () => {
    expect(SHELL_DELIVERY).toEqual({ name: "The Sidebar Shell", via: "clipboard" });
  });
});

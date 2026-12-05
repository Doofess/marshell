import { describe, expect, it } from "vitest";
import { adminCommandHidden, launcherFromPalette, launcherOpens, passesLauncher } from "./launcherOpens";
import { COMMANDS } from "../../lib/keymap";
import { LIVE_COMMANDS } from "./LivePalette";

describe("passesLauncher", () => {
  it("lets only Reopen closed terminal through an open launcher", () => {
    expect(passesLauncher("reopen", true, false)).toBe(true);
    for (const kind of ["launcher", "palette", "cheatsheet", "close", "goto"] as const) expect(passesLauncher(kind, true, false)).toBe(false);
  });

  // Closing the launcher with nothing to reopen would leave an empty window behind a "Nothing to reopen." toast.
  it("keeps the launcher when no closed session is there to reopen", () => {
    expect(passesLauncher("reopen", false, false)).toBe(false);
  });

  // AltGr is Ctrl+Alt on Windows, so AltGr+Shift+T in the launcher's fields types a character on some layouts.
  it("leaves AltGr+Shift+T to the launcher's fields", () => {
    expect(passesLauncher("reopen", true, true)).toBe(false);
  });
});

describe("launcherOpens", () => {
  it("opens for a core that has no sessions", () => {
    expect(launcherOpens(true, 0, "done")).toBe(true);
  });

  it("stays closed for a Reopen confirmation and opens again after it ends", () => {
    expect(launcherOpens(true, 0, "done", true)).toBe(false);
    expect(launcherOpens(true, 0, "done", false)).toBe(true);
  });

  it("stays closed until the core has sent its list", () => {
    expect(launcherOpens(false, 0, "done")).toBe(false);
  });

  it("stays closed over restored tabs, such as after a core restart seeds them as Ended", () => {
    expect(launcherOpens(true, 3, "done")).toBe(false);
  });

  // Issue #37: both opened on a first run, the launcher took the focus, and the Enter meant for onboarding started Claude.
  it("stays closed while the onboarding is shown, and until the window knows whether it will be", () => {
    expect(launcherOpens(true, 0, "showing")).toBe(false);
    expect(launcherOpens(true, 0, "unknown")).toBe(false);
  });

  // The folder question is an aria-modal dialog, and the launcher's refocus would pull the focus out of it.
  it("waits for the folder question, and opens once it is answered or was never asked", () => {
    expect(launcherOpens(true, 0, "done", false, "unknown")).toBe(false);
    expect(launcherOpens(true, 0, "done", false, "showing")).toBe(false);
    expect(launcherOpens(true, 0, "done", false, "done")).toBe(true);
  });
});

describe("launcherFromPalette", () => {
  it("the_palette_command_opens_the_launcher_with_admin_on", () => {
    expect(launcherFromPalette("new-session-admin")).toEqual({ elevated: true });
    expect(launcherFromPalette("launcher")).toEqual({ elevated: false });
    expect(launcherFromPalette("close")).toBeNull();
  });
  it("is hidden off Windows and listed on it, labelled as the copy says", () => {
    expect(adminCommandHidden("mac")).toBe(true);
    expect(adminCommandHidden("linux")).toBe(true);
    expect(adminCommandHidden("windows")).toBe(false);
    expect(adminCommandHidden(undefined)).toBe(true);
    expect(COMMANDS.find((c) => c.id === "new-session-admin")?.label).toBe("New terminal as administrator");
    expect(LIVE_COMMANDS.map((c) => c.id)).toContain("new-session-admin");
  });
});

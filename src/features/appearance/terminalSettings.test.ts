import { describe, expect, it } from "vitest";
import { resolveTerminalTheme } from "../terminal/terminalTheme";
import { DEFAULT_APPEARANCE } from "./rootState";
import { historyBackground, terminalThemeOf, withTerminalColors, wtFont } from "./terminalSettings";

const WT = (font: string) => ({ path: "C:/wt/settings.json", text: `{ "profiles": { "defaults": { ${font} } } }` });

describe("terminalThemeOf", () => {
  it("carries the setting, imported themes, protection and the profile's override", () => {
    const a = { ...DEFAULT_APPEARANCE, terminal_theme: "dark", contrast_protection: false };
    expect(terminalThemeOf(a, "light")).toEqual({ setting: "dark", override: "light", imported: [], protection: false });
    expect(terminalThemeOf(a, undefined).override).toBeNull();
  });
  it("a light profile override starts a light session in a dark app", () => {
    const input = { ...terminalThemeOf(DEFAULT_APPEARANCE, "light"), app: "dark" as const };
    expect(resolveTerminalTheme(input).scheme).toBe("light");
  });
});

const profile = (id: string, terminal_theme?: string, family: "power_shell" | "wsl" = "power_shell") => ({ id, name: id, command: [id], family, cwd: null, env: [], shell_integration: true, detected: false, terminal_theme });
const DARK = { app: "dark", highContrast: false } as const;
const LIGHT = { app: "light", highContrast: false } as const;
/** An imported theme (a Windows Terminal scheme) on this background. */
const imported = (background: string) => ({ id: "wt:x", name: "X", source: "windows-terminal", colors: { foreground: "#808080", background, cursor: "#808080", selection: "#808080", ansi: [] } });
const withTheme = (background: string) => ({ ...DEFAULT_APPEARANCE, terminal_theme: "wt:x", imported_themes: [imported(background)] });

describe("withTerminalColors", () => {
  const req = { cols: 80, rows: 24, elevated: false, profile_id: "pwsh" };
  const sent = (a = DEFAULT_APPEARANCE, look: { app: "dark" | "light"; highContrast: boolean } = DARK, profiles = [profile("pwsh")]) => {
    const { color_scheme, terminal_background } = withTerminalColors(req, profiles, a, look);
    return [color_scheme, terminal_background];
  };

  it("tells the core the colours the session's terminal will show", () => {
    expect(sent()).toEqual(["dark", "#242424"]);
    expect(sent(DEFAULT_APPEARANCE, LIGHT)).toEqual(["light", "#f6f5f3"]);
    expect(withTerminalColors(req, [profile("pwsh")], DEFAULT_APPEARANCE, DARK)).toMatchObject(req);
  });
  it("takes the profile's own theme over the app's terminal theme", () => {
    expect(sent({ ...DEFAULT_APPEARANCE, terminal_theme: "dark" }, DARK, [profile("pwsh", "light")])).toEqual(["light", "#f6f5f3"]);
    expect(sent({ ...DEFAULT_APPEARANCE, terminal_theme: "light" }, DARK, [])).toEqual(["light", "#f6f5f3"]);
  });
  it("gives High contrast's true black and pure white", () => {
    expect(sent(DEFAULT_APPEARANCE, { app: "dark", highContrast: true })).toEqual(["dark", "#000000"]);
    expect(sent(DEFAULT_APPEARANCE, { app: "light", highContrast: true })).toEqual(["light", "#ffffff"]);
  });
  it("gives an imported theme's background, which High contrast leaves alone", () => {
    expect(sent(withTheme("#002b36"), { app: "light", highContrast: true })).toEqual(["dark", "#002b36"]);
  });
  it.each([
    ["#fff", "light", "#ffffff"],
    ["#FDF6E3", "light", "#fdf6e3"],
    ["#002B36CC", "dark", "#002b36"],
    ["rgb(253, 246, 227)", "light", "#fdf6e3"],
    ["rgb(0 43 54 / 80%)", "dark", "#002b36"],
    ["rgba(0, 43, 54, 0.8)", "dark", "#002b36"],
  ])("converts a background written as %s", (written, scheme, background) => {
    expect(sent(withTheme(written))).toEqual([scheme, background]);
  });
  it.each(["rebeccapurple", "#24242", "rgb(300, 0, 0)", "oklch(0.2 0 0)", ""])("leaves out what it can't convert: %s", (written) => {
    expect(sent(withTheme(written))[1]).toBeUndefined();
  });
});

describe("historyBackground", () => {
  const themed = (profiles: ReturnType<typeof profile>[], defaultId = "pwsh") => historyBackground(DEFAULT_APPEARANCE, profiles, defaultId, DARK);
  it("is the default profile's, the one History's new tab gets", () => {
    expect(themed([profile("pwsh", "light"), profile("cmd")])).toBe("#f6f5f3");
  });
  it("is left out where a WSL conversation's distro would draw another: the core picks which", () => {
    expect(themed([profile("pwsh"), profile("wsl:Ubuntu", "light", "wsl")])).toBeUndefined();
    expect(themed([profile("pwsh"), profile("wsl:Ubuntu", undefined, "wsl")])).toBe("#242424");
  });
});

describe("wtFont", () => {
  it("takes the first file that names a font", () => {
    expect(wtFont([WT(""), WT('"font": { "face": "Cascadia Code", "size": 11 }')])).toEqual({ family: "Cascadia Code", size: 11 });
  });
  it("skips a file that isn't valid JSON", () => {
    expect(wtFont([{ path: "x", text: "{ nope" }, WT('"fontFace": "Consolas"')])).toEqual({ family: "Consolas" });
  });
  it("nothing found is null", () => {
    expect(wtFont([])).toBeNull();
    expect(wtFont([WT("")])).toBeNull();
  });
});

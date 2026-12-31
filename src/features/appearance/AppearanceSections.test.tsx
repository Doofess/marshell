import { readFileSync } from "node:fs";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { ImportedTheme } from "../../generated/ImportedTheme";
import { addImported, removeImported } from "./appearanceEdits";
import { AppearanceView, saveRightClick, TerminalView, type AppearanceHandlers, type AppearanceViewState } from "./AppearanceSections";
import { NO_FONT } from "./drafts";
import { DEFAULT_APPEARANCE } from "./rootState";

const noop = () => {};
const handlers: AppearanceHandlers = { save: noop, chooseFont: noop, applyFont: noop, say: noop, onSizeText: noop, commitSize: noop, setRightClick: noop, importFile: noop };
const FONTS = { listed: true, families: [{ name: "Consolas", other_names: [], fixed_width: true }] };
const STATE: AppearanceViewState = { appearance: DEFAULT_APPEARANCE, app: "dark", highContrast: false, wtFiles: [], fonts: FONTS, error: null, size: { text: "13", reason: null }, font: NO_FONT, rightClick: { on: false, failed: false }, importError: null };
const appearanceHtml = (over: Partial<AppearanceViewState> = {}) => renderToStaticMarkup(<AppearanceView state={{ ...STATE, ...over }} handlers={handlers} />);
const terminalHtml = (over: Partial<AppearanceViewState> = {}) => renderToStaticMarkup(<TerminalView state={{ ...STATE, ...over }} handlers={handlers} />);

const ANSI = Array.from({ length: 16 }, (_, i) => `#${(i * 16).toString(16).padStart(2, "0")}0000`);
const theme = (id: string, name = id): ImportedTheme => ({ id, name, source: "windows-terminal", colors: { foreground: "#ffffff", background: "#000000", cursor: "#ffffff", selection: "#333333", ansi: ANSI } });
const WT = { path: "C:/Users/me/AppData/Local/Packages/WT/LocalState/settings.json", text: JSON.stringify({ schemes: [{ name: "Campbell", foreground: "#cccccc", background: "#0c0c0c", black: "#0c0c0c", red: "#c50f1f", green: "#13a10e", yellow: "#c19c00", blue: "#0037da", purple: "#881798", cyan: "#3a96dd", white: "#cccccc", brightBlack: "#767676", brightRed: "#e74856", brightGreen: "#16c60c", brightYellow: "#f9f1a5", brightBlue: "#3b78ff", brightPurple: "#b4009e", brightCyan: "#61d6d6", brightWhite: "#f2f2f2" }] }) };

/** What a section must not draw: the shell owns the dialog frame, the page, the h1, the Close button and the live region. */
const noShell = (m: string) => {
  expect(m).not.toContain('role="dialog"');
  expect(m).not.toContain("page__body");
  expect(m).not.toContain("<h1");
  expect(m).not.toContain(">Close<");
  expect(m).not.toContain("aria-live");
  expect(m).not.toContain('role="alert"');
  // No heading above the first field: the shell's h2 is the heading.
  const heading = m.search(/<h[1-6]/);
  expect(heading === -1 || heading > m.search(/<(?:fieldset|label)/)).toBe(true);
};

describe("AppearanceView (the Appearance section)", () => {
  it("draws no dialog, page, h1, heading above its first field, Close button or live region", () => noShell(appearanceHtml()));

  it("holds the app theme, contrast and text size, no accent, and nothing of the terminal", () => {
    const m = appearanceHtml();
    for (const l of ["Theme", "High contrast", "Text size"]) expect(m).toContain(`>${l}<`);
    expect(m).not.toMatch(/Accent|name="accent"|appearance__swatch|Custom colour|data-accent/);
    expect(m).not.toContain("Terminal font size");
    expect(m).not.toContain("Terminal theme");
    expect(m).not.toContain("Import a theme file");
  });

  it("a failed save shows next to its section", () => {
    const m = appearanceHtml({ error: { at: "theme", text: "Couldn't save the appearance settings: the core didn't answer." } });
    expect(m).not.toContain('role="alert"');
    expect(m).toContain("the core didn&#x27;t answer");
    expect(appearanceHtml({ error: { at: "terminal", text: "elsewhere" } })).not.toContain("elsewhere");
  });
});

describe("TerminalView (the Terminal section)", () => {
  it("previews the terminal on true black or pure white with High contrast on, as the terminals draw it", () => {
    expect(terminalHtml({ app: "dark", highContrast: true })).toContain("background:#000000");
    expect(terminalHtml({ app: "light", highContrast: true })).toContain("background:#ffffff");
    expect(terminalHtml({ app: "dark" })).not.toContain("background:#000000");
    expect(terminalHtml({ app: "light" })).not.toContain("background:#ffffff");
  });

  it("draws no dialog, page, h1, heading above its first field, Close button or live region", () => noShell(terminalHtml()));

  it("holds the terminal theme, font, size and imports, and nothing of the app", () => {
    const m = terminalHtml();
    for (const l of ["Terminal theme", "Terminal font size", "Import a theme file"]) expect(m).toContain(`>${l}<`);
    expect(m).not.toContain("High contrast");
    expect(m).not.toContain("Accent colour");
    expect(m).not.toContain("Contrast protection");
    expect(m).not.toContain("Lifts dim text");
  });

  it("lists Windows Terminal schemes with Add", () => {
    const m = terminalHtml({ wtFiles: [WT] });
    expect(m).toContain("In your Windows Terminal settings");
    expect(m).toContain("Campbell");
    expect(m).toMatch(/aria-label="Add Campbell"/);
  });

  it("one bad Windows Terminal scheme is skipped and the others still list, with a note", () => {
    const bad = { path: "x", text: JSON.stringify({ schemes: [{ name: "Foo", foreground: "#ffffff" }, JSON.parse(WT.text).schemes[0]] }) };
    const m = terminalHtml({ wtFiles: [bad] });
    expect(m).toMatch(/aria-label="Add Campbell"/);
    expect(m).toContain("Skipped 1 scheme: Foo is missing black.");
    expect(m).not.toContain("have no colour schemes");
    // When nothing in the files can be read the list says why instead of claiming there are no schemes.
    const none = terminalHtml({ wtFiles: [{ path: "x", text: JSON.stringify({ schemes: [{ name: "Foo" }] }) }] });
    expect(none).toContain("Skipped 1 scheme: Foo is missing black.");
    expect(none).not.toContain("have no colour schemes");
  });

  it("empty Windows Terminal list says so", () => {
    expect(terminalHtml({ wtFiles: [] })).toContain("No Windows Terminal settings found.");
  });

  it("terminal help says a running program may not notice", () => {
    expect(terminalHtml()).toContain("A running program may not notice the change until it redraws or restarts.");
  });

  it("offers the installed fonts in the font list, between the preview and the size", () => {
    const m = terminalHtml();
    expect(m).toMatch(/>Terminal font<\/label>(?:(?!<h3).)*role="listbox"(?:(?!<h3).)*>Consolas<(?:(?!<h3).)*>Terminal font size</s);
    expect(m.indexOf("appearance__preview")).toBeLessThan(m.indexOf('role="listbox"'));
  });

  it("draws the preview in the bundled font when none is saved, Windows Terminal's only as the last fallback", () => {
    const wt = { path: "x", text: JSON.stringify({ profiles: { defaults: { font: { face: "Hack NF" } } } }) };
    expect(terminalHtml({ wtFiles: [wt] })).toContain('class="appearance__preview" style="background:' );
    expect(terminalHtml({ wtFiles: [wt] })).toContain("font-family:&quot;JetBrains Mono&quot;, monospace, &quot;Hack NF&quot;");
  });

  it("previews the chosen font before it is applied, while the list still says which one is in use", () => {
    const m = terminalHtml({ font: { choice: "Consolas", apply: null } });
    expect(m.match(/class="appearance__preview"[^>]*>/)?.[0]).toContain("font-family:&quot;Consolas&quot;");
    expect(m).toMatch(/>JetBrains Mono<\/span><span class="font-picker__tag">In use</);
    expect(m).toContain("Consolas isn&#x27;t applied yet.");
  });

  it("a failed save shows next to its section", () => {
    const m = terminalHtml({ error: { at: "terminal", text: "Couldn't save the appearance settings: the core didn't answer." } });
    // Shown in words beside the Terminal section; the window's announcer says it aloud, not a region of its own.
    expect(m).not.toContain('role="alert"');
    expect(m).toMatch(/Terminal font size(?:(?!<h3).)*the core didn&#x27;t answer/s);
    expect(terminalHtml({ error: { at: "theme", text: "elsewhere" } })).not.toContain("elsewhere");
  });
});

describe("Mouse copies and pastes, in the Terminal section", () => {
  const row = (rightClick: AppearanceViewState["rightClick"]) => {
    const m = terminalHtml({ rightClick });
    const at = m.indexOf(">Mouse copies and pastes<");
    return m.slice(m.lastIndexOf('<div class="switch"', at), m.indexOf("</p>", at));
  };
  const help = (keys: { copy: string; paste: string }) => `When on, highlighting copies and a right-click pastes text. When off, ${keys.copy} or the menu copies, and ${keys.paste} or the menu pastes.`;
  /** The text of each element the switch names as its description. */
  const described = (m: string) => {
    const ids = /<input[^>]*role="switch"[^>]*aria-describedby="([^"]+)"/.exec(m)?.[1]?.split(" ") ?? [];
    return ids.map((id) => new RegExp(`<p id="${id}"[^>]*>([^<]*)</p>`).exec(m)?.[1]);
  };

  it("is a switch with its word and what each side does, before the imported themes", () => {
    const m = terminalHtml({ rightClick: { on: true, failed: false } });
    expect(row({ on: true, failed: false })).toMatch(/<input[^>]*role="switch"[^>]*checked=""/);
    expect(row({ on: false, failed: false })).not.toContain("checked");
    expect(row({ on: false, failed: false })).not.toContain("disabled");
    expect(m).toContain(help({ copy: "Ctrl+C", paste: "Ctrl+V" }));
    expect(m).not.toContain("Right-click pastes");
    expect(m.indexOf("Terminal font size")).toBeLessThan(m.indexOf("Mouse copies and pastes"));
    expect(m.indexOf("Mouse copies and pastes")).toBeLessThan(m.indexOf("Imported themes"));
  });

  it("is described by its help, so a screen reader hears it after the name", () => {
    expect(described(terminalHtml({ rightClick: { on: false, failed: false } }))).toEqual([help({ copy: "Ctrl+C", paste: "Ctrl+V" })]);
    // With the settings unread, why comes first and the help is still said.
    expect(described(terminalHtml({ rightClick: { on: null, failed: true } }))).toEqual(["Your settings couldn&#x27;t be read", help({ copy: "Ctrl+C", paste: "Ctrl+V" })]);
  });

  it("writes the keys of macOS there", () => {
    const m = renderToStaticMarkup(<TerminalView state={STATE} handlers={handlers} os="mac" />);
    expect(m).toContain(help({ copy: "⌘C", paste: "⌘V" }));
    expect(m).not.toContain("Ctrl+C");
  });

  it("can't be changed until the settings are read, and says why when they can't be", () => {
    expect(row({ on: null, failed: false })).toContain("disabled");
    expect(row({ on: null, failed: false })).not.toContain("Your settings couldn");
    expect(row({ on: null, failed: true })).toMatch(/disabled[\s\S]*Your settings couldn&#x27;t be read/);
  });

  it("says what a change did, and that a failed one wasn't saved", async () => {
    const said: string[] = [];
    const say = (text: string) => void said.push(text);
    await saveRightClick(async () => {}, say, true);
    await saveRightClick(async () => {}, say, false);
    await saveRightClick(() => Promise.reject(new Error("no core")), say, true);
    expect(said).toEqual(["Mouse copies and pastes: on", "Mouse copies and pastes: off", "The setting wasn't saved."]);
  });
});

describe("appearance edits", () => {
  it("removing_current_theme_resets_setting", () => {
    const a = { ...DEFAULT_APPEARANCE, terminal_theme: "nord", imported_themes: [theme("nord"), theme("dracula")] };
    const out = removeImported(a, "nord");
    expect(out.imported_themes.map((t) => t.id)).toEqual(["dracula"]);
    expect(out.terminal_theme).toBe("follow-app");
    expect(removeImported({ ...a, terminal_theme: "dark" }, "nord").terminal_theme).toBe("dark");
  });

  it("adding a theme whose id is taken gives it a new id", () => {
    const a = { ...DEFAULT_APPEARANCE, imported_themes: [theme("nord")] };
    expect(addImported(a, [theme("nord", "Nord again"), theme("dracula")]).imported_themes.map((t) => t.id)).toEqual(["nord", "nord-2", "dracula"]);
  });
});

describe("useAppearanceSection: the scheme", () => {
  it("reads the scheme through useAppScheme and never calls appScheme() in this file", () => {
    const src = readFileSync(new URL("./AppearanceSections.tsx", import.meta.url), "utf8");
    expect(src.slice(src.indexOf("function useAppearanceSection"))).toContain("useAppScheme()");
    expect(src).not.toMatch(/\bappScheme\(/);
  });
});
import { readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { formatHex, parse } from "culori";
import { describe, expect, it } from "vitest";
import { parseTokens, type ThemeValue } from "../design/cssTokens";

/**
 * The app has two surface shades per theme (#617, PLAN "Soft surfaces decisions"): the brighter one (`--bg-work`) for the
 * terminal and the side pane's panels, and one darker shade (`--bg-frame`) for everything else.
 */
const read = (f: string) => readFileSync(new URL(`../${f}`, import.meta.url), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
const tokens = parseTokens(read("styles/tokens.css"), ":root");
const highContrast = parseTokens(read("styles/appearance.css"), ':root[data-contrast="more"]');

/** The sRGB bytes of a surface token in each theme. */
const bytes = (set: Record<string, ThemeValue>, name: string) => ({ dark: formatHex(parse(set[name]!.dark))!, light: formatHex(parse(set[name]!.light))! });
const surfacesOf = (set: Record<string, ThemeValue>) => Object.keys(set).filter((n) => n.startsWith("--bg-")).sort();

describe("two surface shades per theme", () => {
  it("has exactly the work shade and the frame shade", () => {
    expect(surfacesOf(tokens)).toEqual(["--bg-frame", "--bg-work"]);
    expect(surfacesOf(highContrast)).toEqual(["--bg-frame", "--bg-work"]);
  });
  it("draws the work shade, the brighter one, as #242424 and #f6f5f3", () => {
    expect(bytes(tokens, "--bg-work")).toEqual({ dark: "#242424", light: "#f6f5f3" });
  });
  it("draws the frame shade, the darker one, as #191919 and #ebe9e6", () => {
    expect(bytes(tokens, "--bg-frame")).toEqual({ dark: "#191919", light: "#ebe9e6" });
  });
  it("keeps true black and pure white for both under High contrast", () => {
    for (const name of ["--bg-work", "--bg-frame"]) expect(bytes(highContrast, name)).toEqual({ dark: "#000000", light: "#ffffff" });
  });
});

const SRC = fileURLToPath(new URL("..", import.meta.url));
const walk = (dir: string): string[] => readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? walk(join(dir, e.name)) : [join(dir, e.name)]));
const nameIn = (root: string, f: string) => relative(root, f).replace(/\\/g, "/");
/** The app's own stylesheets; src/design's frames are the review page's. */
const SHEETS = walk(SRC).filter((f) => f.endsWith(".css")).map((f) => nameIn(SRC, f)).filter((f) => !f.startsWith("design/"));

type Rule = { selectors: string[]; body: string };
const rulesOf = (file: string): Rule[] =>
  [...read(file).matchAll(/([^{}]+)\{([^{}]*)\}/g)].map((m) => ({ selectors: m[1]!.split(",").map((s) => s.trim().replace(/\s+/g, " ")), body: m[2]! }));
/** The surface tokens read (`var(…)`, not defined) by every rule of `file` whose selector list holds `selector`. */
const shadesOf = (file: string, selector: string) =>
  [...new Set(rulesOf(file).filter((r) => r.selectors.includes(selector)).flatMap((r) => [...r.body.matchAll(/var\((--bg-[a-z]+)/g)].map((m) => m[1]!)))];

/** Every terminal with its gutter, and the bodies of the side pane's panels. Nothing else may take the brighter shade. */
const WORK: Record<string, string[]> = {
  "styles/tokens.css": [":root"], // --code-background: the code paper of the editor and the preview
  "styles/app.css": [".terminal-host", ".terminal-host .xterm"],
  "features/terminal/ScriptedTerminal.css": [".scripted-terminal"],
  "features/onboarding/Onboarding.css": [".first-session__frame"],
  "features/history/recording/RecordingPlayer.css": [".player__screen"],
  "features/window/ShellPanel.css": [".shell-panel__terminal", ".shell-panel__failed", ".shell-panel__failed-text"],
  // The terminal area; the Close button's hover ink is the one use that is not a surface (windowFrame.css.test.ts).
  "features/window/MainWindow.css": [".window__main", ".window__empty", '.window__control--close[data-look="hover"]', ".window__control--close:hover"],
  "features/composer/Composer.css": [".composer"],
  // "The terminal's surface" of the launcher's prompt line and focused fields (PLAN "No boxed outlines").
  "features/launcher/Launcher.css": [".launcher__line", '.launcher__chip[aria-disabled="true"]:focus-visible', ".launcher__input:focus-visible", ".launcher__task-input:focus-visible", ".launcher__name-input:focus-visible", ".launcher__line:focus-within"],
  "features/pane/SidePane.css": [".side-pane"],
  "features/browser/BrowserTab.css": [".browser-tab", ".url-bar", ".url-bar__status", ".browser-tab__slot", ".browser-tab__fill"],
  "features/files/FilesBody.css": [".files-body__tree"],
  "features/changes/ChangesPanel.css": [".changes__thread .changes__thread-body", ".changes__talk .changes__thread-body"],
  "features/preview/Preview.css": [".preview__header", ".preview__notice", ".text-tab__notice", ".text-tab__status", ".changed-bar", ".web-link"],
  "features/preview/pdf/PdfView.css": [".pdf__bar", ".pdf-sidebar"],
  "features/editor/Editor.css": [".editor .cm-panels", ".editor-footer"],
};

/** The darker shade: the window's frame, the full pages, the bars at a terminal's edge, and everything that floats. */
const FRAME: Record<string, string[]> = {
  "styles/base.css": ["body"], // also what the native window is painted before the page draws (windowBackground.ts)
  "styles/app.css": [".live-app__onboarding", ".perf-overlay"],
  "features/window/MainWindow.css": [".window", ".window__bar", ".window__status-none", ".focus-pill", ".drawer"], // the window buttons' strip reads .window__bar
  "features/window/Sidebar.css": [".sidebar"],
  "features/window/Rail.css": [".rail", ".rail__item"],
  "features/lane/Lane.css": [".lane"],
  "features/window/ShellPanel.css": [".shell-panel"],
  "features/pane/SidePane.css": [".side-pane__strip"],
  "features/composer/StatusBar.css": [".status-bar"],
  "features/sessions/ResumeBar.css": [".resume-bar"],
  "features/sessions/TypedBar.css": [".typed-bar"],
  "features/sessions/CloseBar.css": [".close-bar--ack"],
  "components/Page/Page.css": [".page"],
  "features/history/History.css": [".history", ".history__refusal", ".conversation__input"],
  "features/settings/SettingsShell.css": [".settings-shell__nav"],
  "features/settings/LiveSettings.css": [".live-settings"],
  "features/settings/Settings.css": [".change-bar"],
  "features/instructions/instructions.css": [".instructions"],
  "features/instructions/LiveInstructions.css": [".live-instructions", ".live-instructions__conflict"],
  "features/departures/LiveDepartures.css": [".departures"],
  "features/departures/Board.css": [".board"],
  "components/ContextMenu/ContextMenu.css": [".context-menu"],
  "features/window/AllSessionsMenu.css": [".all-sessions"],
  "features/tray/Tray.css": [".tray-menu", ".tray-panel"],
  "features/peek/Peek.css": [".peek"],
  "features/window/NavCursor.css": [".nav-hint"],
  "features/regions/Regions.css": [".region-comment"],
  "features/preview/pdf/notes/notes.css": [".annotationEditorLayer .editToolbar", ".annotationEditorLayer .annotationCommentButton", ".annotationEditorLayer .colorPicker .dropdown", ".pdf-selbar", ".pdf-colors__menu", ".pdf-comment"],
  "features/window/CloseDialog.css": [".close-dialog__sheet"],
  "features/history/ExportDialog.css": [".export-dialog__sheet"],
  "features/instructions/instructionsSheet.css": [".instructions-sheet"],
  "features/palette/Palette.css": [".palette__sheet"],
  "features/launcher/Launcher.css": [".launcher__sheet", ".launcher__menu"],
  "features/shortcuts/ShortcutSheet.css": [".shortcuts"],
  "features/sessions/Toast.css": [".window-toast"],
  "features/notifications/OsBanner.css": [".os-banner"],
};

describe("which part has which shade", () => {
  for (const [file, selectors] of Object.entries(WORK))
    for (const selector of selectors) it(`${file}: ${selector} takes the work shade`, () => expect(shadesOf(file, selector)).toEqual(["--bg-work"]));
  for (const [file, selectors] of Object.entries(FRAME))
    for (const selector of selectors) it(`${file}: ${selector} takes the frame shade`, () => expect(shadesOf(file, selector)).toEqual(["--bg-frame"]));

  it("gives the brighter shade to nothing that is not listed, straight or as the code paper", () => {
    /** The two roots of the code paper, both in the side pane's panels. */
    const paper: Record<string, string> = { "features/preview/Preview.css": ".preview", "features/editor/Editor.css": ".editor" };
    const strays = SHEETS.flatMap((file) =>
      rulesOf(file).flatMap((r) => {
        const direct = r.body.includes("var(--bg-work");
        const viaPaper = r.body.includes("var(--code-background");
        if (!direct && !viaPaper) return [];
        return r.selectors.filter((s) => !(WORK[file] ?? []).includes(s) && !(viaPaper && paper[file] === s)).map((s) => `${file}: ${s}`);
      }),
    );
    expect(strays).toEqual([]);
  });

  it("leaves no use of the three old surface names", () => {
    const root = fileURLToPath(new URL("../..", import.meta.url));
    const files = ["src", "scripts", ".storybook"].flatMap((d) => walk(join(root, d))).filter((f) => /\.(css|tsx?|mjs)$/.test(f));
    const old = files.filter((f) => /--bg-(?:base|raised|overlay)\b/.test(readFileSync(f, "utf8"))).map((f) => nameIn(root, f));
    expect(old).toEqual([]);
  });
});

/** Menus, popovers, dialogs, toasts and pills: each can lie on its own shade, so its edge has to be drawn. */
const FLOATS: Record<string, string[]> = {
  "components/ContextMenu/ContextMenu.css": [".context-menu"],
  "features/window/AllSessionsMenu.css": [".all-sessions"],
  "features/window/CloseDialog.css": [".close-dialog__sheet"],
  "features/window/MainWindow.css": [".focus-pill"],
  "features/window/NavCursor.css": [".nav-hint"],
  "features/tray/Tray.css": [".tray-menu"],
  "features/peek/Peek.css": [".peek"],
  "features/regions/Regions.css": [".region-comment"],
  "features/preview/pdf/notes/notes.css": [".annotationEditorLayer .editToolbar", ".annotationEditorLayer .annotationCommentButton", ".annotationEditorLayer .colorPicker .dropdown", ".pdf-selbar", ".pdf-colors__menu", ".pdf-comment"],
  "features/preview/pdf/PdfView.css": ['.pdf[data-sidebar="over"] .pdf-sidebar'],
  "features/history/ExportDialog.css": [".export-dialog__sheet"],
  "features/instructions/instructionsSheet.css": [".instructions-sheet"],
  "features/settings/Settings.css": [".change-bar"],
  "features/palette/Palette.css": [".palette__sheet"],
  "features/launcher/Launcher.css": [".launcher__sheet", ".launcher__menu"],
  "features/sessions/LiveShortcuts.css": [".live-shortcuts__sheet"],
  "features/sessions/Toast.css": [".window-toast"],
  "features/notifications/OsBanner.css": [".os-banner"],
  "styles/app.css": [".perf-overlay"],
};
/** One of the two shadow tokens, or the float edge ahead of a surface's own softer shadow. */
const SHADOW = /box-shadow:\s*var\(--(?:shadow-(?:menu|pill)\)|float-edge\), 0 )/;

describe("what floats is told apart by its hairline and its shadow", () => {
  const css = read("styles/tokens.css");
  it("draws the float edge as a hairline round the surface", () => {
    expect(css).toContain("--float-edge: 0 0 0 1px var(--hairline);");
  });
  for (const name of ["--shadow-menu", "--shadow-pill"])
    it(`${name} is the float edge, then the shadow`, () => {
      expect(new RegExp(`${name}:\\s*var\\(--float-edge\\), 0 \\d+px \\d+px `).test(css)).toBe(true);
    });
  for (const [file, selectors] of Object.entries(FLOATS))
    for (const selector of selectors)
      it(`${file}: ${selector} has the edge and a shadow`, () => expect(rulesOf(file).some((r) => r.selectors.includes(selector) && SHADOW.test(r.body))).toBe(true));
  // The edge is a ring that noBoxedOutlines.test.ts cannot see inside a token, so only a floating surface may take it.
  it("gives the edge and the shadow tokens to nothing else", () => {
    const strays = SHEETS.filter((f) => f !== "styles/tokens.css").flatMap((file) =>
      rulesOf(file).filter((r) => /var\(--(?:shadow-|float-edge)/.test(r.body)).flatMap((r) => r.selectors.filter((s) => !(FLOATS[file] ?? []).includes(s)).map((s) => `${file}: ${s}`)),
    );
    expect(strays).toEqual([]);
  });
});

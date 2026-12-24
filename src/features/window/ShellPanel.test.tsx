import { readFileSync } from "node:fs";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { ShellPanel, shellNameFor } from "./ShellPanel";

const html = (p: Partial<Parameters<typeof ShellPanel>[0]> = {}) => renderToStaticMarkup(<ShellPanel height={284} cwd="my-app" {...p} />);

describe("ShellPanel", () => {
  it("is a labelled section named Shell, with a real terminal inside", () => {
    const h = html();
    expect(h).toContain("<section");
    expect(h).toContain('aria-label="Sidebar Shell"');
    expect(h).toContain('class="scripted-terminal"');
    expect(h).toContain('aria-label="PowerShell terminal"');
  });
  it("a live terminal replaces the scripted one", () => {
    const h = html({ terminal: <div data-testid="live" /> });
    expect(h).toContain('data-testid="live"');
    expect(h).not.toContain("scripted-terminal");
    expect(h).not.toContain("shell-panel__stripe");
  });
  it("says when its shell didn't start, with a button that asks again", () => {
    const h = html({ terminal: <div data-testid="live" />, failed: true });
    expect(h).toContain("The shell didn&#x27;t start.");
    expect(h).toMatch(/<button[^>]*class="shell-panel__retry"[^>]*>Try again<\/button>/);
    expect(h).not.toContain("scripted-terminal");
    expect(h).not.toContain('data-testid="live"');
    expect(html({ failed: true, collapsed: true, height: 32 })).not.toContain("didn&#x27;t start");
    // Loading is not failing: an empty body, no message.
    const loading = html({ terminal: null });
    expect(loading).not.toContain("didn&#x27;t start");
    expect(loading).toContain("shell-panel__terminal");
  });
  it("can't open as a session while there is no live shell", () => {
    const open = html({ openDisabled: true });
    expect(open).toMatch(/aria-label="Move Sidebar Shell to the list"[^>]*aria-disabled="true"|aria-disabled="true"[^>]*aria-label="Move Sidebar Shell to the list"/);
    expect(html()).not.toContain("aria-disabled");
  });
  it("shows no live terminal while it is folded to its header", () => {
    expect(html({ terminal: <div data-testid="live" />, collapsed: true, height: 32 })).not.toContain('data-testid="live"');
  });
  const headerOf = (h: string) => h.slice(h.indexOf("<header"), h.indexOf("</header>"));
  it("names the running shell by its profile in the header and in the move button, and shows no folder", () => {
    const header = headerOf(html({ headerName: "PowerShell 7" }));
    expect(header).toContain(">PowerShell 7</span>");
    expect(header).toContain('aria-label="Move PowerShell 7 to the list"');
    expect(header).toContain('title="Move PowerShell 7 to the list"');
    expect(header).not.toContain("my-app");
  });
  it("is named Sidebar Shell until the running shell is known", () => {
    const header = headerOf(html());
    expect(header).toContain(">Sidebar Shell</span>");
    expect(header).toContain('aria-label="Move Sidebar Shell to the list"');
    expect(header).toContain('title="Move Sidebar Shell to the list"');
    expect(header).not.toContain("PowerShell");
  });
  it("still plays the scripted terminal in the folder it is given", () => {
    expect(html({ cwd: "elsewhere" })).toMatch(/data-script="[^"]*elsewhere/);
  });
  it("names the scripted terminal's shell for the operating system", () => {
    expect(shellNameFor("windows")).toBe("PowerShell");
    expect(shellNameFor("mac")).toBe("zsh");
    expect(shellNameFor("linux")).toBe("bash");
    expect(html({ shellName: "zsh" })).toContain('aria-label="zsh terminal"');
  });
  it("is not an agent: no vendor, so the app accent applies, and nothing about it targets a session", () => {
    const h = html();
    expect(h).not.toContain("data-agent");
    expect(h).not.toContain("shell-panel__stripe");
    expect(h).not.toContain("composer");
  });
  it("opens as a session with a button named for what it does", () => {
    expect(html({ headerName: "Ubuntu" })).toContain('aria-label="Move Ubuntu to the list"');
  });
  it("marks that button with a pop-out arrow leaving a box, not the old split-view glyph", () => {
    const open = html().match(/<button[^>]*aria-label="Move Sidebar Shell to the list"[^>]*>(.*?)<\/button>/)?.[1] ?? "";
    expect(open).toContain('d="M5.5 2.5h-3v7h7v-3M7.5 2.5h2v2M9.5 2.5L6 6"');
    expect(open).not.toContain("M6 2.5v7");
  });
  it("hides and shows with one toggle that keeps one name; its state is aria-expanded, and its tooltip says what it will do", () => {
    const open = html();
    expect(open).toMatch(/aria-label="Sidebar Shell"[^>]*aria-expanded="true"|aria-expanded="true"[^>]*aria-label="Sidebar Shell"/);
    expect(open).toContain('title="Hide the shell');
    const shut = html({ collapsed: true, height: 32 });
    expect(shut).toMatch(/aria-label="Sidebar Shell"[^>]*aria-expanded="false"|aria-expanded="false"[^>]*aria-label="Sidebar Shell"/);
    expect(shut).toContain('title="Show the shell');
  });
  it("shows only the header when collapsed, and says when it collapsed itself", () => {
    const shut = html({ collapsed: true, height: 32 });
    expect(shut).not.toContain("scripted-terminal");
    expect(shut).toContain('data-collapsed="true"');
    expect(html({ collapsed: true, auto: true, height: 32 })).toContain('data-auto="true"');
    expect(html()).not.toContain('data-collapsed');
  });
  it("sets its own height, from the layout", () => {
    expect(html({ height: 300 })).toContain("block-size:300px");
  });
  it("puts the shortcut in the toggle's tooltip, per operating system", () => {
    expect(html()).toContain("Ctrl+Shift+S");
    expect(html({ os: "mac" })).toContain("⌘S");
  });
  it("carries no literal colour in its markup", () => {
    expect(html()).not.toMatch(/#[0-9a-f]{3,8}\b|rgb\(|oklch\(/i);
  });
});

describe("ShellPanel.css", () => {
  const css = readFileSync(new URL("./ShellPanel.css", import.meta.url), "utf8");
  const rule = (s: string) => {
    const i = css.indexOf(`${s} {`);
    return i < 0 ? "" : css.slice(i, css.indexOf("}", i));
  };
  it("is a 32 px header over the terminal", () => {
    expect(rule(".shell-panel")).toMatch(/grid-template-rows:\s*32px/);
  });
  it("cuts a long name short, so it never pushes the header's buttons out", () => {
    const name = rule(".shell-panel__name");
    expect(name).toContain("min-inline-size: 0");
    expect(name).toContain("overflow: clip");
    expect(name).toContain("text-overflow: ellipsis");
    expect(name).toContain("white-space: nowrap");
    expect(name).not.toContain("flex: none");
  });
  it("makes the header buttons 24 px, the minimum target", () => {
    expect(rule(".shell-panel__button")).toContain("inline-size: 24px");
    expect(rule(".shell-panel__button")).toContain("block-size: 24px");
  });
  it("styles focus and press, and hover only for a fine pointer", () => {
    expect(css).toContain(".shell-panel__button:focus-visible");
    expect(css).toContain(".shell-panel__button:active");
    expect(css).toMatch(/@media \(hover: hover\) and \(pointer: fine\)/);
  });
  it("uses tokens and logical properties only, and no boxes", () => {
    expect(css).not.toMatch(/#[0-9a-f]{3,8}\b|rgb\(/i);
    expect(css).not.toMatch(/\b(margin|padding|border)-(left|right|top|bottom)\b/);
    expect(css).not.toMatch(/\b(left|right|top|bottom):/);
  });
  it("gives the failure line and its button a background, in tokens", () => {
    expect(rule(".shell-panel__failed")).toContain("background: var(--");
    expect(rule(".shell-panel__failed-text")).toContain("background: var(--");
    expect(rule(".shell-panel__retry")).toContain("background: var(--");
    expect(css).toContain(".shell-panel__retry:focus-visible");
    expect(css).toContain('.shell-panel__button[aria-disabled="true"]');
  });
  it("never scrolls itself: the terminal inside has its own scrollback", () => {
    expect(css).not.toMatch(/overflow(-[xy])?:\s*(auto|scroll)/);
  });
});

import { readFileSync } from "node:fs";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { Endpoint } from "../../generated/Endpoint";
import { TerminalView, blockedInput, isTerminalReport, terminalOptions } from "./TerminalView";

const endpoint: Endpoint = { port: 1, token: "t", platform: "windows" };

describe("TerminalView (server markup)", () => {
  it("shows the placeholder until the first output", () => {
    const h = renderToStaticMarkup(<TerminalView endpoint={endpoint} tabId="t1" placeholder="Starting Claude Code in my-app…" />);
    expect(h).toContain('class="terminal-placeholder"');
    expect(h).toContain("Starting Claude Code in my-app…");
    // Not a live region: the window's announcer is the only one.
    expect(h).not.toContain("role=");
  });
  it("shows nothing extra without one", () => {
    const h = renderToStaticMarkup(<TerminalView endpoint={endpoint} tabId="t1" />);
    expect(h).not.toContain("terminal-placeholder");
  });
});

// These tests have no DOM, so the effect itself never runs here; the source is checked instead.
describe("TerminalView: focus on a new terminal", () => {
  it("runs the focus effect again once the terminal exists, after its font has loaded", () => {
    const src = readFileSync(new URL("./TerminalView.tsx", import.meta.url), "utf8");
    const effect = /focusOnChange\(\{ selected: autoFocus, blocked: blockedNow\(\) \}\)\) termRef\.current\?\.focus\(\);\s*\}, \[([^\]]*)\]\);/.exec(src);
    expect(effect).not.toBeNull();
    expect(effect![1]!.split(",").map((d) => d.trim())).toContain("fontReady");
  });
});

describe("TerminalView: the replay gate", () => {
  const src = readFileSync(new URL("./TerminalView.tsx", import.meta.url), "utf8");
  it("creates the gate before the colour-scheme tracker that uses it", () => {
    const gate = src.indexOf("new ReplayGate()");
    const tracker = src.search(/trackColorSchemeMode\(\s*term,/);
    expect(gate).toBeGreaterThan(-1);
    expect(tracker).toBeGreaterThan(-1);
    expect(gate).toBeLessThan(tracker);
  });
  it("sends the mode-996 answer only when the gate allows it", () => {
    const call = /trackColorSchemeMode\(\s*term,[^;]*;/.exec(src);
    expect(call).not.toBeNull();
    expect(call![0]).toMatch(/gate\.allows\(/);
  });
});

// sizedReplay.test.ts runs the replay itself on the installed xterm; here, that the view hands it every frame and every fit.
describe("TerminalView: the replay's sizes", () => {
  const src = readFileSync(new URL("./TerminalView.tsx", import.meta.url), "utf8");
  it("hands each size, and how far the output is parsed, to the replay", () => {
    expect(src).toMatch(/onLive: \(seq, sizes\) => replay\.live\(seq, \.\.\.sizes\)/);
    expect(src).toMatch(/onReplaySizes: \(sizes\) => replay\.size\(\.\.\.sizes\)/);
    expect(src.match(/replay\.parsed\(/g)).toHaveLength(2);
    expect(src).not.toContain("gate.parsed(");
  });
  it("asks before every fit and before the first size, and reports no size of the replay's", () => {
    expect(src).toMatch(/shouldFit\([^;]*replayRef\.current\?\.active === true\)/);
    expect(src).toMatch(/sendsFirstSize\([^;]*replayRef\.current\?\.active === true\)/);
    expect(src).toMatch(/term\.onResize\(\(\{ cols, rows \}\) => \{\s*if \(replay\.active\) return sync\?\.resizedElsewhere\(\);\s*reportSize\(cols, rows\);/);
    // The one way a fit happens, and the one way a size leaves.
    expect(src.match(/fitRef\.current\?\.fit\(\)/g)).toHaveLength(1);
    expect(src.match(/socketRef\.current\?\.resize\(|socket\.resize\(/g)).toHaveLength(1);
  });
  it("covers the terminal without hiding it from the keyboard, a screen reader or the fit, and draws it as it appears", () => {
    expect(src).toMatch(/\(covered\) => \{\s*el\.toggleAttribute\("data-replaying", covered\);\s*if \(!covered\) sync\?\.appears\(\);\s*\}/);
    expect(src).toMatch(/onDropped: \(\) => replay\.dropped\(\)/);
    const css = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");
    // Opacity alone: display and visibility would take the focus and the text away, and the first also the measured size. The
    // background is the .xterm element's own, so only what is in it goes.
    const rule = /\.terminal-host\[data-replaying\] \.xterm > \* \{([^}]*)\}/.exec(css)?.[1]?.trim();
    expect(rule).toBe("opacity: 0;");
  });
  it("brings the prompts back once the replay is over", () => {
    expect(src).toMatch(/trackPrompts\(term, \(\) => gate\.replaying\)/);
    expect(src).toMatch(/\(\) => sentSizeRef\.current,\s*\(\) => \{\s*tracker\.replayed\(\);/);
  });
  it("takes the replay's scrollback back at the terminal's own resize", () => {
    expect(src).toMatch(/reportSize\(cols, rows\);\s*replay\.fitted\(\);/);
  });
  it("ends the replay before the line that says the core is gone, and with the terminal", () => {
    expect(src.indexOf("replay.stop();")).toBeGreaterThan(-1);
    expect(src.indexOf("replay.stop();")).toBeLessThan(src.indexOf("? ENDED_LINE"));
    expect(src).toContain("replay.dispose();");
  });
});

describe("TerminalView: the key handler", () => {
  const src = readFileSync(new URL("./TerminalView.tsx", import.meta.url), "utf8");
  const handler = /attachCustomKeyEventHandler\(\(e\) => \{([\s\S]*?)\n    \}\);/.exec(src)?.[1] ?? "";
  it("asks shortcutOwner who an app shortcut belongs to", () => {
    expect(handler).toContain("shortcutOwner(e, osOfPlatform(endpoint.platform))");
    expect(handler).not.toContain("sessionShortcut(");
  });
  it("keeps a shortcut pressed with AltGr from the window, whose own listener would run it and cancel the character", () => {
    expect(handler).toMatch(/owner === "terminal"\) \{\s*e\.stopPropagation\(\);\s*return true;/);
    expect(handler).toMatch(/owner === "app"\) return false;/);
  });
  it("keeps the paste keys from xterm, after the app's own shortcuts, which go by position", () => {
    expect(handler).toMatch(/if \(takePasteKey\(e, osOfPlatform\(endpoint\.platform\)\)\) return false;/);
    expect(handler.indexOf("takePasteKey(")).toBeGreaterThan(handler.indexOf("shortcutOwner("));
  });
});

describe("TerminalView: a paste", () => {
  const src = readFileSync(new URL("./TerminalView.tsx", import.meta.url), "utf8");
  const onPaste = /const onPaste = \(e: ClipboardEvent\) => \{([\s\S]*?)\n    \};/.exec(src)?.[1] ?? "";
  it("asks PowerShell's prompt to hold several lines whenever it isn't an image, also in a terminal that takes no images", () => {
    expect(onPaste).toMatch(/if \(!handler \|\| !file\) \{\s*takeHeldPaste\(e, term, heldLines\);\s*return;/);
    // Before xterm hears the event: the capture phase, for every way of pasting.
    expect(src).toContain('el.addEventListener("paste", onPaste, true);');
  });
  it("forgets the prompt when the core sends the screen anew, and with the terminal", () => {
    expect(/onReset: [\s\S]*?\n      \},/.exec(src)?.[0]).toContain("heldLines.reset();");
    expect(/const subs = \[([\s\S]*?)\];/.exec(src)?.[1]).toMatch(/\bheldLines,/);
  });
});

describe("TerminalView: the last line", () => {
  const src = readFileSync(new URL("./TerminalView.tsx", import.meta.url), "utf8");
  it("registers the terminal with its last-line state and the scroll there, and reports each change", () => {
    expect(src).toMatch(/const lastLine = trackLastLine\(term, \(\) => registration\.changed\(\)\);/);
    expect(src).toMatch(/registerTerminal\(tabId, \{[^}]*atLastLine: \(\) => lastLine\.current\(\),[^}]*scrollToLastLine: \(\) => term\.scrollToBottom\(\)/);
  });
  it("stops tracking with the terminal's other subscriptions", () => {
    const subs = /const subs = \[([\s\S]*?)\];/.exec(src)?.[1] ?? "";
    expect(subs).toMatch(/\blastLine,/);
  });
});

describe("TerminalView: options", () => {
  it("turns on xterm's proposed API, which the exit-code marks need (registerDecoration throws without it)", () => {
    const o = terminalOptions({ platform: "windows", fontFamily: "x", fontSize: 13, theme: {}, minimumContrastRatio: 1 });
    expect(o.allowProposedApi).toBe(true);
    expect(o.scrollback).toBe(10_000);
  });
});

describe("blockedInput", () => {
  it("is true for a live core while the session is paused: the keys are not sent, the bar is shown", () => {
    expect(blockedInput("live", true)).toBe(true);
  });
  it("is false for a running session, and false once the core is gone (nothing to say there)", () => {
    expect(blockedInput("live", false)).toBe(false);
    expect(blockedInput("ended", true)).toBe(false);
    expect(blockedInput("failed", true)).toBe(false);
  });
});

describe("isTerminalReport", () => {
  it("is true for focus reports and mouse reports, which the terminal sends by itself", () => {
    expect(isTerminalReport("\x1b[I")).toBe(true);
    expect(isTerminalReport("\x1b[O")).toBe(true);
    expect(isTerminalReport("\x1b[<0;12;5M")).toBe(true);
    expect(isTerminalReport("\x1b[<0;12;5m")).toBe(true);
    expect(isTerminalReport("\x1b[M !!")).toBe(true);
  });
  it("is false for keystrokes and pastes", () => {
    expect(isTerminalReport("a")).toBe(false);
    expect(isTerminalReport("\r")).toBe(false);
    expect(isTerminalReport("hello world")).toBe(false);
    expect(isTerminalReport("\x1b[A")).toBe(false);
  });
});


import { readFileSync } from "node:fs";
import { Terminal } from "@xterm/xterm";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { Endpoint } from "../../generated/Endpoint";
import { TerminalView, blockedInput, inputKind, isTerminalReport, terminalOptions, whilePaused } from "./TerminalView";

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
  it("tells a terminal only drawn again from one asked for, by every dependency but `visible` (#843)", () => {
    const src = readFileSync(new URL("./TerminalView.tsx", import.meta.url), "utf8");
    expect(src).toContain("const run = { visible, asks: [autoFocus, endpoint, tabId, focusToken, fontReady] };");
    expect(src).toContain("}, [autoFocus, visible, endpoint, tabId, focusToken, fontReady]);");
    expect(src).toContain("focusOnShow(before, run, shellTerminalFocused(document)) && focusOnChange(");
    // A run while hidden is remembered too: it is what a later drawing is compared with.
    expect(src.indexOf("lastRunRef.current = run;")).toBeGreaterThan(-1);
    expect(src.indexOf("lastRunRef.current = run;")).toBeLessThan(src.indexOf("if (!visible) return;"));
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

describe("whilePaused", () => {
  /** What the installed xterm sends by itself for `output`, and what becomes of each in a paused session. */
  const answers = async (output: string) => {
    const term = new Terminal({ cols: 80, rows: 24, allowProposedApi: true });
    const sent: [string, string][] = [];
    term.onData((data) => sent.push([data, whilePaused(data, false)]));
    await new Promise<void>((done) => term.write(output, done));
    return sent;
  };
  it("sends the terminal's answer to the question where the cursor is, whose program asked before the pause, and says nothing", async () => {
    // The first reads like F3 with a modifier.
    expect(await answers("PS>\x1b[6n")).toEqual([["\x1b[1;4R", "send"]]);
    expect(await answers("\r\n\r\nPS>\x1b[6n")).toEqual([["\x1b[3;4R", "send"]]);
  });
  it("says that the session is paused for every key, F3 with a modifier too, and sends none", () => {
    for (const key of ["a", "\r", "\x1b[A", "\x1b[1;2R"]) expect(whilePaused(key, true), key).toBe("say");
    // A paste or a dictated word comes without a key press.
    expect(whilePaused("hello", false)).toBe("say");
  });
  it("drops focus and mouse reports in silence", () => {
    expect(whilePaused("\x1b[I", false)).toBe("drop");
    expect(whilePaused("\x1b[<0;12;5M", false)).toBe("drop");
  });
  it("hears of each key press just before what xterm sends for it", () => {
    const src = readFileSync(new URL("./TerminalView.tsx", import.meta.url), "utf8");
    expect(src).toMatch(/term\.onKey\(\(\{ key \}\) => \(pressed = key\)\)/);
    expect(src).toMatch(/term\.onData\(\(d\) => \{\s*const typed = pressed === d;\s*pressed = null;/);
    expect(src).toMatch(/const then = whilePaused\(d, typed\);\s*if \(then === "send"\) socket\.sendInput\(d\);\s*else if \(then === "say"\) blockedRef\.current\?\.\(\);\s*return;/);
    // xterm's own order, which the above goes by: a new version may change it.
    const xterm = readFileSync(new URL("../../../node_modules/@xterm/xterm/src/browser/CoreBrowserTerminal.ts", import.meta.url), "utf8");
    expect(xterm).toMatch(/this\._onKey\.fire\(\{ key: result\.key, domEvent: event \}\);\s*this\._showCursor\(\);\s*this\.coreService\.triggerDataEvent\(result\.key, true\);/);
  });
});

describe("inputKind", () => {
  it("is the terminal's own word for all that the installed xterm says by itself", async () => {
    const term = new Terminal({ cols: 80, rows: 24, allowProposedApi: true });
    const sent: string[] = [];
    term.onData((data) => sent.push(data));
    // The cursor (twice), the status, the attributes, a mode, a setting, the version of what draws.
    await new Promise<void>((done) => term.write("\x1b[6n\x1b[?6n\x1b[5n\x1b[c\x1b[>c\x1b[?2004$p\x1bP$qm\x1b\\\x1b[>q", done));
    expect(sent.length).toBeGreaterThanOrEqual(7);
    // Colours and sizes, which it answers with a page to draw on; focus.
    const more = ["\x1b]11;rgb:0c0c/0c0c/0c0c\x1b\\", "\x1b]4;1;rgb:0000/0000/0000\x07", "\x1b[8;24;80t", "\x1b[I", "\x1b[O"];
    for (const data of [...sent, ...more]) expect(inputKind(data, false), JSON.stringify(data)).toBe("own");
  });
  it("is kept for a key, Enter and Alt+Enter and the ones that read like an answer or the wheel too", () => {
    for (const key of ["a", "\r", "\x1b\r", "\x1b[13;2u", "\x03", "\x1b", "\x1b[A", "\x1bOB", "\x1b[1;2R", "\x1b[1;5A"]) expect(inputKind(key, true), JSON.stringify(key)).toBe("kept");
  });
  it("is kept for a paste of one line, brackets and all, and for an input method's text, which come with no key", () => {
    for (const text of ["hello", "\x1b[200~ls\x1b[201~", "\x1b[200~\x1b[I\x1b[201~", "日本", "\x7f"]) expect(inputKind(text, false), JSON.stringify(text)).toBe("kept");
  });
  it("is left out for a paste with a line break, held for PowerShell's prompt or not: nobody pressed Enter for its lines", () => {
    for (const text of ["one\rtwo\r", "one\ntwo", "\x1b[200~one\rtwo\x1b[201~", "one\ufdd0two"]) expect(inputKind(text, false), JSON.stringify(text)).toBe("leftOut");
  });
  it("is the mouse for a report, and for the arrows of the wheel over a full-screen program and of Alt+click", () => {
    for (const data of ["\x1b[<0;12;5M", "\x1b[<35;12;5m", "\x1b[M !!", "\x1b[M \r!", "\x1b[A", "\x1bOB\x1bOB\x1bOB", "\x1b[D".repeat(5)]) expect(inputKind(data, false), JSON.stringify(data)).toBe("mouse");
  });
});

// ptySocket.test.ts runs the rules themselves; here, that the view says which is which and when nothing may wait.
describe("TerminalView: what is entered while there is no connection (#754)", () => {
  const src = readFileSync(new URL("./TerminalView.tsx", import.meta.url), "utf8");
  it("enters the person's input, saying what may wait, and sends the terminal's own", () => {
    expect(src).toMatch(/const kind = inputKind\(d, typed\);\s*if \(kind === "own"\) socket\.sendInput\(d\);\s*else socket\.enter\(d, kind\);/);
    expect(src.match(/socket\.enter\(/g)).toHaveLength(1);
    // The colour-scheme notices go past onData, as the terminal's own.
    expect(/trackColorSchemeMode\(\s*term,[^;]*;/.exec(src)?.[0].match(/socket\.sendInput\(d\)/g)).toHaveLength(2);
  });
  it("lets a pressed key past the replay's gate, though it reads like an answer", () => {
    expect(src).toMatch(/if \(!typed && !gate\.allows\(d\)\) return;/);
  });
  it("goes by the number it was made with, never by a later one", () => {
    expect(src).toMatch(/const madeFor = useRef\(generation\);/);
    expect(src.match(/madeFor\b/g)).toHaveLength(2);
    expect(src).toMatch(/elevatedRef\.current \? trustedSink\(tabId\) : null, madeFor\.current \?\? null\);/);
  });
  it("leaves out what waits once the tab is paused, and again when it goes on, for a drop during the pause", () => {
    expect(src).toMatch(/if \(!paused\) return;\s*const leaveOut = \(\) => socketRef\.current\?\.leaveOut\(\);\s*leaveOut\(\);\s*return leaveOut;\s*\}, \[paused\]\);/);
  });
  it("tells the app which later process the tab reached", () => {
    expect(src).toMatch(/onOtherProcess: \(process\) => otherRef\.current\?\.\(process\),/);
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


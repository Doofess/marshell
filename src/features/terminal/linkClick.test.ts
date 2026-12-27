import { readFileSync } from "node:fs";
import type { ILink, ILinkProvider } from "@xterm/xterm";
import { describe, expect, it, vi } from "vitest";
import { holdLinkClicks, holdsPress } from "./linkClick";
import { at, CLAUDE, mouseTerminal } from "./mouseFixtures";
import { holdRightButton } from "./rightButton";

const ctrl = { ctrlKey: true };

/** A provider with one link, as xterm asks for it; the pointer goes on and off through the link's own hover and leave. */
async function linkOf(provider: ILinkProvider): Promise<ILink> {
  const links = await new Promise<ILink[] | undefined>((done) => provider.provideLinks(1, done));
  return links![0]!;
}
const oneLink = (link: Partial<ILink> = {}): ILinkProvider => ({
  provideLinks: (_y, callback) => callback([{ text: "https://a.example", range: { start: { x: 1, y: 1 }, end: { x: 17, y: 1 } }, activate() {}, ...link }]),
});
const mouse = {} as MouseEvent;

describe("a Ctrl+click on a link in a program that reads the mouse", () => {
  it("is needed: xterm alone reports the press and the release to the program, whose link opens too", async () => {
    const { screen, reports } = await mouseTerminal(CLAUDE);
    screen.fire("mousedown", { ...at(4), ...ctrl, buttons: 1 });
    screen.fire("mouseup", { ...at(4), ...ctrl });
    expect(reports, "xterm changed: if it now keeps a click on a link from the program itself, delete holdLinkClicks").toEqual(["\x1b[<16;5;1M", "\x1b[<16;5;1m"]);
  });

  it("reports neither the press nor the release", async () => {
    const { term, screen, focus, reports } = await mouseTerminal(CLAUDE);
    const clicks = holdLinkClicks("windows");
    clicks.attach(term, screen as unknown as HTMLElement);
    const link = await linkOf(clicks.provider(oneLink()));
    link.hover!(mouse, link.text);
    const prevented = screen.fire("mousedown", { ...at(4), ...ctrl, buttons: 1 });
    screen.fire("mouseup", { ...at(4), ...ctrl });
    expect(reports).toEqual([]);
    // What xterm does on every press: the terminal has the keyboard, and the browser starts nothing of its own.
    expect(prevented).toBe(true);
    expect(focus).toHaveBeenCalledTimes(1);
  });

  /** The pointer on a link Marshell opens, in Claude Code's mouse mode unless `modes` says otherwise. */
  async function overLink(modes = CLAUDE) {
    const t = await mouseTerminal(modes);
    const clicks = holdLinkClicks("windows");
    clicks.attach(t.term, t.screen as unknown as HTMLElement);
    holdRightButton(t.term, "windows", t.element as unknown as HTMLElement, t.screen as unknown as HTMLElement);
    const link = await linkOf(clicks.provider(oneLink()));
    link.hover!(mouse, link.text);
    return { ...t, clicks, link };
  }

  it("reports a press beside the link, once the pointer has left it", async () => {
    const { screen, reports, link } = await overLink();
    link.leave!(mouse, link.text);
    screen.fire("mousedown", { ...at(30), ...ctrl, buttons: 1 });
    screen.fire("mouseup", { ...at(30), ...ctrl });
    expect(reports).toEqual(["\x1b[<16;31;1M", "\x1b[<16;31;1m"]);
  });

  it("reports a plain click, a plain drag and the middle button on the link as before, and never the right one", async () => {
    const { screen, reports } = await overLink();
    screen.fire("mousedown", { ...at(4), buttons: 1 });
    screen.fire("mousemove", { ...at(9), buttons: 1 });
    screen.fire("mouseup", at(9));
    expect(reports.splice(0)).toEqual(["\x1b[<0;5;1M", "\x1b[<32;10;1M", "\x1b[<0;10;1m"]);
    screen.fire("mousedown", { ...at(4), ...ctrl, button: 2, buttons: 2 });
    screen.fire("mouseup", { ...at(4), ...ctrl, button: 2 });
    expect(reports).toEqual([]);
    screen.fire("mousedown", { ...at(4), ...ctrl, button: 1, buttons: 4 });
    screen.fire("mouseup", { ...at(4), ...ctrl, button: 1 });
    expect(reports).toEqual(["\x1b[<17;5;1M", "\x1b[<17;5;1m"]);
  });

  it("reports nothing of a held press that is dragged off the link and released elsewhere, and the next click again", async () => {
    const { doc, screen, reports, link } = await overLink();
    screen.fire("mousedown", { ...at(4), ...ctrl, buttons: 1 });
    link.leave!(mouse, link.text);
    screen.fire("mousemove", { ...at(30), ...ctrl, buttons: 1 });
    // Outside the terminal: xterm would hear it on the document.
    doc.fire("mouseup", { ...at(40), ...ctrl });
    expect(reports).toEqual([]);
    screen.fire("mousedown", { ...at(30), buttons: 1 });
    screen.fire("mouseup", at(30));
    expect(reports).toEqual(["\x1b[<0;31;1M", "\x1b[<0;31;1m"]);
  });

  it.each([
    ["middle", 1, 4],
    ["right", 2, 2],
  ])("never reports the release of a held press, also with the %s button pressed during it", async (_name, button, bit) => {
    const { screen, reports } = await overLink();
    screen.fire("mousedown", { ...at(4), ...ctrl, buttons: 1 });
    screen.fire("mousedown", { ...at(4), ...ctrl, button, buttons: 1 | bit });
    screen.fire("mouseup", { ...at(4), ...ctrl, button, buttons: 1 });
    screen.fire("mouseup", { ...at(4), ...ctrl });
    expect(reports).toEqual([]);
  });

  it("reports the press too when a reported button is already down, since its release will be reported", async () => {
    const { screen, reports } = await overLink();
    screen.fire("mousedown", { ...at(4), ...ctrl, button: 1, buttons: 4 });
    screen.fire("mousedown", { ...at(4), ...ctrl, buttons: 5 });
    screen.fire("mouseup", { ...at(4), ...ctrl, buttons: 4 });
    screen.fire("mouseup", { ...at(4), ...ctrl, button: 1 });
    expect(reports).toEqual(["\x1b[<17;5;1M", "\x1b[<16;5;1M", "\x1b[<16;5;1m", "\x1b[<17;5;1m"]);
  });

  it("holds the press while the right button is down, which is never reported", async () => {
    const { screen, reports } = await overLink();
    screen.fire("mousedown", { ...at(4), ...ctrl, button: 2, buttons: 2 });
    screen.fire("mousedown", { ...at(4), ...ctrl, buttons: 3 });
    screen.fire("mouseup", { ...at(4), ...ctrl, buttons: 2 });
    screen.fire("mouseup", { ...at(4), ...ctrl, button: 2 });
    expect(reports).toEqual([]);
  });

  it("clears a selection, as the report did", async () => {
    const { term, screen } = await overLink();
    const clear = vi.spyOn(term, "clearSelection").mockImplementation(() => {});
    screen.fire("mousedown", { ...at(4), ...ctrl, buttons: 1 });
    expect(clear).toHaveBeenCalledTimes(1);
  });

  it("leaves the press to xterm where no program reads the mouse", async () => {
    const { doc, screen, focus } = await overLink("");
    const heard = vi.fn();
    doc.addEventListener("mousedown", heard);
    screen.fire("mousedown", { ...at(4), ...ctrl, buttons: 1 });
    expect(heard).toHaveBeenCalledTimes(1);
    // Once, by xterm itself.
    expect(focus).toHaveBeenCalledTimes(1);
  });

  it("holds a drawn link (OSC 8) only when Marshell opens its address, and passes the pointer on", async () => {
    const { screen, reports, clicks, link } = await overLink();
    link.leave!(mouse, link.text);
    const inner = { activate: vi.fn(), hover: vi.fn(), leave: vi.fn() };
    const handler = clicks.handler(inner);
    const range = link.range;
    const click = () => {
      screen.fire("mousedown", { ...at(4), ...ctrl, buttons: 1 });
      screen.fire("mouseup", { ...at(4), ...ctrl });
      return reports.splice(0).length;
    };
    handler.hover!(mouse, "https://a.example/x", range);
    expect(click()).toBe(0);
    handler.leave!(mouse, "https://a.example/x", range);
    expect(click()).toBe(2);
    handler.hover!(mouse, "mailto:a@b.example", range);
    expect(click()).toBe(2);
    handler.activate(mouse, "https://a.example/x", range);
    expect(inner.hover).toHaveBeenCalledTimes(2);
    expect(inner.leave).toHaveBeenCalledTimes(1);
    expect(inner.activate).toHaveBeenCalledWith(mouse, "https://a.example/x", range);
  });
});

describe("holdsPress", () => {
  const press = { button: 0, buttons: 1, ctrlKey: false, metaKey: false, shiftKey: false };
  const on = { overLink: true, readsMouse: true, held: false };
  it("goes by Ctrl, and by Cmd on macOS", () => {
    expect(holdsPress({ ...press, ctrlKey: true }, { ...on, platform: "linux" })).toBe(true);
    expect(holdsPress({ ...press, metaKey: true }, { ...on, platform: "linux" })).toBe(false);
    expect(holdsPress({ ...press, metaKey: true }, { ...on, platform: "macos" })).toBe(true);
    expect(holdsPress({ ...press, ctrlKey: true }, { ...on, platform: "macos" })).toBe(false);
  });
  it("leaves a press with Shift to xterm's selection, which reports nothing; on macOS Shift starts none", () => {
    expect(holdsPress({ ...press, ctrlKey: true, shiftKey: true }, { ...on, platform: "windows" })).toBe(false);
    expect(holdsPress({ ...press, metaKey: true, shiftKey: true }, { ...on, platform: "macos" })).toBe(true);
  });
});

// No DOM here, so TerminalView's effect never runs; the source is checked instead.
describe("TerminalView: a Ctrl+click on a link", () => {
  const src = readFileSync(new URL("./TerminalView.tsx", import.meta.url), "utf8");
  it("holds all three kinds of link", () => {
    expect(src).toMatch(/linkHandler = linkClicks\.handler\(webLinkHandler\(/);
    expect(src).toMatch(/registerLinkProvider\(linkClicks\.provider\(urlLinkProvider\(/);
    expect(src).toMatch(/registerLinkProvider\(linkClicks\.provider\(pathLinkProvider\(/);
  });
  it("listens on the screen after xterm, whose own link code has to hear the press first", () => {
    expect(src.indexOf("linkClicks.attach(")).toBeGreaterThan(src.indexOf("term.open(el)"));
  });
});

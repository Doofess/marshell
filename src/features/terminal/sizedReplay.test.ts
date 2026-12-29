import { Terminal } from "@xterm/xterm";
import { describe, expect, it, vi } from "vitest";
import { ReplayGate } from "./replayGate";
import { SizedReplay } from "./sizedReplay";

type Size = { cols: number; rows: number };
const PANEL: Size = { cols: 36, rows: 8 };
const TALLER: Size = { cols: 36, rows: 14 };
const TAB: Size = { cols: 120, rows: 40 };

const open = (size: Size) => new Terminal({ ...size, allowProposedApi: true, scrollback: 10_000 });
/** Waits until xterm has parsed everything given to it so far. */
const parsed = (term: Terminal) => new Promise<void>((done) => term.write("", done));
const sizeOf = (term: Terminal): Size => ({ cols: term.cols, rows: term.rows });

/** Every line of the ordinary screen and its history, without the blank ones at the end. */
function lines(term: Terminal): string[] {
  const buffer = term.buffer.normal;
  const all = Array.from({ length: buffer.length }, (_, y) => buffer.getLine(y)?.translateToString(true) ?? "");
  while (all.at(-1) === "") all.pop();
  return all;
}

/** A window's terminal: its replay, and every size it told the core. `own` is the size its place in the window has. */
function windowTerminal(term: Terminal, own: () => Size) {
  const gate = new ReplayGate();
  const told: Size[] = [];
  const settle = vi.fn(() => {
    expect(replay.active).toBe(false);
    term.resize(own().cols, own().rows);
  });
  const replay = new SizedReplay(term, gate, settle);
  term.onResize(({ cols, rows }) => {
    if (!replay.active) told.push({ cols, rows });
  });
  let at = 0;
  return {
    gate,
    replay,
    settle,
    told,
    /** The core's frames, as the socket's handlers pass them on. */
    live: (seq: number) => gate.live(seq),
    size: (size: Size) => replay.size(size),
    output: (text: string) => {
      const end = (at += text.length);
      term.write(text, () => replay.parsed(end));
    },
  };
}

// What ConPTY sends places text by row, counted for the size the program has: here the shell's line at the panel's sixth row.
const HISTORY = Array.from({ length: 12 }, (_, i) => `line ${i + 1}\r\n`).join("") + "PS>";
const AT_THE_PROMPT = "\x1b[8;4H command\r\nresult\r\nPS>";
const WHOLE = [...Array.from({ length: 12 }, (_, i) => `line ${i + 1}`), "PS> command", "result", "PS>"];

describe("SizedReplay", () => {
  it("is needed: output of a small terminal lands on older lines in a larger one", async () => {
    const term = open(TAB);
    term.write(HISTORY + AT_THE_PROMPT);
    await parsed(term);
    expect(lines(term)).not.toEqual(WHOLE);
  });

  it("draws the Sidebar Shell's output at the panel's size, then takes the tab's own", async () => {
    const term = open(TAB);
    const w = windowTerminal(term, () => TAB);
    w.live((HISTORY + AT_THE_PROMPT).length);
    w.size(PANEL);
    w.output(HISTORY);
    w.output(AT_THE_PROMPT);
    await parsed(term);
    expect(lines(term)).toEqual(WHOLE);
    expect(sizeOf(term)).toEqual(TAB);
    expect(w.settle).toHaveBeenCalledTimes(1);
  });

  it("takes each size between the bytes around it, though xterm parses them later", async () => {
    const term = open(TAB);
    const w = windowTerminal(term, () => TAB);
    const seen: string[] = [];
    // The parser meets these marks at their place in the stream.
    term.parser.registerOscHandler(133, (name) => (seen.push(`${name} ${term.cols}x${term.rows}`), false));
    const mark = (name: string) => `\x1b]133;${name}\x07`;
    w.live(4 * mark("a").length);
    w.size(PANEL);
    w.output(mark("a"));
    w.output(mark("b"));
    w.size(TALLER);
    w.output(mark("c"));
    w.size(PANEL);
    w.output(mark("d"));
    w.output(mark("e"));
    expect(seen).toEqual([]);
    await parsed(term);
    // The last one is live output, so the terminal has its own size again.
    expect(seen).toEqual(["a 36x8", "b 36x8", "c 36x14", "d 36x8", "e 120x40"]);
  });

  it("tells the core none of the replay's sizes, and holds every fit until the replay is over", async () => {
    const term = open(TAB);
    const w = windowTerminal(term, () => ({ cols: 100, rows: 30 }));
    expect(w.replay.active).toBe(false);
    w.live(6);
    expect(w.replay.active).toBe(true);
    w.size(PANEL);
    w.output("one");
    w.size(TALLER);
    w.output("two");
    expect(w.replay.active).toBe(true);
    await parsed(term);
    expect(w.replay.active).toBe(false);
    expect(w.told).toEqual([{ cols: 100, rows: 30 }]);
  });

  it("has nothing to do when the core has nothing to replay", async () => {
    const term = open(TAB);
    const w = windowTerminal(term, () => TAB);
    w.live(0);
    expect(w.replay.active).toBe(false);
    w.output("hello");
    await parsed(term);
    expect(w.settle).not.toHaveBeenCalled();
  });

  it("goes on in the middle after a reconnect, at the size the output was written for", async () => {
    const term = open(PANEL);
    const w = windowTerminal(term, () => TALLER);
    w.live(0);
    w.output(HISTORY);
    await parsed(term);
    // The panel grew while the socket was down, and the shell went on at the old size.
    term.resize(TALLER.cols, TALLER.rows);
    w.live((HISTORY + AT_THE_PROMPT).length);
    w.size(PANEL);
    w.output(AT_THE_PROMPT);
    await parsed(term);
    expect(lines(term)).toEqual(WHOLE);
    expect(sizeOf(term)).toEqual(TALLER);
  });

  it("draws a reset's screen at its size, also when no replay is due", async () => {
    const term = open(TAB);
    const w = windowTerminal(term, () => TAB);
    w.size(PANEL);
    term.write("\x1b[H\x1b[Jone\x1b[8;1Hlast", () => {
      expect(sizeOf(term)).toEqual(PANEL);
      expect(w.replay.active).toBe(true);
      w.replay.parsed(500);
    });
    await parsed(term);
    expect(w.settle).toHaveBeenCalledTimes(1);
    expect(sizeOf(term)).toEqual(TAB);
  });

  /** The owner's case: a harness starts in the Sidebar Shell, the shell becomes a tab, and the program is left there. */
  it("gives the shell's lines back whole when a full-screen program from the panel is left in the tab", async () => {
    const term = open(TAB);
    const w = windowTerminal(term, () => TAB);
    const program = "\x1b[8;4H harness\r\n\x1b[?1049h\x1b[2J\x1b[Hdrawing\x1b[8;1H> ";
    w.live((HISTORY + program).length);
    w.size(PANEL);
    w.output(HISTORY + program);
    await parsed(term);
    expect(term.buffer.active.type).toBe("alternate");
    expect(sizeOf(term)).toEqual(TAB);
    w.output("\x1b[2J\x1b[Hdrawing larger\x1b[?1049lresume\r\nPS>");
    await parsed(term);
    expect(term.buffer.active.type).toBe("normal");
    expect(lines(term)).toEqual([...WHOLE.slice(0, 12), "PS> harness", "resume", "PS>"]);
  });

  it("keeps a full-screen program's top rows in a replayed shrink, as the live terminal did", async () => {
    const term = open(TAB);
    const w = windowTerminal(term, () => PANEL);
    const drawn = "\x1b[?1049h\x1b[2;1HHELLO\x1b[14;1H> ";
    w.live(drawn.length + 1);
    w.size(TALLER);
    w.output(drawn);
    w.size(PANEL);
    w.output("x");
    await parsed(term);
    // The rows went from the bottom, and the cursor's with them (topAnchor.ts).
    expect(term.buffer.active.getLine(1)?.translateToString(true)).toBe("HELLO");
    expect(term.buffer.active.getLine(7)?.translateToString(true)).toBe("  x");
  });

  it("gives the terminal its own size back when the core ends in the middle of a replay", async () => {
    const term = open(TAB);
    const w = windowTerminal(term, () => TAB);
    w.live(500);
    w.size(PANEL);
    w.output("half");
    w.replay.stop();
    await parsed(term);
    expect(w.replay.active).toBe(false);
    expect(sizeOf(term)).toEqual(TAB);
    // Nothing was replaying: there is nothing to give back.
    w.replay.stop();
    await parsed(term);
    expect(w.settle).toHaveBeenCalledTimes(1);
  });

  it("leaves a terminal that went away alone", async () => {
    const term = open(TAB);
    const w = windowTerminal(term, () => TAB);
    w.live(5);
    w.size(PANEL);
    w.output("hello");
    w.replay.dispose();
    await parsed(term);
    expect(w.settle).not.toHaveBeenCalled();
    expect(sizeOf(term)).toEqual(TAB);
  });
});

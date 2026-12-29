import { Terminal } from "@xterm/xterm";
import { describe, expect, it, vi } from "vitest";
import { ReplayGate } from "./replayGate";
import { SizedReplay } from "./sizedReplay";
import { topAnchoredResize } from "./topAnchor";
import { windowsPty } from "./windowsPty";

type Size = { cols: number; rows: number };
const PANEL: Size = { cols: 36, rows: 8 };
const TALLER: Size = { cols: 36, rows: 14 };
const TAB: Size = { cols: 120, rows: 40 };

/** As the app's terminals are on Windows, whose ConPTY the replay is for (windowsPty.ts). */
const open = (size: Size) => new Terminal({ ...size, allowProposedApi: true, scrollback: 10_000, windowsPty: windowsPty("windows") });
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

/**
 * A window's terminal: its replay, and every size it told the core. `own` is the size its place in the window has, null for one
 * that was never shown.
 */
function windowTerminal(term: Terminal, own: () => Size | null) {
  const gate = new ReplayGate();
  const told: Size[] = [];
  const settle = vi.fn(() => expect(replay.active).toBe(false));
  const replay = new SizedReplay(term, gate, own, settle);
  term.onResize(({ cols, rows }) => {
    if (replay.active) return;
    told.push({ cols, rows });
    replay.fitted();
  });
  let at = 0;
  return {
    gate,
    replay,
    settle,
    told,
    /** The core's frames, as the socket's handlers pass them on. No size after the last output is the size that has, told again. */
    live: (seq: number, ...sizes: Size[]) => replay.live(seq, ...sizes),
    size: (...sizes: Size[]) => replay.size(...sizes),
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
    // Not its own either: the core has that already.
    expect(sizeOf(term)).toEqual({ cols: 100, rows: 30 });
    expect(w.told).toEqual([]);
  });

  /** `count` lines of `length` characters: at the panel's width each takes several rows. */
  const log = (count: number, length: number) => Array.from({ length: count }, (_, i) => `log ${i + 1} `.padEnd(length, "x") + "\r\n").join("");
  const logLines = (term: Terminal) => lines(term).filter((line) => line.startsWith("log "));
  const WIDE: Size = { cols: 183, rows: 49 };

  it("keeps every line a tab of its own width would, though they take several rows at the panel's", async () => {
    const text = log(5000, 150);
    const term = open(WIDE);
    const w = windowTerminal(term, () => WIDE);
    w.live(text.length);
    w.size(PANEL);
    w.output(text);
    await parsed(term);
    expect(logLines(term)).toHaveLength(5000);
    expect(term.options.scrollback).toBe(10_000);
  });

  it("keeps no more than the terminal that lived through it once the replay is over", async () => {
    const text = log(12_000, 20);
    const term = open(WIDE);
    const lived = open(PANEL);
    const w = windowTerminal(term, () => WIDE);
    w.live(text.length);
    w.size(PANEL);
    w.output(text);
    lived.write(text);
    await Promise.all([parsed(term), parsed(lived)]);
    lived.resize(WIDE.cols, WIDE.rows);
    expect(lines(term)).toEqual(lines(lived));
    // Ten thousand rows of history, and the screen: the panel's eight rows with the empty ones the tab adds below them.
    expect(term.buffer.normal.length).toBe(10_049);
    expect(logLines(term)).toHaveLength(10_007);
  });

  /** The screen, row by row. */
  const screen = (term: Terminal) => Array.from({ length: term.rows }, (_, y) => term.buffer.active.getLine(term.buffer.active.baseY + y)?.translateToString(true));
  /** A program in the middle of its work: what it drew, and what it draws next without looking again. */
  const PROGRAMS: [string, string, string][] = [
    // Rows 1 to 13 scroll above a line of the program's own: apt's progress bar, tmux.
    ["a line of its own at the bottom", "one\r\ntwo\r\n\x1b[1;13r\x1b[14;1H[ status line ]\x1b[13;1Hbefore", "\r\nafter 1\r\nafter 2\r\nafter 3"],
    ["the same on the alternate screen", "\x1b[?1049h\x1b[H\x1b[1;13r\x1b[14;1H[ status line ]\x1b[13;1Hbefore", "\r\nafter 1\r\nafter 2\r\nafter 3"],
    ["a cursor waiting past the last column", "x".repeat(35) + "Y", "Z next"],
  ];

  it("leaves a running program's scroll region and waiting cursor alone when the size stays the same", async () => {
    for (const [name, drawn, next] of PROGRAMS) {
      const live = open(TALLER);
      live.write(drawn + next);
      const term = open(TALLER);
      const w = windowTerminal(term, () => TALLER);
      w.live(drawn.length);
      w.size(TALLER);
      w.output(drawn);
      w.output(next);
      await Promise.all([parsed(live), parsed(term)]);
      expect(screen(term), name).toEqual(screen(live));
      // The socket drops and comes back, with output meanwhile.
      const at = drawn.length + next.length;
      live.write(drawn + next);
      w.live(at + drawn.length);
      w.size(TALLER);
      w.output(drawn);
      w.output(next);
      await Promise.all([parsed(live), parsed(term)]);
      expect(screen(term), `${name}, after a reconnect`).toEqual(screen(live));
    }
  });

  it("leaves a running program what the same sizes left it in the terminal that lived through them", async () => {
    const narrower = { cols: 30, rows: 14 };
    const wider = { cols: 60, rows: 14 };
    for (const [name, drawn, next] of PROGRAMS) {
      for (const sizes of [[TALLER, wider], [wider, TALLER], [narrower, TALLER, wider], [TALLER, TAB, TALLER], [TALLER, TAB, narrower, TAB]]) {
        const live = open(TAB);
        const term = open(TAB);
        const w = windowTerminal(term, () => TAB);
        w.live((drawn + next).length * sizes.length);
        for (const size of sizes) {
          await parsed(live);
          // As every fit in the app does (TerminalView.tsx): xterm alone keeps hidden rows on the alternate screen (#753).
          topAnchoredResize(live, size);
          live.write(drawn + next);
          w.size(size);
          w.output(drawn + next);
        }
        await parsed(live);
        topAnchoredResize(live, TAB);
        live.write(next);
        w.output(next);
        await Promise.all([parsed(live), parsed(term)]);
        const which = `${name}: ${sizes.map(({ cols }) => cols).join(", ")}`;
        expect(screen(term), which).toEqual(screen(live));
        expect(lines(term), which).toEqual(lines(live));
        expect(term.options.scrollback, which).toBe(10_000);
      }
    }
  });

  it("keeps the history through every size between, and holds only what that size needs", async () => {
    const text = log(5000, 150);
    const term = open(WIDE);
    const w = windowTerminal(term, () => WIDE);
    const scrollback: [number, number | undefined][] = [];
    const heard = () => term.write("", () => scrollback.push([term.cols, term.options.scrollback]));
    w.live(text.length + 3);
    for (const [cols, output] of [[36, text], [100, "a"], [183, "b"], [36, "c"]] as const) {
      w.size({ cols, rows: 14 });
      heard();
      w.output(output);
    }
    await parsed(term);
    // Ten thousand rows and the screen's own, times the rows that one of the tab's takes; at the tab's own width its own setting.
    expect(scrollback).toEqual([[36, 60_294], [100, 20_098], [183, 10_000], [36, 60_294]]);
    expect(logLines(term)).toHaveLength(5000);
  });

  it("widens a very long history in steps, since xterm widens every row before it joins them", async () => {
    const text = log(3000, 490);
    for (const [cols, steps] of [[183, [183]], [500, [72, 144, 288, 500]]] as const) {
      const term = open({ cols, rows: 49 });
      const w = windowTerminal(term, () => ({ cols, rows: 49 }));
      const sizes: number[] = [];
      term.onResize((size) => sizes.push(size.cols));
      w.live(text.length);
      w.size(PANEL);
      w.output(text);
      await parsed(term);
      expect(sizes).toEqual([36, ...steps]);
      expect(logLines(term)).toHaveLength(3000);
    }
  });

  /** The panel dragged to a new width and back `times` times, a prompt drawn at each, with `text` spread over them. */
  async function dragged(text: string, times: number) {
    const term = open(WIDE);
    const w = windowTerminal(term, () => WIDE);
    const redraw = "\x1b[14;1H\x1b[KPS>\r\x1b[K";
    // Every line of `log` is as long as the first, so each piece ends with one.
    const line = text.indexOf("\n") + 1;
    const cut = (i: number) => Math.floor((i * text.length) / times / line) * line;
    const pieces = Array.from({ length: times }, (_, i) => text.slice(cut(i), cut(i + 1)));
    w.live(text.length + redraw.length * times * 2);
    // What one resize costs is the rows it goes through.
    let rows = 0;
    term.onResize(() => (rows += term.buffer.normal.length));
    for (const piece of pieces) {
      w.size({ cols: 40, rows: 14 });
      w.output(redraw);
      w.size(TALLER);
      w.output(redraw + piece);
    }
    await parsed(term);
    expect(w.replay.active).toBe(false);
    expect(term.options.scrollback).toBe(10_000);
    return { term, rows };
  }

  it("keeps every line of 1 MB of output, however many sizes it was written at", async () => {
    const { term, rows } = await dragged(log(6_500, 150), 100);
    // More than the work a longer output is allowed.
    expect(rows).toBeGreaterThan(2_500_000);
    expect(logLines(term)).toHaveLength(6_500);
  }, 20_000);

  it("drops the oldest lines of a longer output rather than draw a long history again at each of its many sizes", async () => {
    const text = log(26_000, 150);
    const { term, rows } = await dragged(text, 100);
    // Without that, its two hundred sizes go through 8 million rows.
    expect(rows).toBeLessThan(5_000_000);
    // The last of it is there, a megabyte at least.
    const kept = logLines(term);
    expect(kept.at(-1)).toMatch(/^log 26000 /);
    expect(kept.length).toBeGreaterThan(6_890);
    // A few sizes cost little, so nothing goes for them: as many lines as the tab's own ten thousand rows hold.
    expect(logLines((await dragged(text, 5)).term).length).toBeGreaterThan(9_900);
  }, 20_000);

  it("keeps ten thousand rows, as many as the terminal's own scrollback, when it drops the oldest", async () => {
    // Each line takes five rows at both widths, and what follows them is over a megabyte and adds no line.
    const text = log(13_000, 150);
    const rest = "\rPS> ".repeat(220_000);
    const term = open(WIDE);
    const w = windowTerminal(term, () => WIDE);
    w.live(text.length + rest.length);
    w.size(PANEL);
    w.output(text);
    for (let i = 0; i < 20; i++) {
      w.size({ cols: 35, rows: 8 });
      w.size(PANEL);
    }
    w.output(rest);
    await parsed(term);
    expect(w.replay.active).toBe(false);
    // Those rows, and the seven above the prompt on the screen: 2,001 whole lines and two rows of one more.
    const kept = logLines(term);
    expect(kept).toHaveLength(2_001);
    expect(kept.at(-1)).toMatch(/^log 13000 /);
  }, 20_000);

  it("gives the scrollback back however the replay ends", async () => {
    const ends: [string, (w: ReturnType<typeof windowTerminal>, term: Terminal) => void][] = [
      ["the core ended", (w) => w.replay.stop()],
      ["the terminal went away", (w, term) => term.write("", () => w.replay.dispose())],
      [
        "the socket dropped and came back",
        (w) => {
          w.live(8);
          w.size(PANEL);
          w.output("rest");
        },
      ],
      [
        "a reset came in the middle",
        (w, term) => {
          term.reset();
          w.size(TALLER);
          term.write("screen", () => w.replay.parsed(900));
        },
      ],
    ];
    for (const [name, end] of ends) {
      const term = open(TAB);
      const w = windowTerminal(term, () => TAB);
      w.live(500);
      w.size(PANEL);
      w.output("half");
      await parsed(term);
      expect(term.options.scrollback, name).toBeGreaterThan(10_000);
      end(w, term);
      await parsed(term);
      expect(term.options.scrollback, name).toBe(10_000);
      expect(term.buffer.normal.length, name).toBeLessThanOrEqual(10_000 + term.rows);
    }
  });

  it("leaves a terminal that was never shown at the size live output starts with", async () => {
    // The panel grew after its last output, so no output in the replay is of that size.
    const term = open({ cols: 80, rows: 24 });
    const w = windowTerminal(term, () => null);
    w.live(HISTORY.length, TALLER);
    w.size(PANEL);
    w.output(HISTORY);
    w.output("\x1b[14;1Hlive");
    await parsed(term);
    expect(sizeOf(term)).toEqual(TALLER);
    expect(w.told).toEqual([]);
    expect(term.buffer.active.getLine(term.buffer.active.baseY + 13)?.translateToString(true)).toBe("live");
    // A reset is of a later time than that.
    w.size(TAB);
    term.write("screen", () => w.replay.parsed(900));
    await parsed(term);
    expect(sizeOf(term)).toEqual(TAB);
  });

  /** The prompt's row in a terminal as large as `own`, and whether it is still replaying. */
  const promptRow = (term: Terminal) => term.buffer.active.cursorY + 1;
  const SHORT: Size = { cols: 120, rows: 8 };

  it("takes the sizes that came after the last output also when the connection was lost in between", async () => {
    // Twelve lines and the prompt stand in 40 rows; at 8 rows five of them go, and stay in the history.
    const cuts: [string, (w: ReturnType<typeof windowTerminal>) => void][] = [
      ["before the last output", (w) => (w.live(HISTORY.length, SHORT, TAB), w.size(TAB), w.output(HISTORY.slice(0, 20)))],
      ["before any output", (w) => (w.live(HISTORY.length, SHORT, TAB), w.size(TAB))],
      ["before LIVE", () => {}],
    ];
    for (const [name, first] of cuts) {
      const term = open(TAB);
      const w = windowTerminal(term, () => TAB);
      first(w);
      w.replay.dropped();
      await parsed(term);
      expect(promptRow(term), name).toBeLessThan(8);
      // Back, from where it had got to.
      const got = name === "before the last output" ? 20 : 0;
      w.live(HISTORY.length, SHORT, TAB);
      w.size(TAB);
      w.output(HISTORY.slice(got));
      await parsed(term);
      expect(w.replay.active, name).toBe(false);
      expect(sizeOf(term), name).toEqual(TAB);
      expect(promptRow(term), name).toBe(8);
      expect(lines(term), name).toEqual([...WHOLE.slice(0, 12), "PS>"]);
      // Lost and back once more, with nothing new: the terminal has lived through them all, and nothing touches it.
      term.write("\x1b[1;5r");
      const resized = vi.fn();
      term.onResize(resized);
      w.replay.dropped();
      w.live(HISTORY.length, SHORT, TAB);
      await parsed(term);
      expect(w.replay.active, name).toBe(false);
      expect(resized, name).not.toHaveBeenCalled();
    }
  });

  it("draws a reset's screen as it came, also when a shorter size was told for its very place", async () => {
    // The core's screen has been that short already.
    const screens = ["\x1b[H\x1b[Jone\r\ntwo\r\nPS> ", "\x1b[H\x1b[JPS> vim\x1b[m\x1b[?1049h\x1b[H\x1b[Jtext\x1b[8;1Hbar"];
    for (const drawn of screens) {
      const alone = open(TAB);
      alone.write(drawn);
      const term = open(TAB);
      const w = windowTerminal(term, () => TAB);
      w.live(500, SHORT, TAB);
      w.size(TAB);
      term.write(drawn, () => w.replay.parsed(500));
      await Promise.all([parsed(alone), parsed(term)]);
      expect(w.replay.active).toBe(false);
      expect(screen(term)).toEqual(screen(alone));
      expect(term.buffer.active.cursorY).toBe(alone.buffer.active.cursorY);
    }
  });

  it("keeps the lines of a terminal that was never shown until it is, then no more than any other", async () => {
    const text = log(5000, 150);
    const drawn = "\x1b[1;13r\x1b[14;1H[ status line ]\x1b[13;1H";
    const term = open({ cols: 80, rows: 24 });
    let own: Size | null = null;
    const w = windowTerminal(term, () => own);
    w.live(text.length + drawn.length, TALLER);
    w.size(TALLER);
    w.output(text + drawn);
    w.output("\r\nafter");
    await parsed(term);
    expect(sizeOf(term)).toEqual(TALLER);
    // The program is still running at that size, so its own line stays where it is.
    expect(screen(term).slice(-2)).toEqual(["after", "[ status line ]"]);
    // Three of the panel's rows for each of the ten thousand a hidden terminal keeps at xterm's 80 columns, and no more.
    expect(term.options.scrollback).toBe(30_072);
    // Shown: the fit gives it the tab's size.
    own = WIDE;
    term.resize(WIDE.cols, WIDE.rows);
    expect(logLines(term).length).toBeGreaterThan(4_980);
    expect(term.options.scrollback).toBe(10_000);
    expect(w.told).toEqual([WIDE]);
  });

  it("gives the scrollback back at the first fit that changes the size, also after another replay", async () => {
    const term = open({ cols: 80, rows: 24 });
    let own: Size | null = null;
    const w = windowTerminal(term, () => own);
    w.live(5, PANEL);
    w.size(PANEL);
    w.output("hello");
    await parsed(term);
    // Shown in a panel of the very size the program has: no resize, and the socket drops and comes back.
    own = PANEL;
    w.live(9, PANEL);
    w.size(PANEL);
    w.output("more");
    await parsed(term);
    expect(w.replay.active).toBe(false);
    term.resize(TALLER.cols, TALLER.rows);
    expect(term.options.scrollback).toBe(10_000);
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

  it("draws on when a full-screen program scrolled in the small panel, and the terminal grew twice", async () => {
    // Without the limit in topAnchor.ts xterm throws while it parses this, and shows nothing more (#753).
    const own: Size = { cols: 36, rows: 26 };
    const draw = (rows: number, word: string) => "\x1b[H\x1b[2J" + Array.from({ length: rows }, (_, i) => `\x1b[${i + 1};1H${word} ${i + 1}`).join("");
    // As vim scrolls: every row but the last, its status line.
    const scroll = (rows: number, count: number) => `\x1b[1;${rows - 1}r\x1b[${rows - 1};1H${"\r\nmore".repeat(count)}\x1b[r`;
    const parts: [Size, string][] = [
      [{ cols: 36, rows: 10 }, `\x1b[?1049h${draw(10, "small")}${scroll(10, 6)}\x1b[4;1H`],
      [{ cols: 36, rows: 24 }, `${draw(24, "larger")}\x1b[23;1H`],
      [own, draw(26, "own") + scroll(26, 8)],
    ];
    const term = open(own);
    const w = windowTerminal(term, () => own);
    w.live(parts.reduce((sum, [, text]) => sum + text.length, 0), own);
    for (const [size, text] of parts) {
      w.size(size);
      w.output(text);
    }
    await parsed(term);
    expect(w.replay.active).toBe(false);
    const { active } = term.buffer;
    expect(active.baseY).toBe(0);
    const want = [...Array.from({ length: 17 }, (_, i) => `own ${i + 9}`), ...Array.from({ length: 8 }, () => "more"), "own 26"];
    expect(Array.from({ length: 26 }, (_, y) => active.getLine(y)?.translateToString(true))).toEqual(want);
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

  describe("covers the terminal while it is drawn at a size that isn't its own", () => {
    /** The replay with a note of each time it is covered or shown again, and the terminal's size at that moment. */
    function covered(own: Size | null, start: Size = TAB) {
      const term = open(start);
      const heard: string[] = [];
      const gate = new ReplayGate();
      const note = (what: string) => void heard.push(`${what} ${term.cols}x${term.rows}`);
      const replay = new SizedReplay(term, gate, () => own, () => note("settled"), (on) => note(on ? "covered" : "shown"));
      const output = (text: string, end: number) => term.write(text, () => replay.parsed(end));
      return { term, replay, heard, output };
    }

    it("covers it before the first size that differs, and shows it once it has its own again", async () => {
      const { term, replay, heard, output } = covered(TAB);
      replay.live(9, TAB);
      replay.size(TAB);
      output("one", 3);
      replay.size(PANEL);
      output("two", 6);
      replay.size(TAB);
      output("six", 9);
      // The first callback runs in xterm's queue, so nothing is covered for output that hasn't come to its turn.
      expect(heard).toEqual([]);
      await parsed(term);
      expect(heard).toEqual(["covered 120x40", "settled 120x40", "shown 120x40"]);
    });

    /** A terminal that was shorter only for a moment (#751): nothing is painted between the steps of one callback. */
    it("covers a shorter size only for the step in which the terminal takes its own again", async () => {
      const { term, replay, heard, output } = covered(TAB);
      const short = { ...TAB, rows: 9 };
      let frames = 0;
      replay.live(9, short, TAB);
      replay.size(TAB);
      output("one", 3);
      replay.size(short, TAB);
      term.write("", () => frames++);
      output("two", 6);
      replay.size(TAB);
      output("six", 9);
      term.write("", () => heard.push(`next, ${frames}`));
      await parsed(term);
      // The window draws a terminal that is shown again at once, since xterm may be holding its own next draw back.
      expect(heard).toEqual(["covered 120x40", "shown 120x40", "covered 120x40", "settled 120x40", "shown 120x40", "next, 1"]);
    });

    it("stays covered from a shorter size to the end when the sizes after it aren't its own", async () => {
      const { term, replay, heard, output } = covered(TAB);
      replay.live(6, PANEL, TALLER);
      replay.size(TALLER);
      output("one", 3);
      replay.size(PANEL, TALLER);
      output("two", 6);
      await parsed(term);
      expect(heard).toEqual(["covered 120x40", "settled 120x40", "shown 120x40"]);
    });

    it("never covers a replay at the size the terminal has", async () => {
      const { term, replay, heard, output } = covered(TAB);
      replay.live(3, TAB);
      replay.size(TAB);
      output("one", 3);
      await parsed(term);
      expect(heard).toEqual(["settled 120x40"]);
    });

    it("shows it however the replay ends", async () => {
      const ends: [string, (c: ReturnType<typeof covered>) => void][] = [
        ["the core ended", ({ replay }) => replay.stop()],
        ["the socket dropped", ({ replay }) => replay.dropped()],
        ["the terminal went away", ({ replay }) => replay.dispose()],
        ["a reset came", ({ replay, term, output }) => (term.reset(), replay.size(TALLER), output("screen", 900))],
      ];
      for (const own of [TAB, null]) {
        for (const [name, end] of ends) {
          const c = covered(own);
          c.replay.live(500, PANEL);
          c.replay.size(PANEL);
          c.output("half", 4);
          await parsed(c.term);
          expect(c.heard.at(-1), name).toBe("covered 120x40");
          end(c);
          await parsed(c.term);
          expect(c.heard.at(-1), name).toMatch(/^shown/);
          expect(c.heard.filter((h) => h.startsWith("shown")), name).toHaveLength(1);
        }
      }
    });

    it("goes on and shows it when xterm fails at one of the sizes", async () => {
      // xterm 6.0 can throw while a full-screen program's terminal grows after it shrank; thrown from its queue, that stops all output.
      const said = vi.spyOn(console, "error").mockImplementation(() => {});
      const { term, replay, heard, output } = covered(TAB);
      const resize = term.resize.bind(term);
      let calls = 0;
      term.resize = (cols, rows) => {
        if (++calls === 2) throw new Error("no such line");
        resize(cols, rows);
      };
      replay.live(6, TAB);
      replay.size(PANEL);
      output("one", 3);
      replay.size(TALLER);
      output("two", 6);
      await parsed(term);
      expect(heard).toEqual(["covered 120x40", "settled 120x40", "shown 120x40"]);
      expect(lines(term)).toEqual(["onetwo"]);
      expect(said).toHaveBeenCalledTimes(1);
      said.mockRestore();
    });

    it("shows it, and output goes on, when what the window does after the replay fails", async () => {
      const said = vi.spyOn(console, "error").mockImplementation(() => {});
      const term = open(TAB);
      const heard: boolean[] = [];
      const settle = () => {
        throw new Error("no fit");
      };
      const replay = new SizedReplay(term, new ReplayGate(), () => TAB, settle, (on) => heard.push(on));
      replay.live(3, TAB);
      replay.size(PANEL);
      term.write("one", () => replay.parsed(3));
      term.write("two");
      await parsed(term);
      expect(heard).toEqual([true, false]);
      expect(replay.active).toBe(false);
      expect(lines(term)).toEqual(["onetwo"]);
      expect(said).toHaveBeenCalledTimes(1);
      said.mockRestore();
    });

    it("shows what came before the socket dropped, also what xterm hasn't parsed yet, and covers it again when the rest comes", async () => {
      const { term, replay, heard, output } = covered(TAB);
      replay.live(6, TAB);
      replay.size(PANEL);
      output("one", 3);
      replay.dropped();
      await parsed(term);
      expect(heard).toEqual(["covered 120x40", "shown 36x8"]);
      replay.live(6, TAB);
      replay.size(PANEL);
      output("two", 6);
      await parsed(term);
      expect(heard.slice(2)).toEqual(["covered 36x8", "settled 120x40", "shown 120x40"]);
    });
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

import { Terminal } from "@xterm/xterm";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { keepFullScreenTop, reportMissingAnchor, resetMissingAnchorReport, topAnchoredFit, topAnchoredResize } from "./topAnchor";
import { windowsPty } from "./windowsPty";

const write = (term: Terminal, data: string) => new Promise<void>((done) => term.write(data, done));
const rowOf = (term: Terminal, text: string) => {
  const buffer = term.buffer.active;
  for (let y = 0; y < term.rows; y++) if (buffer.getLine(buffer.viewportY + y)?.translateToString(true).includes(text)) return y;
  return -1;
};

/** A 20x10 terminal running a full-screen program: "HELLO" on the third row, the cursor parked on `cursorRow` (1-based). */
async function fullScreen(cursorRow: number) {
  const term = new Terminal({ cols: 20, rows: 10, allowProposedApi: true });
  await write(term, `\x1b[?1049h\x1b[3;1HHELLO\x1b[${cursorRow};1H`);
  return term;
}

/** A 20x10 terminal at a shell: ten lines of output, "HELLO" on the third, the cursor on the last row. */
async function shell() {
  const term = new Terminal({ cols: 20, rows: 10, allowProposedApi: true });
  await write(term, "one\r\ntwo\r\nHELLO\r\n4\r\n5\r\n6\r\n7\r\n8\r\n9\r\n$ ");
  return term;
}

describe("keepFullScreenTop", () => {
  it("is needed: xterm alone drops a full-screen program's top rows when its cursor sits on the last one", async () => {
    const term = await fullScreen(10);
    term.resize(20, 8);
    expect(rowOf(term, "HELLO"), "xterm changed: if it now keeps a full-screen program's top rows itself, delete topAnchor").toBe(0);
  });

  it("keeps a full-screen program's text where it was when the terminal loses rows", async () => {
    const term = await fullScreen(10);
    expect(keepFullScreenTop(term, { cols: 20, rows: 8 })).toBe(true);
    term.resize(20, 8);
    expect(rowOf(term, "HELLO")).toBe(2);
    expect(term.buffer.active.cursorY).toBe(7);
  });

  it("keeps the text in place when the cursor is only partly below the new last row", async () => {
    const term = await fullScreen(9);
    keepFullScreenTop(term, { cols: 20, rows: 6 });
    term.resize(20, 6);
    expect(rowOf(term, "HELLO")).toBe(2);
    expect(term.buffer.active.cursorY).toBe(5);
  });

  it("leaves the cursor alone when it stays on the screen", async () => {
    const term = await fullScreen(4);
    keepFullScreenTop(term, { cols: 20, rows: 8 });
    expect(term.buffer.active.cursorY).toBe(3);
  });

  it("leaves a shell's screen alone: its top rows scroll into the history", async () => {
    const term = await shell();
    expect(keepFullScreenTop(term, { cols: 20, rows: 8 })).toBe(true);
    expect(term.buffer.active.cursorY).toBe(9);
    term.resize(20, 8);
    expect(term.buffer.active.baseY).toBe(2);
    expect(rowOf(term, "HELLO")).toBe(0);
  });

  it("does nothing when the rows grow, stay, or can't be measured", async () => {
    for (const next of [{ cols: 20, rows: 12 }, { cols: 20, rows: 10 }, { cols: Number.NaN, rows: 8 }, { cols: 20, rows: Number.NaN }, { cols: 20, rows: 0 }, undefined]) {
      const term = await fullScreen(10);
      expect(keepFullScreenTop(term, next)).toBe(true);
      expect(term.buffer.active.cursorY).toBe(9);
    }
  });

  it("answers false when it is needed and xterm no longer has the private cursor", () => {
    const fullScreenWithout = (core: unknown) => ({ rows: 10, buffer: { active: { type: "alternate" } }, _core: core });
    expect(keepFullScreenTop(fullScreenWithout({}), { cols: 20, rows: 8 })).toBe(false);
    expect(keepFullScreenTop(fullScreenWithout({ _bufferService: { buffers: { alt: {} } } }), { cols: 20, rows: 8 })).toBe(false);
    expect(keepFullScreenTop(fullScreenWithout({ _bufferService: { buffers: { alt: { y: "9" } } } }), { cols: 20, rows: 8 })).toBe(false);
    // Not needed, so nothing is missing.
    expect(keepFullScreenTop(fullScreenWithout({}), { cols: 20, rows: 12 })).toBe(true);
    expect(keepFullScreenTop({ rows: 10, buffer: { active: { type: "normal" } } }, { cols: 20, rows: 8 })).toBe(true);
    expect(keepFullScreenTop(null, { cols: 20, rows: 8 })).toBe(true);
  });
});

describe("topAnchoredFit", () => {
  it("anchors for the size the fit is about to set, then fits", async () => {
    const term = await fullScreen(10);
    const fit = { proposeDimensions: () => ({ cols: 20, rows: 8 }), fit: vi.fn(() => term.resize(20, 8)) };
    const missing = vi.fn();
    topAnchoredFit(term, fit, missing)();
    expect(fit.fit).toHaveBeenCalledTimes(1);
    expect(rowOf(term, "HELLO")).toBe(2);
    expect(missing).not.toHaveBeenCalled();
  });

  it("measures nothing for a shell: the fit addon's own measurement is the only one", async () => {
    const term = await shell();
    const fit = { proposeDimensions: vi.fn(() => ({ cols: 20, rows: 8 })), fit: vi.fn() };
    topAnchoredFit(term, fit, vi.fn())();
    expect(fit.proposeDimensions).not.toHaveBeenCalled();
    expect(fit.fit).toHaveBeenCalledTimes(1);
  });

  it("still fits, and says so, when xterm's private cursor is gone", () => {
    const term = { rows: 10, buffer: { active: { type: "alternate" } }, _core: {} };
    const fit = { proposeDimensions: () => ({ cols: 20, rows: 8 }), fit: vi.fn() };
    const missing = vi.fn();
    topAnchoredFit(term, fit, missing)();
    expect(fit.fit).toHaveBeenCalledTimes(1);
    expect(missing).toHaveBeenCalledTimes(1);
  });
});

/**
 * A full-screen program started after the terminal lost rows, which scrolls there, is given more rows, draws them all and deletes
 * two lines above its status line (#753). Answers the screen it ends with.
 */
async function deletedAfterGrowing(resize: (term: Terminal, next: { cols: number; rows: number }) => void) {
  const draw = (rows: number) => Array.from({ length: rows }, (_, i) => `\x1b[${i + 1};1Hrow ${i + 1}`).join("");
  const term = new Terminal({ cols: 20, rows: 12, allowProposedApi: true });
  resize(term, { cols: 20, rows: 6 });
  await write(term, `\x1b[?1049h${draw(6)}${"\r\nmore".repeat(8)}\x1b[3;1H`);
  resize(term, { cols: 20, rows: 12 });
  await write(term, `${draw(12)}\x1b[1;11r\x1b[5;1H\x1b[2M\x1b[r`);
  const buffer = term.buffer.active;
  return Array.from({ length: term.rows }, (_, y) => buffer.getLine(buffer.baseY + y)?.translateToString(true));
}
const DELETED = ["row 1", "row 2", "row 3", "row 4", "row 7", "row 8", "row 9", "row 10", "row 11", "", "", "row 12"];

describe("a full-screen program started after the terminal lost rows", () => {
  it("needs help: xterm alone gets its rows wrong once the terminal has grown again", async () => {
    const got = await deletedAfterGrowing((term, { cols, rows }) => term.resize(cols, rows));
    expect(got, "xterm changed: if it now limits an empty alternate screen itself, delete limitEmptyFullScreen").not.toEqual(DELETED);
  });

  it("keeps its rows right after resizes to a known size", async () => {
    expect(await deletedAfterGrowing((term, next) => topAnchoredResize(term, next))).toEqual(DELETED);
  });

  it("keeps its rows right after fits", async () => {
    const got = await deletedAfterGrowing((term, next) => topAnchoredFit(term, { proposeDimensions: () => next, fit: () => term.resize(next.cols, next.rows) })());
    expect(got).toEqual(DELETED);
  });

  it("still resizes and fits, and says so, when xterm's private lines are gone or can't be limited", () => {
    const readOnly = { length: 0, get maxLength() { return 10; } };
    for (const alt of [undefined, { y: 0 }, { y: 0, lines: {} }, { y: 0, lines: { length: 0 } }, { y: 0, lines: readOnly }]) {
      const term = { rows: 10, buffer: { active: { type: "normal" } }, _core: { _bufferService: { buffers: { alt } } }, resize: vi.fn() };
      const fit = { proposeDimensions: () => ({ cols: 20, rows: 8 }), fit: vi.fn() };
      const missing = vi.fn();
      topAnchoredResize(term, { cols: 20, rows: 8 }, missing);
      expect(term.resize).toHaveBeenCalledTimes(1);
      expect(missing).toHaveBeenCalledTimes(1);
      topAnchoredFit(term, fit, missing)();
      expect(fit.fit).toHaveBeenCalledTimes(1);
      expect(missing).toHaveBeenCalledTimes(2);
    }
  });
});

/**
 * A Windows shell with its prompt on the last of 10 rows, resized while a full-screen program runs, and the program left. Answers
 * the shell's screen, and where its cursor is.
 */
async function leftAfter(rows: number[], { before = [], resize = topAnchoredResize }: { before?: number[]; resize?: (term: Terminal, next: { cols: number; rows: number }) => void } = {}) {
  const term = new Terminal({ cols: 20, rows: 10, allowProposedApi: true, windowsPty: windowsPty("windows") });
  await write(term, `${Array.from({ length: 15 }, (_, i) => `old ${i + 1}\r\n`).join("")}$ `);
  for (const r of before) resize(term, { cols: 20, rows: r });
  await write(term, "\x1b[?1049h\x1b[2J\x1b[Hdrawing");
  for (const r of rows) resize(term, { cols: 20, rows: r });
  await write(term, "\x1b[?1049l");
  const { active } = term.buffer;
  return { screen: Array.from({ length: term.rows }, (_, y) => active.getLine(active.baseY + y)?.translateToString(true)), cursorY: active.cursorY, length: active.length };
}
const old = (from: number, to: number) => Array.from({ length: to - from + 1 }, (_, i) => `old ${from + i}`);

describe("the Windows shell under a full-screen program", () => {
  it("needs help: xterm alone leaves its prompt above empty rows once rows went and came back", async () => {
    const got = await leftAfter([6, 10], { resize: (term, { cols, rows }) => term.resize(cols, rows) });
    expect(got.cursorY, "xterm changed: if it now does this itself, delete keepShellRows").toBe(5);
  });

  it("has its rows back when the program is left, as ConPTY has, which gives it only the last size", async () => {
    const same = { screen: [...old(7, 15), "$ "], cursorY: 9, length: 16 };
    expect(await leftAfter([6, 10])).toEqual(same);
    expect(await leftAfter([8, 5, 7, 4, 10])).toEqual(same);
    // More rows than it had: those are empty, below the prompt.
    expect(await leftAfter([6, 12])).toEqual({ screen: [...old(7, 15), "$ ", "", ""], cursorY: 9, length: 18 });
    expect(await leftAfter([12])).toEqual({ screen: [...old(7, 15), "$ ", "", ""], cursorY: 9, length: 18 });
    // Fewer: some stay in the history.
    expect(await leftAfter([5, 8])).toEqual({ screen: [...old(9, 15), "$ "], cursorY: 7, length: 16 });
  });

  it("gets none back that went before the program started: ConPTY had let go of those", async () => {
    expect(await leftAfter([10], { before: [6] })).toEqual({ screen: [...old(11, 15), "$ ", "", "", "", ""], cursorY: 5, length: 20 });
    expect(await leftAfter([4, 10], { before: [6] })).toEqual({ screen: [...old(11, 15), "$ ", "", "", "", ""], cursorY: 5, length: 20 });
  });

  it("gets back only what went under the program that runs now", async () => {
    const term = new Terminal({ cols: 20, rows: 10, allowProposedApi: true, windowsPty: windowsPty("windows") });
    await write(term, `${"old\r\n".repeat(15)}$ \x1b[?1049h`);
    topAnchoredResize(term, { cols: 20, rows: 6 });
    await write(term, "\x1b[?1049l\x1b[?1049h");
    topAnchoredResize(term, { cols: 20, rows: 10 });
    await write(term, "\x1b[?1049l");
    expect(term.buffer.active.cursorY).toBe(5);
  });

  it("does so after fits, and says so when xterm's private lines are gone", async () => {
    const fits = (term: Terminal, next: { cols: number; rows: number }) => topAnchoredFit(term, { proposeDimensions: () => next, fit: () => term.resize(next.cols, next.rows) })();
    expect((await leftAfter([6, 10], { resize: fits })).cursorY).toBe(9);
    const lines = { length: 10, maxLength: 10 };
    const term = { rows: 10, options: { windowsPty: windowsPty("windows") }, buffer: { active: { type: "alternate" } }, _core: { _bufferService: { buffers: { alt: { y: 0, lines } } } }, resize: vi.fn() };
    const missing = vi.fn();
    topAnchoredResize(term, { cols: 20, rows: 8 }, missing);
    expect(term.resize).toHaveBeenCalledTimes(1);
    expect(missing).toHaveBeenCalledTimes(1);
  });
});

describe("reportMissingAnchor", () => {
  beforeEach(resetMissingAnchorReport);

  it("reports once, however many terminals ask", () => {
    const log = vi.fn();
    reportMissingAnchor(log);
    reportMissingAnchor(log);
    expect(log).toHaveBeenCalledTimes(1);
    expect(log.mock.calls[0]?.[0]).toContain("BufferService.buffers.alt.y");
  });
});

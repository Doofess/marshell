import { Terminal } from "@xterm/xterm";
import { describe, expect, it } from "vitest";
import type { Platform } from "../../generated/Platform";
import { ReplayGate } from "./replayGate";
import { SizedReplay } from "./sizedReplay";
import { terminalOptions } from "./TerminalView";

/** With the installed xterm, and the options every tab's terminal starts with. */
const options = (platform: Platform) => terminalOptions({ platform, fontFamily: "x", fontSize: 13, theme: {}, minimumContrastRatio: 1 });
type Size = { cols: number; rows: number };
const open = (size: Size, platform: Platform = "windows") => new Terminal({ ...options(platform), ...size });
const write = (term: Terminal, text: string) => new Promise<void>((done) => term.write(text, done));

/** Every line with its wrapped rows joined, without the blank ones at the end. */
function lines(term: Terminal): string[] {
  const buffer = term.buffer.normal;
  const all: string[] = [];
  for (let y = 0; y < buffer.length; y++) {
    const row = buffer.getLine(y);
    if (row?.isWrapped && all.length > 0) all[all.length - 1] += row.translateToString(true);
    else all.push(row?.translateToString(true) ?? "");
  }
  while (all.at(-1) === "") all.pop();
  return all;
}

const numbered = (word: string, count: number) => Array.from({ length: count }, (_, i) => `${word} ${i + 1}\r\n`).join("");

describe("a Windows terminal made shorter, then taller again", () => {
  // Ctrl+L in PowerShell, then a command of seven lines: the prompt stands on row 9. ConPTY places the next key by that row, since
  // its own screen gets no older line back (recorded from the bundled one, #751).
  const BEFORE = `${numbered("old", 45)}PS> \x1b[H\x1b[2JPS> 1..7\r\n${numbered("first", 7)}PS> `;
  const next = (row: number) => `\x1b[${row};5Hsecond\r\nsecond's output\r\nPS> `;
  // The panel's eight rows are one too few, so ConPTY's prompt moves up by one with them.
  const CASES: [string, Size, number][] = [
    ["a tab", { cols: 100, rows: 30 }, 9],
    ["the Sidebar Shell", { cols: 36, rows: 14 }, 8],
  ];
  /** The lines of a terminal that kept its size: Ctrl+L takes the ones on the screen by itself. */
  const neverResized = async (size: Size) => {
    const term = open(size);
    await write(term, BEFORE + next(9));
    return lines(term);
  };

  it.each(CASES)("prints new text below the older lines after Ctrl+L: %s", async (_name, size, row) => {
    const term = open(size);
    await write(term, BEFORE);
    term.resize(size.cols, row);
    term.resize(size.cols, size.rows);
    await write(term, next(row));
    expect(lines(term)).toEqual(await neverResized(size));
  });

  /**
   * A terminal made anew at `own` (null while it was never shown), given what the core sends: the sizes LIVE says came after the
   * saved output, then that output, each piece with the sizes before it.
   */
  async function madeAnew(own: Size | null, after: Size[], pieces: [Size[], string][]) {
    const term = open(own ?? { cols: 80, rows: 24 });
    const replay = new SizedReplay(term, new ReplayGate(), () => own, () => {});
    replay.live(pieces.reduce((sum, [, text]) => sum + text.length, 0), ...after);
    let end = 0;
    for (const [sizes, text] of pieces) {
      const upTo = (end += text.length);
      replay.size(...sizes);
      term.write(text, () => replay.parsed(upTo));
    }
    await write(term, "");
    expect(replay.active).toBe(false);
    return term;
  }

  it.each(CASES)("does so in a terminal made anew: %s", async (_name, size, row) => {
    const short = { ...size, rows: row };
    const whole = await neverResized(size);
    // With output after the two sizes, all of it saved.
    expect(lines(await madeAnew(size, [size], [[[size], BEFORE], [[short, size], next(row)]]))).toEqual(whole);
    // Made anew before the next output, so that one is live.
    const made: [string, Size | null, Size[]][] = [
      ["shorter and taller again before it", size, [short, size]],
      ["shorter before it, and made at the larger size", size, [short]],
      ["never shown", null, [short, size]],
    ];
    for (const [name, own, after] of made) {
      const term = await madeAnew(own, after, [[[size], BEFORE]]);
      expect({ cols: term.cols, rows: term.rows }, name).toEqual(size);
      expect(term.buffer.active.cursorY, name).toBe(row - 1);
      await write(term, next(row));
      expect(lines(term), name).toEqual(whole);
    }
  });

  it("is needed: a terminal made anew that isn't told the shorter size gets the next text over an older line", async () => {
    const size = { cols: 100, rows: 30 };
    const saved = `${numbered("old", 60)}PS> `;
    for (const [after, whole] of [[[size], false], [[{ ...size, rows: 9 }, size], true]] as const) {
      const term = await madeAnew(size, [...after], [[[size], saved]]);
      await write(term, next(9));
      // The ninth row, where ConPTY has the prompt.
      expect(lines(term).includes("old 40")).toBe(whole);
    }
  });

  it("leaves the prompt where it is, with empty rows below it", async () => {
    const term = open({ cols: 100, rows: 30 });
    await write(term, `${numbered("old", 60)}PS> `);
    term.resize(100, 9);
    term.resize(100, 30);
    const { active } = term.buffer;
    expect(active.cursorY).toBe(8);
    expect(active.getLine(active.baseY)?.translateToString(true)).toBe("old 53");
    expect(lines(term)).toHaveLength(61);
  });
});

describe("a Windows terminal made wider", () => {
  it("joins the rows of a wrapped line, and only those: a line that fills its row stays its own", async () => {
    const term = open({ cols: 20, rows: 10 });
    await write(term, `${"wrapped ".repeat(5)}end\r\n${"x".repeat(20)}\r\nshort\r\n`);
    term.resize(60, 10);
    const buffer = term.buffer.active;
    const rows = Array.from({ length: 3 }, (_, y) => buffer.getLine(y)?.translateToString(true));
    expect(rows).toEqual([`${"wrapped ".repeat(5)}end`, "x".repeat(20), "short"]);
  });
});

describe("the option off Windows", () => {
  it.each(["macos", "linux"] as const)("stays unset, so a taller terminal gets its older lines back: %s", async (platform) => {
    expect(options(platform)).not.toHaveProperty("windowsPty");
    const term = open({ cols: 100, rows: 30 }, platform);
    await write(term, `${numbered("old", 60)}PS> `);
    term.resize(100, 9);
    term.resize(100, 30);
    expect(term.buffer.active.cursorY).toBe(29);
  });
});

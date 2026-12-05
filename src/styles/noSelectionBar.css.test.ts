import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

/**
 * #313 (2026-12-05): the coloured start bar on a selected or active item belongs to the sidebar's selected terminal alone
 * (SessionRow.css). Every other list marks its item with a fill and the strong foreground, and with a Highlight outline in forced
 * colours; the launcher's shell, agent and mode lists too, so no accent underline either. This scan keeps the old bar and the old line
 * from coming back in the files that were converted for it.
 *
 * `OK` lists the rules in those files whose accent bar is not a selection: a notice's or a prompt's bar, ruled 2026-12-05.
 */
const FILES: { file: string; ok?: string[] }[] = [
  { file: "../features/palette/Palette.css" },
  { file: "../features/launcher/Launcher.css" },
  { file: "../features/onboarding/Onboarding.css" },
  { file: "../features/history/History.css", ok: [".turn__prompt"] },
  { file: "../features/tasks/ReviewSheet.css", ok: [".review__banner", ".review__blocker", ".review__stale"] },
];
const MARKS = /\[data-active\]|\[aria-selected="true"\]|\[aria-current="(?:true|step)"\]|\[data-selected(?:="true")?\]/;
/** An accent line under (or around) an item: an inset shadow line or an accent shadow, an underline decoration. */
const LINE = /box-shadow:[^;]*var\(--accent\)|box-shadow:\s*inset\s+0\s+-\d+px|text-decoration[a-z-]*:[^;]*(?:underline|var\(--accent\))/;

const strip = (css: string) => css.replace(/\/\*[\s\S]*?\*\//g, "");
/** Every `selectors { body }` pair, innermost blocks included. */
const pairs = (text: string) => [...text.matchAll(/([^{}]+)\{([^{}]*)\}/g)].map((m) => ({ sels: m[1]!.split(",").map((x) => x.trim()), body: m[2]! }));

/** What a stylesheet's selected or active items draw that they must not. */
const found = (css: string, ok: string[] = []) => {
  const all = pairs(strip(css));
  const marked = all.filter((r) => r.sels.some((s) => MARKS.test(s)));
  return {
    marked: marked.length,
    border: marked.filter((r) => /border[a-z-]*\s*:/.test(r.body)).map((r) => r.sels.join(", ")),
    line: marked.filter((r) => LINE.test(r.body)).map((r) => r.sels.join(", ")),
    startBar: all.filter((r) => /border-inline-start:\s*\d+px solid var\(--accent\)/.test(r.body) && !r.sels.some((s) => ok.includes(s))).map((r) => r.sels.join(", ")),
  };
};

describe("no coloured selection bar outside the sidebar's selected terminal", () => {
  for (const { file, ok } of FILES) {
    const name = file.split("/").pop()!;
    const result = found(readFileSync(new URL(file, import.meta.url), "utf8"), ok);
    it(`${name}: an active or selected item draws no border bar`, () => {
      expect(result.marked).toBeGreaterThan(0);
      expect(result.border).toEqual([]);
    });
    it(`${name}: an active or selected item draws no accent line or underline`, () => {
      expect(result.line).toEqual([]);
    });
    it(`${name}: no accent-coloured start border on any row`, () => {
      expect(result.startBar).toEqual([]);
    });
  }

  it("catches the launcher's old underline, and leaves a prompt's bar and a fill alone", () => {
    expect(found(".launcher__program[data-active] { background: var(--selected); box-shadow: inset 0 -2px var(--accent); }").line).toEqual([".launcher__program[data-active]"]);
    expect(found(".x[aria-selected=\"true\"] { text-decoration: underline; }").line).toEqual([".x[aria-selected=\"true\"]"]);
    expect(found(".x[data-selected] { border-inline-start: 3px solid var(--accent); }").border).toEqual([".x[data-selected]"]);
    const fine = ".row[data-selected] { background: var(--selected); box-shadow: inset 0 0 0 100vmax var(--selected); } .turn__prompt { border-inline-start: 3px solid var(--accent); }";
    expect(found(fine, [".turn__prompt"])).toEqual({ marked: 1, border: [], line: [], startBar: [] });
    expect(found(fine).startBar).toEqual([".turn__prompt"]);
  });
});

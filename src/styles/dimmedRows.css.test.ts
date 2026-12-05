import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

/**
 * Owner's ruling, 2026-12-05 (#330, round 4): in a list of rows the active or selected row is told apart by two cues that do not
 * depend on each other, the fill and the text. The other rows draw in `--text-2` and the active or selected one in `--text-1`, so the
 * strong text is a real second cue beside the 7% fill (a row's own text must not be in `--text-1` already). There is no bar.
 * Forced colours stay marked by the Highlight outline (or SelectedMark's), which is checked here too where the list draws its own.
 *
 * Each entry names the list's row rule and the rule that marks its active row; a row's own parts that read as content
 * (a matched letter's `mark`) may stay strong.
 */
const LISTS: { name: string; file: string; row: string; marked: string; forced?: string }[] = [
  { name: "command palette", file: "../features/palette/Palette.css", row: ".palette__opt", marked: ".palette__opt[data-active]", forced: ".palette__opt[data-active]" },
  { name: "launcher folder list", file: "../features/launcher/Launcher.css", row: ".launcher__opt", marked: ".launcher__opt[data-active]", forced: ".launcher__opt[data-active]" },
  { name: "launcher choice lists", file: "../features/launcher/Launcher.css", row: ".launcher__program", marked: ".launcher__program[data-active]", forced: ".launcher__program[data-active]" },
  { name: "history list", file: "../features/history/History.css", row: ".history__row", marked: '.history__row[aria-selected="true"]', forced: '.history__row[aria-selected="true"]' },
  { name: "review files", file: "../features/tasks/ReviewSheet.css", row: ".review__file", marked: ".review__file[data-selected]" },
  { name: "font picker", file: "../features/terminal/FontPicker.css", row: ".font-picker__option", marked: ".font-picker__option" },
];

const strip = (css: string) => css.replace(/\/\*[\s\S]*?\*\//g, "");
/** Every `selectors { body }` pair, innermost blocks included. */
const pairs = (text: string) => [...text.matchAll(/([^{}]+)\{([^{}]*)\}/g)].map((m) => ({ sels: m[1]!.split(",").map((x) => x.trim()), body: m[2]! }));
const colorOf = (css: string, sel: string) => pairs(strip(css)).filter((r) => r.sels.includes(sel)).map((r) => r.body.match(/(?:^|[\s;])color:\s*([^;]+)/)?.[1]?.trim()).find((c) => c !== undefined);

describe("a list's rows are dim and its active row is strong (#330 round 4)", () => {
  for (const { name, file, row, marked, forced } of LISTS) {
    const css = readFileSync(new URL(file, import.meta.url), "utf8");
    it(`${name}: a row draws in --text-2`, () => {
      expect(colorOf(css, row)).toBe("var(--text-2)");
    });
    if (marked !== row) {
      it(`${name}: the active row draws in --text-1, with no bar`, () => {
        expect(colorOf(css, marked)).toBe("var(--text-1)");
        const body = pairs(strip(css)).find((r) => r.sels.includes(marked))!.body;
        expect(body).not.toMatch(/border-inline|var\(--accent\)/);
      });
    }
    if (forced !== undefined) {
      it(`${name}: forced colours still mark the active row with Highlight`, () => {
        const rules = pairs(strip(css.slice(css.indexOf("@media (forced-colors: active)"))));
        expect(rules.some((r) => r.sels.includes(forced) && /outline:\s*2px solid Highlight/.test(r.body))).toBe(true);
      });
    }
  }

  it("the font picker's selected option is SelectedMark's: strong text and the fill, found in the shared rule", () => {
    const mark = strip(readFileSync(new URL("../components/a11y/SelectedMark.css", import.meta.url), "utf8"));
    expect(pairs(mark).some((r) => r.sels.includes('.is-selected-mark[data-selected="true"]') && /color:\s*var\(--text-1\)/.test(r.body))).toBe(true);
    expect(readFileSync(new URL("../features/terminal/FontPicker.tsx", import.meta.url), "utf8")).toContain("is-selected-mark");
  });
});

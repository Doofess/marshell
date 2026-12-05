import { readFileSync, readdirSync } from "node:fs";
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

/**
 * The bars that are allowed on purpose (#330 round 4). A selection's end bar is a 3 px pill set in from the end edge
 * (`inset-inline-end: var(--space-1)`); the only ones in the app are the sidebar's selected terminal (SessionRow.css) and the collapsed
 * rail's (Rail.css), both in the accent, and the neutral one on an icon-only selected item (SelectedMarkIcon.css: a picture, a PDF page
 * thumbnail), in the text colour. A new one fails here until the owner's ruling and PLAN.md's amendments name it.
 */
describe("the end bars that are allowed on purpose", () => {
  const walk = (dir: URL): URL[] =>
    readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? walk(new URL(`${e.name}/`, dir)) : e.name.endsWith(".css") ? [new URL(e.name, dir)] : []));
  const bars = walk(new URL("../", import.meta.url)).flatMap((url) =>
    pairs(strip(readFileSync(url, "utf8")))
      .filter((r) => /inset-inline-end:\s*var\(--space-1\)/.test(r.body) && /inline-size:\s*3px/.test(r.body))
      .map((r) => ({ file: url.pathname.split("/").slice(-2).join("/"), sels: r.sels, background: r.body.match(/background:\s*([^;]+)/)?.[1]?.trim() })),
  );
  it("lists the sidebar's terminal bar, the rail's accent bar and the icon-only neutral bar, and no other", () => {
    expect(bars.map((b) => `${b.file} ${b.sels.join(", ")}`).sort()).toEqual([
      "a11y/SelectedMarkIcon.css .is-selected-mark--icon[aria-selected=\"true\"]::after, .is-selected-mark--icon[aria-current=\"true\"]::after, .is-selected-mark--icon[data-selected=\"true\"]::after",
      "sidebar/SessionRow.css .session-row__bar",
      "window/Rail.css .rail__item[aria-current=\"true\"]::after",
    ]);
  });
  it("draws the terminals' bars in the accent and the icon-only bar in the text colour, never the accent", () => {
    const colour = (file: string) => bars.find((b) => b.file.endsWith(file))?.background;
    expect(colour("SessionRow.css")).toBe("var(--accent)");
    expect(colour("Rail.css")).toBe("var(--accent)");
    expect(colour("SelectedMarkIcon.css")).toBe("var(--text-1)");
  });
  it("is named by PLAN.md's #313 amendment and its Accessibility safety net", () => {
    const plan = readFileSync(new URL("../../docs/PLAN.md", import.meta.url), "utf8");
    for (const heading of ["**Amended 2026-12-05 (#313): the selected tab has no end bar.**", "**Shared building blocks** (`src/components/a11y/`)."]) {
      const para = plan.split("\n").find((l) => l.includes(heading));
      expect(para, heading).toBeDefined();
      expect(para, heading).toMatch(/collapsed rail/);
      expect(para, heading).toMatch(/neutral bar/);
      expect(para, heading).toMatch(/PDF page thumbnail/);
      expect(para, heading).not.toMatch(/terminal's alone|terminal alone/);
    }
  });
});

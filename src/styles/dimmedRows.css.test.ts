import { readFileSync, readdirSync } from "node:fs";
import { describe, expect, it } from "vitest";

/**
 * Owner's ruling, 2026-12-05 (#330, round 4), widened 2026-12-06 (round 5): in a list of rows the active or selected row is told apart
 * by two cues that do not depend on each other, the fill and the text. The other rows draw in `--text-2` and the active or selected
 * one in `--text-1`, so the strong text is a real second cue beside the 7% fill (a row's own text must not be in `--text-1` already).
 * There is no bar. Forced colours stay marked by the Highlight outline (SelectedMark.css, or the list's own).
 *
 * It reaches every list that uses the shared selected mark (`selectedProps` or `.is-selected-mark`): `USERS` must name each
 * source file that uses it, so a new list fails the scan below until it is listed here with its base rule, or with the reason it
 * differs. Each row's own base rule states `color: var(--text-2)` (never left to what a parent passes down); the selected state's
 * `--text-1` comes from SelectedMark.css, or from the list's own marked rule.
 */
type Row = { name: string; css: string; row: string; marked?: string; forced?: string };
/** The lists of rows that mark their active row themselves (no shared mark). */
const OWN: Row[] = [
  { name: "command palette", css: "../features/palette/Palette.css", row: ".palette__opt", marked: ".palette__opt[data-active]", forced: ".palette__opt[data-active]" },
  { name: "launcher folder list", css: "../features/launcher/Launcher.css", row: ".launcher__opt", marked: ".launcher__opt[data-active]", forced: ".launcher__opt[data-active]" },
  { name: "launcher choice lists", css: "../features/launcher/Launcher.css", row: ".launcher__program", marked: ".launcher__program[data-active]", forced: ".launcher__program[data-active]" },
  { name: "history list", css: "../features/history/History.css", row: ".history__row", marked: '.history__row[aria-selected="true"]', forced: '.history__row[aria-selected="true"]' },
  { name: "review files", css: "../features/tasks/ReviewSheet.css", row: ".review__file", marked: ".review__file[data-selected]" },
];
/** Every source file that uses the shared selected mark, with the rows it draws; `exempt` says why a row keeps its own look. */
const USERS: Record<string, { rows: Row[]; exempt?: string }> = {
  "components/a11y/SelectedMark.tsx": { rows: [], exempt: "the shared block itself" },
  "features/palette/Palette.tsx": { rows: [{ name: "command palette (shared mark)", css: "../features/palette/Palette.css", row: ".palette__opt" }] },
  "features/terminal/FontPicker.tsx": { rows: [{ name: "font picker", css: "../features/terminal/FontPicker.css", row: ".font-picker__option" }] },
  "features/appearance/AppearanceSections.tsx": { rows: [{ name: "appearance chips", css: "../features/appearance/AppearanceSections.css", row: ".appearance__chip" }] },
  "features/changes/DiffList.tsx": {
    rows: [],
    exempt: "a diff: its rows are code lines read against the added and removed fills, with token colours of their own, so dimming them would cost legibility; a selection there is a range of lines, not one choice among rows",
  },
  "features/departures/DeparturesBoard.tsx": { rows: [{ name: "departures board", css: "../features/departures/Board.css", row: ".board__row" }] },
  "features/files/FileTree.tsx": { rows: [{ name: "file tree", css: "../features/files/FileTree.css", row: ".file-tree__row" }] },
  "features/history/ConversationView.tsx": { rows: [{ name: "conversation tabs", css: "../features/history/History.css", row: ".conversation__tab" }] },
  "features/instructions/DocList.tsx": { rows: [{ name: "document list", css: "../features/instructions/instructions.css", row: ".doclist__doc" }] },
  "features/pane/SidePane.tsx": { rows: [{ name: "side pane tabs", css: "../features/pane/SidePane.css", row: ".side-pane__tab" }] },
  "features/preview/pdf/PdfSidebar.tsx": { rows: [{ name: "PDF outline", css: "../features/preview/pdf/PdfView.css", row: ".pdf-sidebar__row" }] },
  "features/preview/pdf/notes/NotesList.tsx": { rows: [{ name: "PDF notes", css: "../features/preview/pdf/PdfView.css", row: ".pdf-notes__row" }] },
  "features/settings/SettingsNav.tsx": { rows: [{ name: "settings nav", css: "../features/settings/Settings.css", row: ".settings__nav-item" }] },
  "features/settings/ProfilesSection.tsx": { rows: [{ name: "shell profiles list", css: "../features/settings/Settings.css", row: ".settings__nav-item" }] },
  "features/window/AllSessionsMenu.tsx": { rows: [{ name: "all terminals menu", css: "../features/window/AllSessionsMenu.css", row: ".all-sessions__row" }] },
  "features/preview/pdf/Thumbnails.tsx": { rows: [], exempt: "icon-only items: a picture has no text to colour, so SelectedMarkIcon.css draws the neutral bar instead" },
  "features/window/Rail.tsx": { rows: [], exempt: "icon-only items with the accent bar of the terminal they stand for (Rail.css), the sidebar row's own bar" },
};

const strip = (css: string) => css.replace(/\/\*[\s\S]*?\*\//g, "");
/** Every `selectors { body }` pair, innermost blocks included. */
const pairs = (text: string) => [...text.matchAll(/([^{}]+)\{([^{}]*)\}/g)].map((m) => ({ sels: m[1]!.split(",").map((x) => x.trim()), body: m[2]! }));
const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), "utf8");
const FORCED = "@media (forced-colors: active)";
/** The colour a selector's own rule sets, looking only at the shipped rules (the forced-colours block is system colours). */
const colorOf = (cssText: string, sel: string) => {
  const text = strip(cssText);
  const shipped = text.includes(FORCED) ? text.slice(0, text.indexOf(FORCED)) : text;
  return pairs(shipped).filter((r) => r.sels.includes(sel)).map((r) => r.body.match(/(?:^|[\s;])color:\s*([^;]+)/)?.[1]?.trim()).find((c) => c !== undefined);
};
const srcFiles = (dir: URL): string[] =>
  readdirSync(dir, { withFileTypes: true }).flatMap((e) =>
    e.isDirectory() ? srcFiles(new URL(`${e.name}/`, dir)).map((f) => `${e.name}/${f}`) : /\.tsx$/.test(e.name) && !/\.(test|stories)\.tsx$/.test(e.name) ? [e.name] : [],
  );

describe("a list's rows are dim and its active row is strong (#330 rounds 4 and 5)", () => {
  it("every source file that uses the shared selected mark is listed here, so a new list cannot slip past", () => {
    const users = srcFiles(new URL("../", import.meta.url)).filter((f) => /selectedProps\(|is-selected-mark/.test(read(`../${f}`)));
    expect(users.sort()).toEqual(Object.keys(USERS).sort());
  });
  it("a list that keeps its own look says why", () => {
    for (const [file, { rows, exempt }] of Object.entries(USERS)) if (rows.length === 0) expect(exempt?.length ?? 0, file).toBeGreaterThanOrEqual(15);
  });

  const rows = [...OWN, ...Object.values(USERS).flatMap((u) => u.rows)];
  for (const { name, css: file, row, marked, forced } of rows) {
    const css = read(file);
    it(`${name}: a row draws in --text-2 by its own rule`, () => {
      expect(colorOf(css, row), `${row} in ${file}`).toBe("var(--text-2)");
    });
    if (marked !== undefined && marked !== row) {
      it(`${name}: the active row draws in --text-1, with no bar`, () => {
        expect(colorOf(css, marked), marked).toBe("var(--text-1)");
        const body = pairs(strip(css)).find((r) => r.sels.includes(marked))!.body;
        expect(body).not.toMatch(/border-inline|var\(--accent\)/);
      });
    }
    if (forced !== undefined) {
      it(`${name}: forced colours still mark the active row with Highlight`, () => {
        const rules = pairs(strip(css.slice(css.indexOf(FORCED))));
        expect(rules.some((r) => r.sels.includes(forced) && /outline:\s*2px solid Highlight/.test(r.body))).toBe(true);
      });
    }
  }

  it("a shared-mark row's selected text is SelectedMark's: strong text, and in forced colours a Highlight outline", () => {
    const mark = pairs(strip(read("../components/a11y/SelectedMark.css")));
    const sel = ['.is-selected-mark[aria-selected="true"]', '.is-selected-mark[aria-current="true"]', '.is-selected-mark[data-selected="true"]'];
    expect(mark.some((r) => sel.every((s) => r.sels.includes(s)) && /color:\s*var\(--text-1\)/.test(r.body))).toBe(true);
    const forced = pairs(strip(read("../components/a11y/SelectedMark.css").slice(read("../components/a11y/SelectedMark.css").indexOf(FORCED))));
    expect(forced.some((r) => sel.every((s) => r.sels.includes(s)) && /outline:\s*2px solid Highlight/.test(r.body))).toBe(true);
  });
  it("no row's own rule beats SelectedMark's strong text on a selected row", () => {
    // A shipped rule for the row's own selected state that sets a colour other than --text-1 would undo the second cue.
    for (const { css: file, row } of rows) {
      const text = strip(read(file));
      const shipped = text.includes(FORCED) ? text.slice(0, text.indexOf(FORCED)) : text;
      const own = new RegExp(`^${row.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}\\[(?:aria-selected|aria-current|data-selected)(?:="true")?\\]$`);
      const bad = pairs(shipped).filter((r) => r.sels.some((s) => own.test(s)) && /(?:^|[\s;])color:\s*(?!var\(--text-1\))\S/.test(r.body));
      expect(bad.map((r) => r.sels.join(", ")), row).toEqual([]);
    }
  });
});

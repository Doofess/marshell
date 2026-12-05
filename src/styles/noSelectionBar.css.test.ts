import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

/**
 * #313 (2026-12-05): the coloured start bar on a selected or active item belongs to the sidebar's selected terminal alone
 * (SessionRow.css). Every other list marks its item with a fill and the strong foreground, and with a Highlight outline in forced
 * colours. This scan keeps the old `border-inline-start` bar from coming back in the files that were converted for it. History.css and
 * the side pane's sheets are fixed by their own tickets and join this list when they land.
 */
const FILES = ["../features/palette/Palette.css", "../features/launcher/Launcher.css", "../features/onboarding/Onboarding.css"];
const MARKS = /\[data-active\]|\[aria-selected="true"\]|\[aria-current="(?:true|step)"\]|\[data-selected="true"\]/;

/** Every `selectors { body }` pair, innermost blocks included. */
const pairs = (text: string) => [...text.matchAll(/([^{}]+)\{([^{}]*)\}/g)].map((m) => ({ sels: m[1]!.split(",").map((x) => x.trim()), body: m[2]! }));

describe("no coloured selection bar outside the sidebar's selected terminal", () => {
  for (const file of FILES) {
    const css = readFileSync(new URL(file, import.meta.url), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
    it(`${file.split("/").pop()}: an active or selected item draws no border bar`, () => {
      const marked = pairs(css).filter((r) => r.sels.some((s) => MARKS.test(s)));
      expect(marked.length).toBeGreaterThan(0);
      for (const r of marked) expect(r.body, r.sels.join(", ")).not.toMatch(/border[a-z-]*\s*:/);
    });
    it(`${file.split("/").pop()}: no accent-coloured start border on any row`, () => {
      expect(css).not.toMatch(/border-inline-start:\s*\d+px solid var\(--accent\)/);
    });
  }
});

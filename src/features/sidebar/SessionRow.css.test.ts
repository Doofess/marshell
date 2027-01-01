import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// Read from disk: Vitest hands CSS imports to tests as empty strings.
const css = readFileSync(new URL("./SessionRow.css", import.meta.url), "utf8");
const rule = (selector: string) => {
  const i = css.indexOf(`${selector} {`);
  return i < 0 ? "" : css.slice(i, css.indexOf("}", i));
};

describe("SessionRow.css (final review)", () => {
  it("dims an ended row with --text-3, which passes AA, across the whole row", () => {
    expect(rule(".session-row[data-ended]")).toContain("var(--text-3)");
    expect(css).not.toMatch(/--text-1\)\s*60%/);
  });
  it("draws selection as an overlay so it layers with the needs-you tint", () => {
    expect(rule('.session-row[aria-selected="true"]')).toContain("box-shadow");
  });
  it("clips the lead of line 1 so the right cluster can never be pushed out", () => {
    expect(rule(".session-row__lead")).toMatch(/overflow:\s*clip/);
    expect(rule(".session-row__lead")).toContain("min-inline-size: 0");
  });
  it("keeps a visible ellipsis before the branch tail", () => {
    expect(rule(".session-row__branch-head")).toMatch(/min-inline-size:\s*1\.5ch/);
  });
  it("lets the branch tail shrink after the project", () => {
    expect(rule(".session-row__branch-tail")).toMatch(/flex:\s*0 50 auto/);
  });
  it("uses tabular figures across the row", () => {
    expect(rule(".session-row")).toContain("tabular-nums");
  });
});

// #801: a waiting row's fill pulses between a faint tint and the blocked rows' 12%, and no higher.
describe("SessionRow.css (a waiting row's pulse, #801)", () => {
  const motion = readFileSync(new URL("../../styles/motion.css", import.meta.url), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
  const tokens = readFileSync(new URL("../../styles/tokens.css", import.meta.url), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

  // The owner's hand test of 2027-01-01: 3 s was too slow, 2 s was tried and accepted.
  it("takes 2 s a breath, and keeps the length and the strength in one token each, the strength below the 12% the fill never passes", () => {
    expect([...tokens.matchAll(/--dur-needs-you:\s*([\d.]+s);/g)].map((m) => m[1])).toEqual(["2s"]);
    expect(Number(/--pulse-faint:\s*([\d.]+)%;/.exec(tokens)?.[1])).toBeLessThan(12);
  });
  // A translucent tint is rounded to 8 bits twice, once as itself and once over the row's background, and its channels went
  // back and forth as it breathed: the flicker the owner saw. An opaque colour is rounded once.
  it("breathes between two opaque mixes of its colour and the row's own background, the upper one no stronger than 12%", () => {
    expect(rule(".session-row")).toMatch(/--pulse-low:\s*color-mix\(in srgb, var\(--signal\) var\(--pulse-faint\), var\(--bg-frame\)\)/);
    expect(rule(".session-row")).toMatch(/--pulse-high:\s*color-mix\(in srgb, var\(--signal\) 12%, var\(--bg-frame\)\)/);
  });
  // The clock (pulseClock.ts) writes the place in the breath; only the colour moves. At rest the place is the top, the steady tint.
  it("moves only a colour, between those two, by the place in the breath the clock writes", () => {
    // Not inherited: an inherited one would restyle everything inside every pulsing row, at every paint.
    expect(motion).toMatch(/@property --pulse-at \{\s*syntax: "<number>";\s*inherits: false;\s*initial-value: 1;/);
    expect(motion).toMatch(/@property --wait-fill \{\s*syntax: "<color>";\s*inherits: false;\s*initial-value: transparent;/);
    expect(motion).toMatch(/\[data-pulse\] \{\s*--wait-fill: color-mix\(in srgb, var\(--pulse-high\) calc\(var\(--pulse-at\) \* 100%\), var\(--pulse-low\)\);/);
    // A CSS animation would paint every frame of the display.
    expect(motion).not.toMatch(/wait-pulse/);
  });
  // One flat 8-bit colour has only a handful of levels between 3% and 12%. A gradient is dithered by the engine, so the
  // colour in between two levels shows as a mix of both; its other end is the fill's own colour a little fainter.
  it("paints the colour as a shallow gradient, never stronger than the fill, under the hover wash", () => {
    expect(motion).toMatch(
      /\[data-pulse\] \{\s*--wait-fill: [^;]+;\s*background-image: var\(--hover-wash, none\), linear-gradient\(to right, color-mix\(in srgb, var\(--wait-fill\) 96%, var\(--bg-frame\)\), var\(--wait-fill\)\);/,
    );
    expect(rule(".session-row:hover")).toMatch(/--hover-wash:\s*linear-gradient\(var\(--hover\), var\(--hover\)\)/);
    expect(rule(".session-row:hover")).toMatch(/background-image:\s*var\(--hover-wash\)/);
  });
  it("paints on a pulsing row alone, and not under reduced motion or forced colors, which would keep a gradient", () => {
    expect(motion).toMatch(/@media \(prefers-reduced-motion: no-preference\) and \(forced-colors: none\) \{\s*:root:not\(\[data-motion="reduce"\]\) :is\(\.session-row, \.rail__item\)\[data-pulse\]/);
    expect(motion.match(/\[data-pulse\]/g)).toHaveLength(1);
  });
  it("leaves the steady 12% tint where nothing pulses: reduced motion, a muted tab, a selected shell tab", () => {
    expect(rule(".session-row[data-blocked]")).toContain("background-color: var(--signal-tint)");
    const reduced = motion.slice(motion.indexOf("@media (prefers-reduced-motion: reduce)"));
    expect(reduced).not.toContain("data-pulse");
  });
  // A Done nobody has seen takes the tint and its contrast as a wait does, and keeps its words' colours.
  it("tints every calling row, a Done as a wait, with the dimmer words raised for contrast", () => {
    expect(css).toMatch(/\.session-row\[data-calls\],\s*\.session-row\[data-blocked\] \{\s*--row-2: var\(--raised, var\(--text-2\)\);\s*--row-3: var\(--raised, var\(--text-2\)\);\s*background-color: var\(--signal-tint\);/);
    expect(css).not.toMatch(/\[data-calls\] \.session-row__phrase/);
  });
  it("draws a steady bar in a system colour at the start of a calling row in forced colors, needing no background", () => {
    const fc = css.slice(css.indexOf("@media (forced-colors: active)"));
    const selector = ".session-row[data-calls] .session-row__stripe {";
    const i = fc.indexOf(selector);
    expect(i).toBeGreaterThan(-1);
    const bar = fc.slice(i, fc.indexOf("}", i));
    expect(bar).toMatch(/border-inline-start:\s*6px solid CanvasText/);
    expect(bar).not.toContain("background");
    expect(bar).not.toContain("animation");
  });
});

describe("SessionRow.css (blocked rows)", () => {
  it("adds no second edge line: the brand stripe is the only mark at the edge", () => {
    expect(css).not.toContain("::before");
    expect(css).not.toContain("::after");
  });
  it("tints every blocked row with the vendor's own colour, so a list stays one family of colours", () => {
    expect(rule(".session-row[data-blocked]")).toContain("var(--signal-tint)");
    expect(css).not.toContain("var(--accent-tint)");
    expect(css).not.toMatch(/color-mix\(in oklch, var\(--(?:wash-)?error\)/);
  });
  it("derives the tint and the flash from the vendor signal, falling back to the accent", () => {
    const r = rule(".session-row");
    expect(r).toContain("--signal: var(--agent-signal, var(--accent))");
    expect(r).toMatch(/--signal-tint:\s*color-mix\(in oklch, var\(--signal\) 12%/);
    expect(r).toMatch(/--signal-flash:\s*color-mix\(in oklch, var\(--signal\) 24%/);
  });
  it("shows the reason line in full-contrast text", () => {
    expect(rule(".session-row[data-blocked] .session-row__phrase")).toContain("var(--text-1)");
  });
  it("draws no bar for the focused pane's row (#425)", () => {
    expect(css).not.toContain("session-row__bar");
  });
  it("uses logical properties only", () => {
    expect(css).not.toMatch(/(^|[\s;{])(left|right)\s*:/m);
  });
  it("tells visible and focused rows apart by outline shape in forced colours", () => {
    const fc = css.slice(css.indexOf("@media (forced-colors: active)"));
    const r = (sel: string) => {
      const j = fc.indexOf(`${sel} {`);
      return j < 0 ? "" : fc.slice(j, fc.indexOf("}", j));
    };
    expect(r('.session-row[aria-selected="true"]')).toContain("1px dashed Highlight");
    expect(r(".session-row[data-focused]")).toContain("2px solid Highlight");
  });
  it("bolds the name of an unread row, whatever the glyph", () => {
    expect(rule(".session-row[data-unread] .session-row__name")).toMatch(/font-weight:\s*600/);
    expect(css).not.toContain("data-unseen");
  });
  it("keeps the unread dot visible in forced colours, in a system colour", () => {
    const fc = css.slice(css.indexOf("@media (forced-colors: active)"));
    const i = fc.indexOf(".session-row__unread {");
    expect(i).toBeGreaterThan(-1);
    const r = fc.slice(i, fc.indexOf("}", i));
    expect(r).toContain("forced-color-adjust: none");
    expect(r).toMatch(/background:\s*CanvasText/);
  });
});

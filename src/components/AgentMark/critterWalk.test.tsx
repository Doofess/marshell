import { readFileSync } from "node:fs";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { AgentMark } from "./AgentMark";

const motion = readFileSync(new URL("../../styles/motion.css", import.meta.url), "utf8");

/** The body of the `@media (prefers-reduced-motion: no-preference)` block, found by matching braces. */
function fullMotionBlock(): string {
  const start = motion.indexOf("@media (prefers-reduced-motion: no-preference) {");
  expect(start, "no-preference block").toBeGreaterThanOrEqual(0);
  const open = motion.indexOf("{", start);
  let depth = 0;
  for (let i = open; i < motion.length; i++) {
    if (motion[i] === "{") depth++;
    if (motion[i] === "}" && --depth === 0) return motion.slice(open + 1, i);
  }
  throw new Error("unbalanced no-preference block");
}

/** The declarations of the rule in `scope` whose selector mentions `needle`. */
function ruleFor(scope: string, needle: string): string | null {
  for (const m of scope.matchAll(/([^{}]+)\{([^}]*)\}/g)) if (m[1]!.includes(needle)) return m[2]!;
  return null;
}

describe("Claude Code's mark is a pixel critter", () => {
  const still = renderToStaticMarkup(<AgentMark agent="claude" />);
  const working = renderToStaticMarkup(<AgentMark agent="claude" working />);

  it("draws a body with two eye holes and arms, and four legs in two pairs", () => {
    for (const h of [still, working]) {
      const body = h.match(/<path class="agent-mark__body"[^>]* d="([^"]+)"/)?.[1] ?? "";
      expect(body.match(/M/g)?.length, "torso and two eyes").toBe(3);
      expect(h).toContain('fill-rule="evenodd"');
      expect((h.match(/agent-mark__leg"/g) ?? []).length).toBe(4);
      expect((h.match(/data-pair="a"/g) ?? []).length).toBe(2);
      expect((h.match(/data-pair="b"/g) ?? []).length).toBe(2);
    }
  });
  it("cuts the eye holes at the reference's cells: two cells tall, two below the top, one wide, in cells 2 and 10", () => {
    // Issue #306's reference: cells about 3.5 px, body top y 5, eye holes 3 px wide and 8 px tall starting at y 13 (x 18 and 46 against body x 12).
    const refCell = 3.5;
    const eyeTopCell = Math.round((13 - 5) / refCell); // 2
    const eyeRows = Math.round(8 / refCell); // 2
    const eyeWidth = Math.round(3 / refCell); // 1
    const eyeLeftCell = Math.round((18 - 12) / refCell); // 2
    const eyeRightCell = Math.round((46 - 12) / refCell); // 10
    const CELL = 1.4;
    const TOP = 3.6;
    const LEFT = 2.9;
    for (const h of [still, working]) {
      const body = h.match(/<path class="agent-mark__body"[^>]* d="([^"]+)"/)?.[1] ?? "";
      const eyes = body.split("Z").slice(1).filter(Boolean);
      expect(eyes.length, "two eye holes").toBe(2);
      const boxes = eyes.map((e) => {
        const [, x0, y0, x1, y1] = e.match(/^M([\d.]+) ([\d.]+)H([\d.]+)V([\d.]+)H/)!.map(Number) as [number, number, number, number, number];
        return { x0, y0, x1, y1 };
      });
      for (const [box, cell] of [[boxes[0]!, eyeLeftCell], [boxes[1]!, eyeRightCell]] as const) {
        expect(box.x0).toBeCloseTo(LEFT + cell * CELL, 5);
        expect(box.x1 - box.x0).toBeCloseTo(eyeWidth * CELL, 5);
        expect(box.y0).toBeCloseTo(TOP + eyeTopCell * CELL, 5);
        expect(box.y1 - box.y0).toBeCloseTo(eyeRows * CELL, 5);
      }
    }
  });
  it("keeps the colour of the agent", () => {
    expect(still).toContain('fill="currentColor"');
    expect(still).not.toMatch(/#[0-9a-f]{3,8}\b|rgb\(|oklch\(/i);
  });
  it("snaps edges to whole pixels only where a cell is at least one device pixel, so no eye hole or leg can vanish", () => {
    const CELL = 1.4 / 24; // a cell as a fraction of the mark's side
    const scales = [1, 1.25, 1.5];
    const marked = (size: 12 | 16 | 20) => renderToStaticMarkup(<AgentMark agent="claude" size={size} />);
    for (const size of [12, 16, 20] as const) {
      const crisp = marked(size).includes('shape-rendering="crispEdges"');
      // Worked by hand: a cell is 0.7 / 0.93 / 1.17 CSS px at 12 / 16 / 20 px, so only 20 px stays whole at scale 1.
      expect(crisp, `${size} px`).toBe(size === 20);
      if (crisp) for (const scale of scales) expect(size * CELL * scale, `${size} px at ${scale}`).toBeGreaterThanOrEqual(1);
      // Every part is drawn alike: the torso (eye holes) and the four legs.
      const parts = marked(size).match(/<path[^>]*>/g)!;
      expect(parts.length).toBe(5);
      for (const p of parts) expect(p.includes("crispEdges"), `${size} px ${p}`).toBe(crisp);
    }
  });
  it("no longer breathes: the burst's layers and clips are gone", () => {
    expect(working).not.toContain("agent-mark__layer");
    expect(working).not.toContain("<clipPath");
    expect(motion).not.toContain("mark-breathe");
    expect(motion).not.toContain("agent-mark__layer");
  });
  it("draws the same critter in the same place whether or not it works", () => {
    const shape = (h: string) => h.match(/<path[^>]* d="[^"]+"/g)?.map((p) => p.match(/ d="([^"]+)"/)![1]);
    expect(shape(working)).toEqual(shape(still));
  });
});

describe("a working Claude Code mark walks", () => {
  const full = fullMotionBlock();
  const guard = String.raw`:root:not([data-motion="reduce"]) .agent-mark[data-working][data-agent="claude"]`;

  it("steps the legs in alternate pairs and bobs the body, each with its own loop", () => {
    const body = ruleFor(full, `${guard} .agent-mark__body`);
    const a = ruleFor(full, `${guard} .agent-mark__leg[data-pair="a"]`);
    const b = ruleFor(full, `${guard} .agent-mark__leg[data-pair="b"]`);
    for (const rule of [body, a, b]) expect(rule).toMatch(/animation:\s*mark-walk-\w+ var\(--dur-loop\)/);
    expect(new Set([body, a, b].map((r) => r!.match(/animation:\s*(\S+)/)![1])).size).toBe(3);
  });
  it("defines the keyframes, one pixel (a cell) at a time", () => {
    for (const name of ["mark-walk-body", "mark-walk-a", "mark-walk-b"]) expect(motion).toContain(`@keyframes ${name}`);
    expect(motion).toMatch(/@keyframes mark-walk-body[^@]*translateY\(1\.4px\)/);
    expect(motion).toMatch(/@keyframes mark-walk-a[^@]*translateY\(-1\.4px\)/);
  });
  it("runs only under prefers-reduced-motion: no-preference and never under data-motion=reduce", () => {
    expect(full).toContain(`${guard} .agent-mark__body`);
    const outside = motion.replace(full, "");
    expect(outside).not.toContain('data-agent="claude"]');
  });
  it("is shared by no other vendor", () => {
    expect(motion).not.toMatch(/data-agent="(?!claude)[a-z]+"\][^{]*agent-mark__leg/);
  });
});

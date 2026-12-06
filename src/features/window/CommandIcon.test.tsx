import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { CommandIcon } from "./CommandIcon";

const html = renderToStaticMarkup(<CommandIcon />);

describe("CommandIcon", () => {
  it("is a decorative inline drawing in the text colour, so themes and High Contrast recolour it", () => {
    expect(html).toContain('data-icon="command"');
    expect(html).toContain('aria-hidden="true"');
    expect(html).toContain('stroke="currentColor"');
    expect(html).toContain('fill="none"');
    expect(html).toContain('stroke-linecap="round"');
    expect(html).toContain('stroke-linejoin="round"');
  });
  it("draws the Command key from one outline: four true arcs, one at each corner of the square", () => {
    const d = html.match(/<path d="([^"]+)"/)?.[1] ?? "";
    expect(d.match(/A/g)).toHaveLength(4);
    expect(d.match(/A3 3 0 1 0 /g)).toHaveLength(4);
  });
  it("is symmetric on both axes about the centre of its 24 by 24 box", () => {
    const d = html.match(/<path d="([^"]+)"/)?.[1] ?? "";
    expect(html).toContain('viewBox="0 0 24 24"');
    const used = new Set([...d.replaceAll("A3 3 0 1 0", "").matchAll(/\d+(?:\.\d+)?/g)].map((m) => Number(m[0])));
    expect([...used].sort((a, b) => a - b)).toEqual([6.75, 9.75, 14.25, 17.25]);
    for (const c of used) expect(used.has(24 - c), `${c} has no mirror`).toBe(true);
  });
});

import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { CommandIcon } from "./CommandIcon";

const html = renderToStaticMarkup(<CommandIcon />);
const path = html.match(/<path d="([^"]+)"/)?.[1] ?? "";

describe("CommandIcon", () => {
  it("is a decorative inline drawing in the text colour, so themes and High Contrast recolour it", () => {
    expect(html).toContain('data-icon="command"');
    expect(html).toContain('aria-hidden="true"');
    expect(html).toContain('stroke="currentColor"');
    expect(html).toContain('fill="none"');
    expect(html).toContain('stroke-linecap="round"');
    expect(html).toContain('stroke-linejoin="round"');
  });
  it("draws the Command key as the designer's one outline on a 24 by 24 grid: four true arcs, one at each corner of the square", () => {
    expect(html).toContain('viewBox="0 0 24 24"');
    expect(path).toBe("M15 6v12a3 3 0 1 0 3-3H6a3 3 0 1 0 3 3V6a3 3 0 1 0-3 3h12a3 3 0 1 0-3-3");
    expect(path.match(/a3 3 0 1 0/g)).toHaveLength(4);
  });
  it("is drawn at 16 px with a 1.875 unit stroke, which is 1.25 px, the weight of the sidebar and panel icons", () => {
    expect(html).toContain('width="16"');
    expect(html).toContain('height="16"');
    expect(html).toContain('stroke-width="1.875"');
  });
});

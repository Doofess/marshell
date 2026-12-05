import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const css = readFileSync(new URL("./Editor.css", import.meta.url), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

describe("the syntax token spans in the editor", () => {
  const rules = [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)].filter((m) => /^\.tok-[a-z-]+$/.test(m[1]!.trim()));
  it("token_spans_only_set_colour_and_font_style_so_line_height_and_caret_positions_do_not_move", () => {
    expect(rules.length).toBeGreaterThan(12);
    for (const m of rules) {
      const props = [...m[2]!.matchAll(/([a-z-]+):/g)].map((p) => p[1]);
      for (const p of props) expect(["color", "font-weight", "font-style", "text-decoration"], `${m[1]!.trim()} sets ${p}`).toContain(p);
    }
  });
  it("token_spans_mark_bold_and_italic_without_colour", () => {
    const of = (cls: string) => rules.find((m) => m[1]!.trim() === cls)?.[2] ?? "";
    expect(of(".tok-b")).toMatch(/font-weight:\s*(bold|[6-9]\d\d)/);
    expect(of(".tok-i")).toMatch(/font-style:\s*italic/);
  });
});

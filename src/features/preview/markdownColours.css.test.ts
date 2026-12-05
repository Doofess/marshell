import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { contrast, overlay, SURFACES } from "../../design/contrast";
import { parseTokens } from "../../design/cssTokens";

const stripped = (css: string) => css.replace(/\/\*[\s\S]*?\*\//g, "");
const preview = stripped(readFileSync(new URL("./Preview.css", import.meta.url), "utf8"));
const tokensCss = readFileSync(new URL("../../styles/tokens.css", import.meta.url), "utf8");
const tokens = parseTokens(tokensCss, ":root");

/** The declarations of every rule outside a media block whose selector list has exactly `selector`, joined. */
const rule = (selector: string): string => {
  const outside = preview.replace(/@media[^{]*\{(?:[^{}]*\{[^{}]*\})*[^{}]*\}/g, "");
  const out: string[] = [];
  for (const m of outside.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (m[1]!.split(/,(?![^(]*\))/).some((s) => s.trim().replace(/\s+/g, " ") === selector)) out.push(m[2]!);
  }
  return out.join("\n");
};
const colourOf = (selector: string, prop = "color"): string | undefined => new RegExp(`(?:^|[;\\s])${prop}:\\s*var\\((--code-token-[a-z-]+)\\)`).exec(rule(selector))?.[1];

describe("rendered Markdown colours", () => {
  it("markdown_headings_each_level_has_its_own_code_token_colour", () => {
    const levels = [1, 2, 3, 4, 5, 6].map((n) => colourOf(`.markdown h${n}`));
    for (const [i, c] of levels.entries()) expect(c, `h${i + 1}`).toBeDefined();
    expect(new Set(levels).size).toBe(6);
  });
  it("markdown_emphasis_links_code_quotes_and_list_markers_take_code_token_colours", () => {
    expect(colourOf(".markdown strong"), "strong").toBeDefined();
    expect(colourOf(".markdown em"), "em").toBeDefined();
    expect(colourOf(".markdown a"), "a").toBe("--code-token-link");
    expect(colourOf(".markdown code"), "inline code").toBeDefined();
    expect(colourOf(".markdown li::marker"), "list marker").toBeDefined();
    expect(colourOf(".markdown blockquote", "border-inline-start-color"), "quote edge").toBeDefined();
    expect(rule(".markdown pre")).toMatch(/background:\s*color-mix\(in srgb, var\(--code-token-[a-z-]+\) \d+%, var\(--paper\)\)/);
    expect(rule(".markdown code")).toMatch(/background:\s*color-mix\(in srgb, var\(--code-token-[a-z-]+\) \d+%, var\(--paper\)\)/);
  });
  it("markdown_colours_come_from_tokens_with_no_literal_colour", () => {
    const rules = [...preview.matchAll(/([^{}]+)\{([^{}]*)\}/g)].filter((m) => /\.markdown\b/.test(m[1]!));
    expect(rules.length).toBeGreaterThan(20);
    for (const m of rules) expect(m[2], m[1]!.trim()).not.toMatch(/#[0-9a-f]{3,8}\b|rgba?\(|hsla?\(|oklch\(|\bnamed-colour\b/i);
  });
  it("markdown_bold_italic_and_headings_stay_distinct_without_colour", () => {
    expect(rule(".markdown strong")).toMatch(/font-weight:\s*(bold|[6-9]\d\d)/);
    expect(rule(".markdown em")).toMatch(/font-style:\s*italic/);
    expect(rule(".markdown :is(h1, h2, h3, h4, h5, h6)")).toMatch(/font-weight:\s*(bold|[6-9]\d\d)/);
    expect(rule(".markdown a")).toMatch(/text-decoration:\s*underline/);
  });
  it("markdown_colours_fall_back_to_the_text_in_forced_colours", () => {
    // Each token is set back to `initial` on .preview and .editor, so `color: var(--code-token-*)` takes the inherited system colour.
    const forced = /@media \(forced-colors: active\) \{\s*\.editor,\s*\.preview \{([^}]*)\}/.exec(preview)?.[1] ?? "";
    for (const name of Object.keys(tokens).filter((n) => n.startsWith("--code-token-"))) expect(forced, name).toContain(`${name}: initial`);
  });
  for (const theme of ["light", "dark"] as const)
    for (const surface of SURFACES)
      it(`markdown_inline_code_is_at_least_4_5_to_1_on_its_tint_over_${surface.slice(2)}_${theme}`, () => {
        const token = colourOf(".markdown code")!;
        const tint = /color-mix\(in srgb, var\((--code-token-[a-z-]+)\) (\d+)%, var\(--paper\)\)/.exec(rule(".markdown code"))!;
        const bg = overlay(tokens[tint[1]!]![theme], tokens[surface]![theme], Number(tint[2]) / 100);
        expect(contrast(tokens[token]![theme], bg)).toBeGreaterThanOrEqual(4.5);
      });
});

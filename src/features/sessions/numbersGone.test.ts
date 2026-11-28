import { readFileSync, readdirSync } from "node:fs";
import { describe, expect, it } from "vitest";

const src = new URL("../../", import.meta.url);
const self = "features/sessions/numbersGone.test.ts";
const sources = (readdirSync(src, { recursive: true }) as string[])
  .map((f) => f.replaceAll("\\", "/"))
  .filter((f) => /\.(ts|tsx|css)$/.test(f) && !/\.test\.tsx?$/.test(f) && !f.startsWith("generated/") && f !== self);

/** Each way the webview drew, read aloud or matched a terminal by its number. */
const NUMBERED = /SessionNumber|sessionWord|SESSION_NUMBER_HINT|nextSessionNumber|session-number|data-number|rail__number|palette__num|session \$\{/i;

describe("terminal numbers", () => {
  it("the pattern catches each way a number was drawn", () => {
    for (const line of [
      `import { SessionNumber } from "x";`,
      `sessionWord(row.number)`,
      `<li data-number={n}>`,
      `className="rail__number"`,
      "`Session ${row.number}`",
      `const t = SESSION_NUMBER_HINT;`,
    ])
      expect(line).toMatch(NUMBERED);
  });

  it("reads the source files it guards", () => {
    expect(sources).toContain("features/sessions/LiveApp.tsx");
    expect(sources).toContain("features/sidebar/labels.ts");
  });

  it("nothing draws, reads aloud or matches a terminal by its number", () => {
    const offenders = sources.filter((f) => NUMBERED.test(readFileSync(new URL(f, src), "utf8")));
    expect(offenders).toEqual([]);
  });
});

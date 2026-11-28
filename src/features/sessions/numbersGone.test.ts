import { readFileSync, readdirSync } from "node:fs";
import { describe, expect, it } from "vitest";

const src = new URL("../../", import.meta.url);
const self = "features/sessions/numbersGone.test.ts";
const sources = (readdirSync(src, { recursive: true }) as string[])
  .map((f) => f.replaceAll("\\", "/"))
  .filter((f) => /\.(ts|tsx|css)$/.test(f) && !/\.test\.tsx?$/.test(f) && !f.startsWith("generated/") && f !== self);

/** Each way the webview drew, read aloud or matched a terminal by its number. */
const NUMBERED = /SessionNumber|sessionWord|SESSION_NUMBER_HINT|nextSessionNumber|session-number|data-number|rail__number|palette__num|session \$\{/i;

/** Prose (story captions, the design review, comments) that still tells of a terminal's number, or of the lane's header and its "+N more". */
const STALE_PROSE = /\b(?:session|terminal) \d|\bby number\b|\b(?:session's|their) numbers?\b|a number, a name|the number, status|lane header|lane's \+N more|\+N more button|says \+\d+ more/i;
const review = new URL("../../../scripts/build-review.mjs", import.meta.url);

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

  it("the prose pattern catches each way the stories and the review told of a number or the lane's header", () => {
    for (const line of [
      "it says it becomes session 4",
      "Releasing selects session 3",
      "then the others by number",
      "it starts with the session's number and name",
      "lists who needs you with their numbers",
      "a mark, a number, a name",
      "the number, status and waiting time never do",
      "The lane header is always there at 28 px",
      "Where the lane's +N more leads",
      "shows whole rows and a +N more button",
      "Twelve waiting scrolls and says +11 more",
    ])
      expect(line).toMatch(STALE_PROSE);
    for (const line of ["+3 more terminals", "Resume session", "line numbers", "Go to session"]) expect(line).not.toMatch(STALE_PROSE);
  });

  it("no story, review text or comment tells of a terminal's number or the lane's header", () => {
    const lines = (text: string, f: string) => text.split("\n").flatMap((l, i) => (STALE_PROSE.test(l) ? [`${f}:${i + 1}`] : []));
    const offenders = [...sources.flatMap((f) => lines(readFileSync(new URL(f, src), "utf8"), f)), ...lines(readFileSync(review, "utf8"), "scripts/build-review.mjs")];
    expect(offenders).toEqual([]);
  });
});

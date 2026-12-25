import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = fileURLToPath(new URL("../../..", import.meta.url));
const script = readFileSync(join(ROOT, "scripts/build-review.mjs"), "utf8");
const checks = readFileSync(join(ROOT, "scripts/a11y-checks.js"), "utf8");

describe("scripts/build-review.mjs", () => {
  it("builds the latest batch when none is given, so a bare run never skips newer work", () => {
    expect(script).toMatch(/process\.argv\[3\] \?\? "2c"/);
  });
  it("says in its usage line that a batch can be given", () => {
    expect(script).toMatch(/usage: node scripts\/build-review\.mjs <out\.html> \[1\|2a\|2b\|2c\|3a\|3b\|3c\]/);
  });
  it("inlines only stylesheets that exist, the Instructions sheet's among them", () => {
    const files = [.../^const CSS = \[([\s\S]*?)^\];/m.exec(script)![1]!.matchAll(/"([^"]+)"/g)].map((m) => m[1]!);
    expect(files).toContain("src/features/instructions/instructionsSheet.css");
    expect(files.filter((f) => !existsSync(join(ROOT, f)))).toEqual([]);
  });
});

// The checks skip a class nothing draws without a word, so a renamed one would quietly go unchecked (#576).
describe("scripts/a11y-checks.js", () => {
  it("looks only at pages and sheets the app's stylesheets draw, the Instructions sheet among them", () => {
    const css = readdirSync(join(ROOT, "src"), { recursive: true, encoding: "utf8" })
      .filter((f) => f.endsWith(".css"))
      .map((f) => readFileSync(join(ROOT, "src", f), "utf8").replace(/\/\*[\s\S]*?\*\//g, ""))
      .join("\n");
    const classes = /const PAGE = "([^"]+)"/.exec(checks)![1]!.split(", ");
    expect(classes).toContain(".instructions-sheet");
    expect(classes.filter((c) => !new RegExp(`\\${c}(?![\\w-])`).test(css))).toEqual([]);
  });
});

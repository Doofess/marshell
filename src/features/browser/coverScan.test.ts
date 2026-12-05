import { readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const SRC = fileURLToPath(new URL("../..", import.meta.url));

const walk = (dir: string): string[] =>
  readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? walk(join(dir, e.name)) : e.name.endsWith(".tsx") ? [join(dir, e.name)] : []));

/** Files that draw a menu or dialog and don't cover the page, each with the reason. */
const NOT_COVERING: Record<string, string> = {
  "features/peek/Peek.tsx": "a non-modal popover beside a sidebar row, never over the pane; it opens from Space or the row menu and closes on a click outside",
  "features/window/AllSessionsMenu.tsx": "drawn only in a story so far; no app screen mounts it",
};

// A modal, a menu, a dialog, the request-details drawer, which lies over the pane in a narrow window, and the onboarding layer,
// which lies over the whole window, the bar and its buttons included (the window buttons' strip hides under a cover).
const DRAWS_OVER = /aria-modal="true"|role="menu"|role="dialog"|className="drawer"|className="live-app__onboarding"/;

describe("every overlay covers the page", () => {
  it("each .tsx that draws a modal, a menu, a dialog, the drawer or the onboarding layer calls useCoverPage(), or is listed with its reason", () => {
    const missing = walk(SRC)
      .filter((f) => !/\.(test|stories)\.tsx$/.test(f))
      .filter((f) => {
        const text = readFileSync(f, "utf8");
        return DRAWS_OVER.test(text) && !text.includes("useCoverPage(");
      })
      .map((f) => relative(SRC, f).replaceAll("\\", "/"))
      .filter((f) => !(f in NOT_COVERING))
      .sort();
    expect(missing).toEqual([]);
  });
});

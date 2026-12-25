import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { FileDiffs } from "./FileDiffs";
import { COPIES_PREVIEW, copyPreview } from "./fixtures";

const diffs = (files = COPIES_PREVIEW.files) => renderToStaticMarkup(<FileDiffs preview={{ ...COPIES_PREVIEW, files }} prefix="Exact changes to" />);

describe("FileDiffs", () => {
  it("shows one labelled diff per changed file, each under its path", () => {
    const h = diffs();
    expect((h.match(/<figure class="diff"/g) ?? []).length).toBe(2);
    expect(h).toContain('aria-label="Exact changes to C:\\dev\\app\\.claude\\rules\\marshell-style.md"');
    expect(h).toContain('aria-label="Exact changes to /home/dev/app/AGENTS.md"');
    expect(h).toContain('<code dir="auto">/home/dev/app/AGENTS.md</code>');
  });
  it("skips a file with no diff and lists a deleted file", () => {
    const h = diffs([copyPreview("C:\\a.md", "", true), COPIES_PREVIEW.files[0]!]);
    expect((h.match(/<figure class="diff"/g) ?? []).length).toBe(1);
    expect(h).toContain('Deletes <code dir="auto">C:\\a.md</code>.');
  });
});

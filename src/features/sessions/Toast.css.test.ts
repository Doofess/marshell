import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const css = readFileSync(new URL("./Toast.css", import.meta.url), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

describe("Toast.css", () => {
  it("floats the toast on a pill shadow, enters it only with motion allowed and fades in 80 ms for reduced motion", () => {
    expect(css).toMatch(/\.window-toast\s*\{[^}]*box-shadow:\s*var\(--shadow-pill\)/);
    expect(css).toMatch(/@media \(prefers-reduced-motion: no-preference\)\s*\{\s*\.window-toast\s*\{\s*animation:\s*window-toast-in/);
    expect(css).toMatch(/@media \(prefers-reduced-motion: reduce\)\s*\{\s*\.window-toast\s*\{\s*animation:\s*window-toast-fade 80ms/);
  });
  it("sits over the lower start corner of the terminal column", () => {
    expect(css).toMatch(/\.window-toast\[data-placement="window"\]\s*\{[^}]*position:\s*absolute/);
  });
  it("rings its button on keyboard focus", () => {
    expect(css).toMatch(/\.window-toast__btn:focus-visible\s*\{[^}]*outline:\s*2px solid var\(--focus/);
  });
});

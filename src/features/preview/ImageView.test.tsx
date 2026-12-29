import { readFileSync } from "node:fs";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { rules } from "../../components/a11y/cssRules";
import { ImageView, imageBoxStyle } from "./ImageView";

const css = readFileSync(new URL("./Preview.css", import.meta.url), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
/** The declarations of the first rule whose selector list contains exactly `selector`. */
const rule = (selector: string) => {
  for (const m of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (m[1]!.split(",").some((s) => s.trim().replace(/\s+/g, " ") === selector)) return m[2]!;
  }
  return "";
};

// Why: the image is laid out in a box that must be exactly as big as the image it shows, because a region is stored as fractions of
// that box and cropped as fractions of the image. A percentage max-height on an image in a box of auto height does not limit
// the image (the box clamps and the image overflows it), so a tall or large image broke the match. Checked in Chromium:
// the box was 348 px high around a 3000 px image, and 561 x 348 around a 561 x 421 one.
describe("ImageView", () => {
  it("wraps the page box in a cell-filling frame the box is sized against", () => {
    const out = renderToStaticMarkup(<ImageView url="blob:x" name="p.png" onSize={() => {}} />);
    expect(out).toMatch(/<div class="preview__imagefit"><div class="preview__imagebox" data-page="1">/);
  });
  it("hands the loaded size to the box as two numbers, and a zoomed width as a third", () => {
    expect(imageBoxStyle(null)).toBeUndefined();
    expect(imageBoxStyle({ w: 400, h: 3000 })).toEqual({ "--nat-w": 400, "--nat-h": 3000 });
    expect(imageBoxStyle({ w: 400, h: 3000 }, 800)).toEqual({ "--nat-w": 400, "--nat-h": 3000, "--zoom-w": 800 });
  });
  it("makes the picture a toggle button with one name, not pressed until zoomed", () => {
    const out = renderToStaticMarkup(<ImageView url="blob:x" name="p.png" onSize={() => {}} />);
    expect(out).toMatch(/<button type="button" class="preview__zoom" aria-label="Zoom p\.png" aria-pressed="false"[^>]*><img class="preview__image"/);
  });
  it("lays the overlay beside the button, not in it, and the button does nothing while a region is marked there", () => {
    const out = renderToStaticMarkup(<ImageView url="blob:x" name="p.png" onSize={() => {}} overlay={<div className="mark" />} />);
    expect(out).toMatch(/<\/button><div class="mark"><\/div>/);
    expect(out).toMatch(/<button[^>]*aria-disabled="true"/);
  });
  it("stays focusable before the picture has a size, only marked as off", () => {
    const out = renderToStaticMarkup(<ImageView url="blob:x" name="p.png" onSize={() => {}} />);
    expect(out).toMatch(/<button[^>]*aria-disabled="true"/);
    expect(out).not.toMatch(/<button[^>]* disabled/);
  });
});

describe("the image box CSS", () => {
  it("the frame is a size container that fills its grid cell", () => {
    const r = rule(".preview__imagefit");
    expect(r).toMatch(/container-type:\s*size/);
    expect(r).toMatch(/justify-self:\s*stretch/);
    expect(r).toMatch(/align-self:\s*stretch/);
  });
  it("once the size is known, the box is the image's size, fitted to the frame in both directions with the ratio kept", () => {
    const r = rule('.preview__imagebox[data-fit="true"]');
    expect(r).toMatch(/aspect-ratio:\s*var\(--nat-w\)\s*\/\s*var\(--nat-h\)/);
    expect(r).toMatch(/100cqw/);
    expect(r).toMatch(/100cqh/);
    expect(r).toMatch(/var\(--nat-w\)\s*\*\s*1px/);
    expect(rule('.preview__imagebox[data-fit="true"] .preview__image')).toMatch(/inline-size:\s*100%[\s\S]*block-size:\s*100%/);
  });
  it("a zoomed box is exactly the zoomed picture, both ways, so a region's fractions still are the picture's", () => {
    const r = rule(".preview__imagefit[data-zoomed] .preview__imagebox");
    expect(r).toMatch(/inline-size:\s*calc\(var\(--zoom-w\)\s*\*\s*1px\)/);
    expect(r).toMatch(/block-size:\s*calc\(var\(--zoom-w\)\s*\*\s*var\(--nat-h\)\s*\/\s*var\(--nat-w\)\s*\*\s*1px\)/);
  });
  it("the body scrolls a zoomed picture: its tracks and the frame grow to it instead of fitting it", () => {
    expect(rule(".preview__body:has(.preview__imagefit[data-zoomed])")).toMatch(/grid-template:\s*1fr\s*\/\s*1fr/);
    const frame = rule(".preview__imagefit[data-zoomed]");
    expect(frame).toMatch(/container-type:\s*normal/);
    expect(frame).toMatch(/min-inline-size:\s*auto/);
    expect(frame).toMatch(/min-block-size:\s*auto/);
  });
  it("the pointer says what a click does, and says nothing when it does nothing", () => {
    expect(rule(".preview__zoom")).toMatch(/cursor:\s*zoom-in/);
    expect(rule(".preview__imagefit[data-zoomed] .preview__zoom")).toMatch(/cursor:\s*zoom-out/);
    expect(rule('.preview__imagefit .preview__zoom[aria-disabled="true"]')).toMatch(/cursor:\s*default/);
  });
  // An outline on the button or on the body is painted under the placed picture, so each ring is a layer over it.
  it.each([
    ".preview__imagefit:not([data-zoomed]) .preview__zoom:focus-visible::after",
    ".preview:has(.preview__imagefit[data-zoomed] .preview__zoom:focus-visible)::after",
    ".preview:has(> .preview__body:focus-visible .preview__imagefit[data-zoomed])::after",
  ])("draws the focus ring as a layer over the picture that takes no click and no room: %s", (selector) => {
    const r = rule(selector);
    expect(r).toMatch(/position:\s*absolute/);
    expect(r).toMatch(/pointer-events:\s*none/);
    expect(r).toMatch(/outline:\s*2px solid var\(--focus,\s*var\(--accent\)\)/);
    const forced = rules(css).find((x) => x.forced && x.selectors.includes(selector));
    expect(forced?.body).toMatch(/outline-color:\s*Highlight/);
  });
  it("leaves no padding round a zoomed picture, so one narrower than the pane doesn't scroll sideways", () => {
    expect(rule(".preview__body:has(.preview__imagefit[data-zoomed])")).toMatch(/padding:\s*0/);
  });
});

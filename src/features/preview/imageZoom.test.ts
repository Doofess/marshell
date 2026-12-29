import { describe, expect, it } from "vitest";
import { fittedWidth, isClick, scrollDelta, toggleZoom, zoomAfterResize, zoomAnchor } from "./imageZoom";

describe("a pane that grows", () => {
  const picture = { w: 800, h: 600 };
  const zoom = { url: "blob:a", width: 800 };

  it("fits a picture at its own size, or the largest of its shape there is room for", () => {
    expect(fittedWidth(picture, { w: 1000, h: 900 })).toBe(800);
    expect(fittedWidth(picture, { w: 476, h: 900 })).toBe(476);
    expect(fittedWidth(picture, { w: 1000, h: 300 })).toBe(400);
  });
  it("keeps a zoom that is still larger than fitting would draw", () => {
    expect(zoomAfterResize(zoom, picture, { w: 476, h: 900 })).toBe(zoom);
    expect(zoomAfterResize(zoom, picture, { w: 1000, h: 300 })).toBe(zoom);
    // Twice the size is larger than any fitted picture.
    const twice = { url: "blob:a", width: 1600 };
    expect(zoomAfterResize(twice, picture, { w: 2000, h: 2000 })).toBe(twice);
  });
  it("ends a zoom that fitting would draw as large, so the picture says it is fitted and the next click zooms it", () => {
    expect(zoomAfterResize(zoom, picture, { w: 876, h: 900 })).toBeNull();
    expect(zoomAfterResize(zoom, picture, { w: 799.5, h: 900 })).toBeNull();
    expect(toggleZoom(null, "blob:a", 800, 800)).toEqual({ url: "blob:a", width: 1600 });
  });
});

describe("a press that moved is no click", () => {
  it("allows a hand's jitter and no more", () => {
    expect(isClick({ x: 10, y: 10 }, { x: 12, y: 13 })).toBe(true);
    expect(isClick({ x: 10, y: 10 }, { x: 10, y: 16 })).toBe(false);
    expect(isClick({ x: 10, y: 10 }, { x: 50, y: 10 })).toBe(false);
  });
  it("takes a click with no press seen (assistive technology) for one", () => {
    expect(isClick(null, { x: 500, y: 500 })).toBe(true);
  });
});

describe("the spot a zoom keeps in view", () => {
  const view = { left: 100, top: 100, width: 600, height: 400 };

  it("is the clicked one, as fractions of the picture, at the place it was clicked", () => {
    const pic = { left: 200, top: 100, width: 400, height: 400 };
    expect(zoomAnchor(pic, view, { x: 300, y: 400 })).toEqual({ spot: { fx: 0.25, fy: 0.75 }, at: { x: 300, y: 400 } });
  });
  it("for the keyboard, is the middle of the part of the picture in view", () => {
    // 1200 x 1600, scrolled so that 300 px are off to the left and 600 px above.
    const pic = { left: -200, top: -500, width: 1200, height: 1600 };
    expect(zoomAnchor(pic, view, null)).toEqual({ spot: { fx: 0.5, fy: 0.5 }, at: { x: 400, y: 300 } });
    // A picture narrower than the view: the middle is the picture's, not the view's.
    const narrow = { left: 150, top: 100, width: 100, height: 400 };
    expect(zoomAnchor(narrow, view, null).at).toEqual({ x: 200, y: 300 });
  });
  it("is scrolled back under the same place once the picture has its new size", () => {
    // Twice as wide and high, its top left corner where the body puts a picture that overflows.
    const zoomed = { left: 112, top: 112, width: 800, height: 800 };
    expect(scrollDelta(zoomed, { fx: 0.25, fy: 0.75 }, { x: 300, y: 400 })).toEqual({ left: 12, top: 312 });
  });
});

describe("a click on a picture", () => {
  it("zooms a picture that doesn't fit to its own size", () => {
    expect(toggleZoom(null, "blob:a", 3000, 560)).toEqual({ url: "blob:a", width: 3000 });
  });
  it("zooms a picture that shows at its own size to twice that, a rounding apart or not", () => {
    expect(toggleZoom(null, "blob:a", 200, 200)).toEqual({ url: "blob:a", width: 400 });
    expect(toggleZoom(null, "blob:a", 200, 199.6)).toEqual({ url: "blob:a", width: 400 });
  });
  it("zooms back on the next one", () => {
    expect(toggleZoom({ url: "blob:a", width: 3000 }, "blob:a", 3000, 3000)).toBeNull();
  });
  it("takes another url's zoom for none: that picture opened fitted", () => {
    expect(toggleZoom({ url: "blob:a", width: 3000 }, "blob:b", 800, 560)).toEqual({ url: "blob:b", width: 800 });
  });
});

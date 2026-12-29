import { describe, expect, it } from "vitest";
import { canMarkRegion, describeRegion, followScroll, fromDrag, initialRegion, nudge, pageRegionLabel, regionLabel, regionPage, regionStillValid, regionText } from "./region";

describe("the page a new box goes on", () => {
  it("is the current one of a PDF, and page 1 of a picture, whatever page a PDF shown before it was at", () => {
    expect(regionPage("pdf", 3)).toBe(3);
    expect(regionPage("image", 3)).toBe(1);
  });
});

describe("the pane follows a box moved or sized with the keyboard", () => {
  // The view is 400 x 300 from (100, 50): right edge 500, bottom edge 350.
  const view = { left: 100, top: 50, width: 400, height: 300 };
  const box = (left: number, top: number, width: number, height: number) => ({ left, top, width, height });

  it("not at all while the edge that moved is in view", () => {
    expect(followScroll(box(150, 100, 100, 100), view, "ArrowRight", false)).toEqual({ left: 0, top: 0 });
    // The far side is out of view, but it is not the edge that moved.
    expect(followScroll(box(0, 100, 200, 100), view, "ArrowRight", false)).toEqual({ left: 0, top: 0 });
  });
  it("just far enough to show the edge a move leads with", () => {
    expect(followScroll(box(450, 100, 100, 100), view, "ArrowRight", false)).toEqual({ left: 50, top: 0 });
    expect(followScroll(box(70, 100, 100, 100), view, "ArrowLeft", false)).toEqual({ left: -30, top: 0 });
    expect(followScroll(box(150, 300, 100, 100), view, "ArrowDown", false)).toEqual({ left: 0, top: 50 });
    expect(followScroll(box(150, 20, 100, 100), view, "ArrowUp", false)).toEqual({ left: 0, top: -30 });
  });
  it("to the right or bottom edge when the box is sized, whichever way the key points, however large the box is", () => {
    // Shrinking with Left: the right edge is the one that moved, and it is left of the view.
    expect(followScroll(box(-300, 100, 360, 100), view, "ArrowLeft", true)).toEqual({ left: -42, top: 0 });
    expect(followScroll(box(0, 0, 900, 600), view, "ArrowRight", true)).toEqual({ left: 400, top: 0 });
    expect(followScroll(box(0, 0, 900, 600), view, "ArrowUp", true)).toEqual({ left: 0, top: 250 });
  });
  it("the other way too when the box is wholly off the view that way, as after scrolling by hand", () => {
    expect(followScroll(box(450, 500, 100, 100), view, "ArrowRight", false)).toEqual({ left: 50, top: 250 });
    // Partly in view that way: the edge can be seen, so nothing more.
    expect(followScroll(box(450, 340, 100, 100), view, "ArrowRight", false)).toEqual({ left: 50, top: 0 });
  });
});

describe("region", () => {
  it("starts 40% x 25%, centred in the visible part of the page", () => {
    expect(initialRegion(2, { top: 0, bottom: 1 })).toEqual({ page: 2, x: 0.3, y: 0.375, w: 0.4, h: 0.25 });
  });

  it("on a picture, is that share of the part on screen, so it starts wholly inside it however far the picture is zoomed", () => {
    // 3000 x 2000 drawn in a 403 x 460 view, scrolled to the middle.
    const seen = { left: 0.433, right: 0.567 };
    const down = { top: 0.385, bottom: 0.615 };
    const r = initialRegion(1, down, seen);
    expect(r.w).toBeCloseTo(0.0536);
    expect(r.h).toBeCloseTo(0.0575);
    expect(r.x).toBeCloseTo(0.4732);
    expect(r.y).toBeCloseTo(0.47125);
  });
  it("on a picture wholly in view, is as before", () => {
    expect(initialRegion(1, { top: 0, bottom: 1 }, { left: 0, right: 1 })).toEqual({ page: 1, x: 0.3, y: 0.375, w: 0.4, h: 0.25 });
  });

  it("turns a drag into a box, in either direction, and drops a sliver", () => {
    expect(fromDrag(1, { x: 10, y: 10 }, { x: 15, y: 80 }, { w: 100, h: 100 })).toBeNull();
    expect(fromDrag(1, { x: 80, y: 90 }, { x: 20, y: 10 }, { w: 100, h: 100 })).toEqual({ page: 1, x: 0.2, y: 0.1, w: 0.6, h: 0.8 });
  });

  it("moves, fine-moves and resizes with the arrow keys, inside the page", () => {
    const r = { page: 1, x: 0.9, y: 0, w: 0.1, h: 0.1 };
    expect(nudge(r, "ArrowRight", { shift: false, ctrl: false }, { w: 100, h: 100 }).x).toBe(0.9); // clamped
    expect(nudge(r, "ArrowLeft", { shift: false, ctrl: true }, { w: 100, h: 100 }).x).toBeCloseTo(0.89);
    expect(nudge(r, "ArrowLeft", { shift: true, ctrl: false }, { w: 100, h: 100 }).w).toBeCloseTo(0.08); // min 8 px
  });

  it("knows when a page is gone", () => {
    const r = { page: 1, x: 0.9, y: 0, w: 0.1, h: 0.1 };
    expect(regionStillValid({ ...r, page: 4 }, 3)).toBe(false);
    expect(regionStillValid({ ...r, page: 3 }, 3)).toBe(true);
  });

  it("labels and words the paste", () => {
    expect(regionLabel("report.pdf", 3)).toBe("report.pdf, page 3");
    expect(regionLabel("chart.png", null)).toBe("chart.png");
    expect(regionText("chart.png", "  look\r\n\there ")).toBe("chart.png: look here");
    expect(regionText("chart.png", " \n ")).toBe("chart.png");
    expect(regionText("a.pdf, page 1", "x".repeat(5000))).toHaveLength(2000);
  });

  it("turns every control character into a space, not only whitespace", () => {
    expect(regionText("a.png", "a\u001b[31mb")).toBe("a.png: a [31mb");
    expect(regionText("a.png", "a\u0007b")).toBe("a.png: a b");
    expect(regionText("a.png", "a\u009bb\u007fc\u0000d")).toBe("a.png: a b c d");
    expect(regionText("a.png", "\u001b\u0007")).toBe("a.png");
  });

  it("cuts at 2000 code points and never inside a surrogate pair", () => {
    const text = regionText("a.png", "😀".repeat(3000));
    expect(Array.from(text)).toHaveLength(2000);
    expect(text).not.toMatch(/[\ud800-\udbff](?![\udc00-\udfff])|(?<![\ud800-\udbff])[\udc00-\udfff]/);
    // "a.png: " is 7 units, so UTF-16 unit 2000 falls in the middle of the second emoji.
    const edge = regionText("a.png", "x".repeat(1990) + "😀".repeat(4));
    expect(Array.from(edge)).toHaveLength(2000);
    expect(edge.endsWith("x" + "😀".repeat(3))).toBe(true);
  });

  it("describes the box for a screen reader", () => {
    expect(describeRegion({ page: 3, x: 0.3, y: 0.2, w: 0.4, h: 0.25 })).toBe("Box 40% wide, 25% high, 30% across, 20% down, page 3");
  });

  it("leaves the page out where there are no pages (a web page)", () => {
    expect(describeRegion({ page: 1, x: 0.3, y: 0.2, w: 0.4, h: 0.25 }, false)).toBe("Box 40% wide, 25% high, 30% across, 20% down");
  });
});

describe("canMarkRegion", () => {
  it("marks an image, and a PDF only once its document is loaded", () => {
    expect(canMarkRegion("image", false)).toBe(true);
    expect(canMarkRegion("pdf", true)).toBe(true);
    expect(canMarkRegion("pdf", false)).toBe(false);
  });
  it("marks nothing else", () => {
    for (const phase of ["text", "loading", "error", "deleted", "missing"]) expect(canMarkRegion(phase, true)).toBe(false);
  });
});

describe("pageRegionLabel", () => {
  it("is the title and the address in brackets", () => {
    expect(pageRegionLabel("Docs", "https://example.com/docs")).toBe("Docs (https://example.com/docs)");
  });
  it("is the address alone when the page has no title", () => {
    expect(pageRegionLabel("", "https://example.com/docs")).toBe("https://example.com/docs");
  });
  it("keeps a title the page wrote on one line, with nothing a terminal would act on", () => {
    // The page chooses its title, and the label is pasted into a terminal or put on the clipboard.
    expect(pageRegionLabel("Docs\r\nrm -rf ~\n", "https://example.com/")).toBe("Docs rm -rf ~ (https://example.com/)");
    expect(pageRegionLabel("a\u001b[2Jb\u0007c\u0000d e\tf", "https://example.com/")).toBe("a [2Jb c d e f (https://example.com/)");
    // Marks that turn the reading order around are dropped.
    expect(pageRegionLabel("safe‮gpj.exe⁦x‏", "https://example.com/")).toBe("safegpj.exex (https://example.com/)");
    expect(pageRegionLabel(" \n\t ", "https://example.com/")).toBe("https://example.com/");
    expect(pageRegionLabel("T", "https://example.com/a\nb")).toBe("T (https://example.com/a b)");
  });
  it("cuts a 600-character address at 500 characters", () => {
    const url = `https://example.com/${"a".repeat(580)}`;
    expect(url).toHaveLength(600);
    expect(pageRegionLabel("T", url)).toBe(`T (${url.slice(0, 500)})`);
    expect(pageRegionLabel("", url)).toBe(url.slice(0, 500));
  });
});

import type { Rect } from "./placement";

/** A box on a page or image, in fractions of it (0..1), so it survives zoom and reload. `page` is 1 for an image. */
export type Region = { page: number; x: number; y: number; w: number; h: number };

type Size = { w: number; h: number };
type Point = { x: number; y: number };
export type Arrow = "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown";

/** The page a new box goes on: the current one of a PDF. A picture is page 1, whatever page a PDF shown before it was at. */
export const regionPage = (phase: string, currentPage: number): number => (phase === "pdf" ? currentPage : 1);

/** The box's dashed edge, drawn inside it: what has to be in view of an edge. */
const EDGE_PX = 2;

/**
 * How far the pane scrolls after a key moved or sized the box (both viewport rects): just enough to have the edge that moved in
 * view. A move leads with the side the key points at; sizing moves the right or the bottom edge. Along the other axis it scrolls
 * only when the box is wholly off the view, so that the edge can be seen.
 */
export function followScroll(box: Rect, view: Rect, key: Arrow, resized: boolean): { left: number; top: number } {
  const horizontal = key === "ArrowLeft" || key === "ArrowRight";
  const far = resized || key === "ArrowRight" || key === "ArrowDown";
  const edge = (at: number, size: number, from: number, room: number) => {
    const start = far ? at + size - EDGE_PX : at;
    return start < from ? start - from : Math.max(0, start + EDGE_PX - (from + room));
  };
  const side = (at: number, size: number, from: number, room: number) => {
    if (at + size > from && at < from + room) return 0;
    // All of the side comes in, or as much of it as fits, from the nearer end.
    const head = at - from;
    const tail = at + size - (from + room);
    return at < from ? Math.max(head, tail) : Math.min(head, tail);
  };
  return {
    left: (horizontal ? edge : side)(box.left, box.width, view.left, view.width),
    top: (horizontal ? side : edge)(box.top, box.height, view.top, view.height),
  };
}

const MIN_PX = 8;
const STEP_PX = 10;
const FINE_STEP_PX = 1;
const MAX_TEXT = 2000;

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));

/**
 * 40% x 25% of the page, centred in the part of it that is on screen (`visible` is a fraction of the page height). With
 * `across`, the part of the width on screen (a picture, which can be zoomed past the pane), it is 40% x 25% of the part on
 * screen both ways, so it starts wholly inside it.
 */
export function initialRegion(page: number, visible: { top: number; bottom: number }, across?: { left: number; right: number }): Region {
  const w = 0.4 * (across ? across.right - across.left : 1);
  const h = 0.25 * (across ? visible.bottom - visible.top : 1);
  const centre = (visible.top + visible.bottom) / 2;
  const middle = across ? (across.left + across.right) / 2 : 0.5;
  return { page, x: clamp(middle - w / 2, 0, 1 - w), y: clamp(centre - h / 2, 0, 1 - h), w, h };
}

/** The box a drag from `a` to `b` (CSS px within the page) draws, or null when either side is under 8 px. */
export function fromDrag(page: number, a: Point, b: Point, size: Size): Region | null {
  const x0 = clamp(Math.min(a.x, b.x), 0, size.w);
  const x1 = clamp(Math.max(a.x, b.x), 0, size.w);
  const y0 = clamp(Math.min(a.y, b.y), 0, size.h);
  const y1 = clamp(Math.max(a.y, b.y), 0, size.h);
  if (x1 - x0 < MIN_PX || y1 - y0 < MIN_PX) return null;
  return { page, x: x0 / size.w, y: y0 / size.h, w: (x1 - x0) / size.w, h: (y1 - y0) / size.h };
}

/** An arrow key moves the box 10 px (1 px with Ctrl); with Shift it resizes from the bottom-right corner (at least 8 px). Always inside the page. */
export function nudge(
  r: Region,
  key: Arrow,
  mods: { shift: boolean; ctrl: boolean },
  size: Size,
): Region {
  const step = mods.ctrl ? FINE_STEP_PX : STEP_PX;
  const sign = key === "ArrowLeft" || key === "ArrowUp" ? -1 : 1;
  const horizontal = key === "ArrowLeft" || key === "ArrowRight";
  const dx = horizontal ? (sign * step) / size.w : 0;
  const dy = horizontal ? 0 : (sign * step) / size.h;
  if (mods.shift) {
    return {
      ...r,
      w: clamp(r.w + dx, Math.min(MIN_PX / size.w, 1 - r.x), 1 - r.x),
      h: clamp(r.h + dy, Math.min(MIN_PX / size.h, 1 - r.y), 1 - r.y),
    };
  }
  return { ...r, x: clamp(r.x + dx, 0, 1 - r.w), y: clamp(r.y + dy, 0, 1 - r.h) };
}

/** Whether there is a page to mark: an image, or a PDF whose document has loaded (not one still loading, or one that failed). */
export const canMarkRegion = (phase: string, documentLoaded: boolean): boolean => phase === "image" || (phase === "pdf" && documentLoaded);

/** False once the document has fewer pages than the box's page (a reload that changed the file). */
export function regionStillValid(r: Region, pageCount: number): boolean {
  return Number.isInteger(r.page) && r.page >= 1 && r.page <= pageCount;
}

/** The box in words, for a screen reader. `paged` is false where there are no pages to name (a web page). */
export function describeRegion(r: Region, paged = true): string {
  const pct = (v: number) => `${Math.round(v * 100)}%`;
  const box = `Box ${pct(r.w)} wide, ${pct(r.h)} high, ${pct(r.x)} across, ${pct(r.y)} down`;
  return paged ? `${box}, page ${r.page}` : box;
}

/** "report.pdf, page 3" for a PDF, "chart.png" for an image (page null). */
export function regionLabel(name: string, page: number | null): string {
  return page === null ? name : `${name}, page ${page}`;
}

const MAX_ADDRESS = 500;

/**
 * Text a web page chose, made safe to paste into a terminal: every run of whitespace and control characters is one space, and the
 * marks that turn the reading order around (so a line could read as something it is not) are dropped.
 */
const oneLine = (text: string): string =>
  text
    .replace(/[؜‎‏‪-‮⁦-⁩]/g, "")
    .replace(/[\s\p{Cc}]+/gu, " ")
    .trim();

/** "Title (https://address)" for a region on a web page, the address cut at 500 characters; with no title, the address alone. */
export function pageRegionLabel(title: string, url: string): string {
  const address = Array.from(oneLine(url)).slice(0, MAX_ADDRESS).join("");
  const name = oneLine(title);
  return name === "" ? address : `${name} (${address})`;
}

/**
 * The reference the agent is given: the label, then the comment with every run of whitespace and control characters
 * (ESC, BEL, NUL, DEL, C1: what pasted terminal output carries, and what the core refuses) collapsed to a space;
 * 2000 code points at most, never cut inside a surrogate pair.
 */
export function regionText(label: string, comment: string): string {
  const note = comment.replace(/[\s\p{Cc}]+/gu, " ").trim();
  return Array.from(note ? `${label}: ${note}` : label).slice(0, MAX_TEXT).join("");
}

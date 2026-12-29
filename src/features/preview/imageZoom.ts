import type { Rect } from "../regions/placement";

/** A picture zoomed: which one, and how wide it is drawn, in CSS px. A fitted picture has none. */
export type Zoom = { url: string; width: number };

export type Point = { x: number; y: number };

/** A point of the picture (as fractions of it) and the place on screen it is to stay at. */
export type Anchor = { spot: { fx: number; fy: number }; at: Point };

type Size = { w: number; h: number };

/** The width a picture is drawn at when fitted into `room`: its own, or the largest of its shape that fits (as Preview.css does). */
export function fittedWidth(picture: Size, room: Size): number {
  return Math.min(picture.w, room.w, (room.h * picture.w) / picture.h);
}

/**
 * The zoom once the pane has changed size: over when fitting would draw the picture as large, so the button says what is shown
 * and the next click zooms again.
 */
export function zoomAfterResize(zoom: Zoom, picture: Size, room: Size): Zoom | null {
  return zoom.width <= fittedWidth(picture, room) + 1 ? null : zoom;
}

/** The most a pointer may move while pressed and still have clicked, in px. */
const SLOP = 4;

/** Whether a press at `down` released at `up` is a click. With no press seen (assistive technology), it is. */
export function isClick(down: Point | null, up: Point): boolean {
  return down === null || Math.hypot(up.x - down.x, up.y - down.y) <= SLOP;
}

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));

/** The middle of the part of `from..from+size` that lies inside `inFrom..inFrom+inSize`. */
const middle = (from: number, size: number, inFrom: number, inSize: number) => (Math.max(from, inFrom) + Math.min(from + size, inFrom + inSize)) / 2;

/** What a zoom keeps where it is: the clicked point, or for the keyboard (`click` null) the middle of the picture's part in `view`. */
export function zoomAnchor(picture: Rect, view: Rect, click: Point | null): Anchor {
  const at = click ?? { x: middle(picture.left, picture.width, view.left, view.width), y: middle(picture.top, picture.height, view.top, view.height) };
  return { spot: { fx: clamp((at.x - picture.left) / picture.width, 0, 1), fy: clamp((at.y - picture.top) / picture.height, 0, 1) }, at };
}

/** How far to scroll, once the picture is drawn at its new size, so the spot is back at its place (the browser keeps the scroll in range). */
export function scrollDelta(picture: Rect, spot: Anchor["spot"], at: Point): { left: number; top: number } {
  return { left: picture.left + spot.fx * picture.width - at.x, top: picture.top + spot.fy * picture.height - at.y };
}

/**
 * What a click on the picture does: a fitted one zooms to its own size, or to twice that when it already shows at its own size
 * (`drawn`, its width now, within a rounding of `natural`); a zoomed one goes back to fitted. A zoom of another url is none.
 */
export function toggleZoom(zoom: Zoom | null, url: string, natural: number, drawn: number): Zoom | null {
  if (zoom?.url === url) return null;
  return { url, width: drawn < natural - 1 ? natural : natural * 2 };
}

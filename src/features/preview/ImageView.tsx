import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type MouseEvent, type ReactNode } from "react";
import { isClick, scrollDelta, toggleZoom, zoomAfterResize, zoomAnchor, type Anchor, type Point, type Zoom } from "./imageZoom";

type Props = {
  /** An object URL of the image's bytes (the pane revokes it when it is replaced). */
  url: string;
  name: string;
  /** The image's pixel size, once it has loaded, for the header. */
  onSize: (width: number, height: number) => void;
  /** Something laid over the image (a region being marked); the box around the image is positioned and counts as page 1. */
  overlay?: ReactNode;
};

type Natural = { url: string; w: number; h: number };

/** The loaded size as the two numbers Preview.css fits the box with (null before the image has loaded), and the zoomed width. */
export function imageBoxStyle(nat: { w: number; h: number } | null, zoomWidth?: number): CSSProperties | undefined {
  if (nat === null) return undefined;
  return { "--nat-w": nat.w, "--nat-h": nat.h, ...(zoomWidth === undefined ? {} : { "--zoom-w": zoomWidth }) } as CSSProperties;
}

/**
 * The image, fitted to the pane; a click zooms it, and the next one zooms back. The box around it (data-page="1") is exactly as
 * big as the image is drawn, so a region's fractions of the box are the same fractions of the image. Once the image has loaded,
 * the box is sized from its natural size and the frame it sits in, or from the zoomed width (Preview.css); the image fills the
 * box. A zoomed picture is scrolled by the pane's body, which also has the keyboard's scrolling keys.
 */
export function ImageView({ url, name, onSize, overlay }: Props) {
  const [nat, setNat] = useState<Natural | null>(null);
  const known = nat !== null && nat.url === url && nat.w > 0 && nat.h > 0 ? nat : null;
  const [zoom, setZoom] = useState<Zoom | null>(null);
  // A zoom is one url's: another file, or this one changed on disk, opens fitted.
  const zoomed = known && zoom?.url === url ? zoom : null;
  // While a region is being marked, a click and a drag are the marking's, and so are Enter and Space on the picture.
  const marking = !!overlay;
  const box = useRef<HTMLDivElement>(null);
  const press = useRef<Point | null>(null);
  const keep = useRef<Anchor | null>(null);

  useLayoutEffect(() => {
    const anchor = keep.current;
    keep.current = null;
    const el = box.current;
    const body = el?.closest<HTMLElement>(".preview__body");
    if (!anchor || !el || !body) return;
    const by = scrollDelta(el.getBoundingClientRect(), anchor.spot, anchor.at);
    body.scrollLeft += by.left;
    body.scrollTop += by.top;
  }, [zoomed]);

  // What the pane kept from the frame (its padding, a notice) when the picture was fitted: a refit would have the rest.
  const taken = useRef({ w: 0, h: 0 });
  useEffect(() => {
    const body = box.current?.closest<HTMLElement>(".preview__body");
    if (!zoomed || !known || !body || typeof ResizeObserver === "undefined") return;
    const watch = new ResizeObserver(() => {
      const b = body.getBoundingClientRect();
      if (!zoomAfterResize(zoomed, known, { w: b.width - taken.current.w, h: b.height - taken.current.h })) setZoom(null);
    });
    watch.observe(body);
    return () => watch.disconnect();
  }, [zoomed, known]);

  const click =(e: MouseEvent<HTMLButtonElement>) => {
    const down = press.current;
    press.current = null;
    const el = box.current;
    if (!known || marking || !el) return;
    // A click with no detail is the keyboard's (Enter or Space).
    const at = e.detail === 0 ? null : { x: e.clientX, y: e.clientY };
    if (at && !isClick(down, at)) return;
    const picture = el.getBoundingClientRect();
    const body = el.closest<HTMLElement>(".preview__body");
    const view = body?.getBoundingClientRect();
    keep.current = view ? zoomAnchor(picture, view, at) : null;
    const frame = el.parentElement?.getBoundingClientRect();
    if (!zoomed && view && frame) taken.current = { w: view.width - frame.width, h: view.height - frame.height };
    setZoom(toggleZoom(zoomed, url, known.w, picture.width));
  };

  return (
    <div className="preview__imagefit" data-zoomed={zoomed ? "true" : undefined}>
      <div ref={box} className="preview__imagebox" data-page="1" data-fit={known ? "true" : undefined} style={imageBoxStyle(known, zoomed?.width)}>
        {/* aria-disabled, not disabled: a file that changes on disk loads again, and the keyboard must stay on the picture. */}
        <button
          type="button"
          className="preview__zoom"
          aria-label={`Zoom ${name}`}
          aria-pressed={zoomed !== null}
          aria-disabled={!known || marking ? true : undefined}
          onPointerDown={(e) => {
            press.current = { x: e.clientX, y: e.clientY };
          }}
          onClick={click}
        >
          <img
            className="preview__image"
            src={url}
            alt={name}
            draggable={false}
            onLoad={(e) => {
              const { naturalWidth: w, naturalHeight: h } = e.currentTarget;
              setNat({ url, w, h });
              onSize(w, h);
            }}
          />
        </button>
        {overlay}
      </div>
    </div>
  );
}

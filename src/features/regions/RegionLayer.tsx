import { forwardRef, useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";
import type { Rect } from "./placement";
import { describeRegion, followScroll, nudge, type Arrow, type Region } from "./region";
import "./Regions.css";

type Props = {
  region: Region;
  onChange: (r: Region) => void;
  onConfirm: () => void;
  onCancel: () => void;
  /** False where there are no pages: the box's name then leaves the page number out. */
  paged?: boolean;
};

const ARROWS: readonly string[] = ["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"];

/** The part of the preview's body a box can be seen in: not under its scrollbars, the "deleted" notice, or a PDF's toolbar and sidebar. */
function viewOf(body: HTMLElement): Rect {
  const b = body.getBoundingClientRect();
  const past = (selector: string, side: "right" | "bottom", from: number) => Math.max(from, ...Array.from(body.querySelectorAll(selector), (el) => el.getBoundingClientRect()[side]));
  const left = past(".pdf-sidebar", "right", b.left);
  const top = past(".preview__notice, .pdf__bar", "bottom", b.top);
  return { left, top, width: b.left + body.clientWidth - left, height: b.top + body.clientHeight - top };
}

/** The box over a page: focusable, moved and resized with the arrow keys. The page wrapper it sits in is positioned. */
export const RegionLayer = forwardRef<HTMLDivElement, Props>(function RegionLayer({ region, onChange, onConfirm, onCancel, paged = true }, ref) {
  const own = useRef<HTMLDivElement | null>(null);
  // What a screen reader hears follows the last move by 300 ms, so a run of key presses is one sentence.
  const [spoken, setSpoken] = useState(() => describeRegion(region, paged));
  useEffect(() => {
    const t = setTimeout(() => setSpoken(describeRegion(region, paged)), 300);
    return () => clearTimeout(t);
  }, [region, paged]);

  // Set by a key that moved or sized the box, so the pane follows that and nothing else: a drag scrolls nothing. A box on a web
  // page is in no preview body, and nothing follows it.
  const moved = useRef<{ key: Arrow; resized: boolean } | null>(null);
  useLayoutEffect(() => {
    const how = moved.current;
    moved.current = null;
    const box = own.current;
    const body = box?.closest<HTMLElement>(".preview__body");
    if (!how || !box || !body) return;
    const by = followScroll(box.getBoundingClientRect(), viewOf(body), how.key, how.resized);
    body.scrollLeft += by.left;
    body.scrollTop += by.top;
  }, [region]);

  const keys = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.altKey || e.metaKey) return;
    const page = own.current?.parentElement;
    if (ARROWS.includes(e.key) && page) {
      e.preventDefault();
      e.stopPropagation();
      const size = { w: page.clientWidth || 1, h: page.clientHeight || 1 };
      moved.current = { key: e.key as Arrow, resized: e.shiftKey };
      onChange({ ...nudge(region, e.key as Arrow, { shift: e.shiftKey, ctrl: e.ctrlKey }, size), page: region.page });
    } else if (e.key === "Enter") {
      e.preventDefault();
      e.stopPropagation();
      onConfirm();
    } else if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onCancel();
    }
  };

  return (
    <div
      ref={(el) => {
        own.current = el;
        if (typeof ref === "function") ref(el);
        else if (ref) ref.current = el;
      }}
      className="region-box"
      tabIndex={0}
      role="group"
      aria-roledescription="region"
      aria-label={describeRegion(region, paged)}
      style={{ left: `${region.x * 100}%`, top: `${region.y * 100}%`, width: `${region.w * 100}%`, height: `${region.h * 100}%` }}
      onKeyDown={keys}
      onDoubleClick={onConfirm}
    >
      <span className="region-box__live" role="status" aria-live="polite">
        {spoken}
      </span>
    </div>
  );
});

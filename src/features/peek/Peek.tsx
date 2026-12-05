import { useEffect, useLayoutEffect, useRef, type CSSProperties } from "react";
import { usePopupFocus } from "../../lib/usePopupFocus";
import { useCoverPage } from "../browser/pageCover";
import type { RowModel } from "../sidebar/types";
import { peekName } from "./usePeek";
import "./Peek.css";

/** Scrolls the screen to its last row: the newest output is what a glance is for, and 30 rows overflow the popover. */
export function showNewest(el: { scrollTop: number; scrollHeight: number }) {
  el.scrollTop = el.scrollHeight;
}

/**
 * A session's last rows, as plain text in the terminal's font (`font`), else the app's mono font, in a non-modal popover beside its row. `rows` is null while loading (nothing
 * is drawn, so a fast read never flashes a spinner) and `failed` says the read did not work. Focus moves to the text once it
 * shows. Esc, or a click outside, closes. `font` is the terminal's own CSS font stack (`fontStack`); the size stays Peek's.
 */
export function Peek({
  row,
  rows,
  failed = false,
  font,
  at,
  onClose,
  onPressOutside,
}: {
  row: Pick<RowModel, "project" | "name">;
  rows: string[] | null;
  failed?: boolean;
  /** The terminal's font stack, so the text is drawn in the face the terminal is. Left out, the app's mono font. */
  font?: string;
  /** Where to draw it: the window coordinates of its top-left corner. */
  at?: { x: number; y: number };
  /** Esc closed it. */
  onClose: () => void;
  /** A press outside closed it. Left out, `onClose` runs, so the caller can leave focus where the press put it. */
  onPressOutside?: () => void;
}) {
  const screen = useRef<HTMLPreElement & HTMLParagraphElement>(null);
  const peek = useRef<HTMLDivElement>(null);
  const shown = rows !== null || failed;
  useLayoutEffect(() => {
    if (screen.current) showNewest(screen.current);
  }, [rows]);
  useEffect(() => {
    if (shown) screen.current?.focus();
  }, [shown]);
  // No backdrop: a click elsewhere closes it, as one outside the layout popover closes that.
  // A click outside is the person choosing somewhere else, so it closes without Esc's return of focus to the terminal.
  usePopupFocus(peek, () => screen.current, { enabled: shown, onPressOutside: onPressOutside ?? onClose });
  // Wider than the terminal area, Peek can slide under a side-pane browser page, which is a webview above the app's.
  useCoverPage(shown);
  if (!shown) return null;
  const empty = !failed && (rows ?? []).every((r) => r.trim() === "");
  const vars: Record<string, string> = {};
  if (at) Object.assign(vars, { "--peek-x": `${at.x}px`, "--peek-y": `${at.y}px` });
  if (font) vars["--peek-font"] = font;
  const style = Object.keys(vars).length > 0 ? (vars as CSSProperties) : undefined;
  return (
    <div
      ref={peek}
      className="peek"
      role="dialog"
      aria-label={peekName(row)}
      style={style}
      onKeyDown={(e) => {
        if (e.key !== "Escape") return;
        e.preventDefault();
        e.stopPropagation();
        onClose();
      }}
    >
      {failed ? (
        <p ref={screen} className="peek__note" tabIndex={0}>Can't read this terminal's screen</p>
      ) : empty ? (
        <p ref={screen} className="peek__note" tabIndex={0}>Nothing on screen yet</p>
      ) : (
        <pre ref={screen} className="peek__screen" tabIndex={0}>
          {rows!.join("\n")}
        </pre>
      )}
    </div>
  );
}

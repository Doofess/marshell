import type { TypedMark } from "./useSessions";
import "./TypedBar.css";

/** The palette's dismissal does something only where the focused tab has a notice. */
export const typedHidden = (typed: Record<string, TypedMark>, focusedId: string | undefined): string[] => (focusedId !== undefined && focusedId in typed ? [] : ["dismiss-typed-notice"]);

/**
 * The notice a tab shows when Marshell typed into it (ADR 0007): the line as the core sent it and the time, until
 * dismissed. It claims no more than the typing, since the core also sends it for a line that may not have run. It takes no
 * focus and is not a live region (the window's announcer says it), and the palette dismisses it too, since Tab stays in the
 * terminal.
 */
export function TypedBar({ line, at, onDismiss }: { line: string; at: number; onDismiss: () => void }) {
  return (
    <div className="typed-bar">
      <p dir="auto">
        Marshell typed <code className="typed-bar__code">{line}</code> into this tab's shell at {new Date(at).toLocaleTimeString("en-GB")}.
      </p>
      <button type="button" className="typed-bar__btn" onClick={onDismiss}>
        Dismiss
      </button>
    </div>
  );
}

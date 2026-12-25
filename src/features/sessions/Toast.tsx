import "./Toast.css";

/**
 * A one-line receipt at the foot of the window ("Closed Shell 1." with Reopen). It is plain
 * markup, not a live region: the window's one announcer says the same text (MainWindow `notice`).
 */
export function Toast({ text, actionLabel, onAction }: { text: string; actionLabel?: string; onAction?: () => void }) {
  return (
    <div className="window-toast" data-placement="window">
      <p className="window-toast__text">{text}</p>
      {actionLabel && (
        <div className="window-toast__actions">
          <button type="button" className="window-toast__btn" onClick={onAction}>
            {actionLabel}
          </button>
        </div>
      )}
    </div>
  );
}

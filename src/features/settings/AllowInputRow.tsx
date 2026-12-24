import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import { Switch } from "../../components/Switch/Switch";
import type { SettingsSync } from "../appearance/settingsSync";
import { SETTINGS_UNREADABLE } from "../notifications/NotificationsSection";
// The Notifications section's error line: the same look, so this row adds none of its own.
import "../notifications/NotificationsSection.css";
import "./AllowInputRow.css";

export const ALLOW_INPUT_LABEL = "Allow Marshell to Input";
export const ALLOW_INPUT_HINT = "Marshell may type a resume command at a tab's shell prompt and run it when you press Resume, instead of restarting the tab.";

const never = () => () => {};

/**
 * Settings → Terminal: "Allow Marshell to Input" (ADR 0007), off by default. No switch shows until the value has been read
 * (an unread value is never shown as off), and it is set only through the window's command (`SettingsSync.setAllowInput`).
 */
export function AllowInputRow({ sync, announce }: { sync?: SettingsSync; announce?: (text: string) => void }) {
  const subscribe = useCallback((listener: () => void) => (sync ? sync.subscribe(listener) : never()), [sync]);
  const value = () => sync?.allowInput ?? null;
  const unread = () => sync?.readFailed ?? false;
  const on = useSyncExternalStore(subscribe, value, value);
  const failed = useSyncExternalStore(subscribe, unread, unread);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    // A read that fails shows through `readFailed`.
    sync?.load()?.catch(() => {});
  }, [sync]);
  const save = async (next: boolean) => {
    setError(null);
    try {
      await sync?.setAllowInput(next);
    } catch (e) {
      // The core's own sentence.
      const said = e instanceof Error ? e.message : String(e);
      setError(said);
      announce?.(said);
    }
  };
  const shown = error ?? (failed && on === null ? SETTINGS_UNREADABLE : null);
  return (
    <div className="allow-input">
      {on === null && !failed && <p className="notifications-dialog__line">Reading your settings…</p>}
      {on !== null && <Switch label={ALLOW_INPUT_LABEL} checked={on} reason={ALLOW_INPUT_HINT} onChange={(next) => void save(next)} />}
      {shown && <p className="notifications-dialog__error">{shown}</p>}
    </div>
  );
}

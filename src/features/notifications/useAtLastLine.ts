import { useCallback, useSyncExternalStore } from "react";
import { subscribeLastLine, terminalAtLastLine } from "../terminal/terminals";

/**
 * Whether the tab's terminal shows its last line, as it changes: true or false while it has a terminal drawn, null with none (or
 * no tab). The on-screen report reads it for the main area's terminal and the shell panel's.
 */
export function useAtLastLine(tab: string | null): boolean | null {
  const subscribe = useCallback((onChange: () => void) => subscribeLastLine((changed) => changed === tab && onChange()), [tab]);
  return useSyncExternalStore(subscribe, () => (tab === null ? null : terminalAtLastLine(tab)));
}

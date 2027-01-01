import { useCallback, useSyncExternalStore } from "react";
import { useAppearance } from "../appearance/AppearanceProvider";

const never = () => () => {};

/** "Mouse copies and pastes" from the app's `SettingsSync`: `on` is null until the settings were read, `failed` after a read that failed. */
export function useRightClickPastes(): { on: boolean | null; failed: boolean; set(on: boolean): Promise<void> } {
  const { sync } = useAppearance();
  const subscribe = useCallback((l: () => void) => (sync ? sync.subscribe(l) : never()), [sync]);
  const on = useSyncExternalStore(subscribe, () => sync?.rightClickPastes ?? null, () => null);
  const failed = useSyncExternalStore(subscribe, () => sync?.readFailed ?? false, () => false);
  const set = useCallback((next: boolean) => (sync ? sync.setRightClickPastes(next) : Promise.resolve()), [sync]);
  return { on, failed, set };
}

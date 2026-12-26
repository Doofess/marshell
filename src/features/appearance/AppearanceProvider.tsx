import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type { Appearance } from "../../generated/Appearance";
import type { FoundFile } from "../../generated/FoundFile";
import { getEndpoint } from "../../lib/api/client";
import { settings as settingsApi } from "../../lib/api/settings";
import { applyRootState, contrastMoreOf, DEFAULT_APPEARANCE, rootState } from "./rootState";
import { SettingsReadError, SettingsSync, loadWithRetry } from "./settingsSync";
import { watchWindowBackground } from "./windowBackground";
import { watchWindowTheme } from "./windowTheme";

type AppearanceContext = {
  appearance: Appearance;
  /** Whether High contrast is on now: by the setting, or by the system asking for more contrast while the setting follows it. */
  highContrast: boolean;
  /** True once the first read of the settings has answered or failed, and the root shows what it said. */
  ready: boolean;
  /** Applies at once; rolls back and sets `error` if the core refuses or can't be reached. Resolves with that error, or null once stored. */
  save(next: Appearance): Promise<string | null>;
  error: string | null;
  /** Windows Terminal's settings files, for its font and colour schemes; null until read (or when they can't be). */
  wtFiles: FoundFile[] | null;
  /** The one settings writer, for what is not appearance (the first-Pause warning). Null outside the provider. */
  sync: SettingsSync | null;
};

const Ctx = createContext<AppearanceContext>({ appearance: DEFAULT_APPEARANCE, highContrast: false, ready: true, save: async () => null, error: null, wtFiles: null, sync: null });

export function useAppearance(): AppearanceContext {
  return useContext(Ctx);
}

const CONTRAST_QUERY = "(prefers-contrast: more)";

/** Loads the Appearance settings once and keeps the root element's theme, contrast and text size in step with them. */
export function AppearanceProvider({ children }: { children: ReactNode }) {
  const [appearance, setAppearance] = useState(DEFAULT_APPEARANCE);
  const [error, setError] = useState<string | null>(null);
  const [wtFiles, setWtFiles] = useState<FoundFile[] | null>(null);
  const [contrastMore, setContrastMore] = useState(() => matchMedia(CONTRAST_QUERY).matches);
  const [read, setRead] = useState(false);
  const [ready, setReady] = useState(false);
  // The last settings the core accepted, to roll back to.
  const saved = useRef(DEFAULT_APPEARANCE);
  const sync = useMemo(() => new SettingsSync(settingsApi, getEndpoint), []);

  useEffect(() => {
    let live = true;
    // If the settings can't be read the defaults stay: the app never waits on them. A later save reads again before it writes. The
    // start-up read is tried again a few times with a growing wait, because a failed read keeps the Browser pages private; once a
    // read works the Browser pages follow the saved cookie rule.
    const load = () =>
      sync.load().catch((e: unknown) => {
        if (live) setRead(true);
        throw e;
      });
    loadWithRetry(load, () => live)
      .then((loaded) => {
        if (!live) return;
        saved.current = loaded;
        setAppearance(loaded);
        setRead(true);
      })
      .catch(() => {});
    // Read once, only to show the font and schemes found there; nothing is ever written back.
    getEndpoint()
      .then((ep) => settingsApi.windowsTerminal(ep))
      .then((files) => live && setWtFiles(files))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [sync]);

  useEffect(() => {
    const query = matchMedia(CONTRAST_QUERY);
    const onChange = () => setContrastMore(query.matches);
    query.addEventListener("change", onChange);
    return () => query.removeEventListener("change", onChange);
  }, []);

  useEffect(() => {
    applyRootState(document.documentElement, rootState(appearance, { prefersContrastMore: contrastMore }));
  }, [appearance, contrastMore]);

  // Declared after the effect above, so whoever waits for `ready` reads a root that shows the settings.
  useEffect(() => {
    if (read) setReady(true);
  }, [read]);

  // The native window's background follows the theme too. Declared after the effect above, so the first read sees the root's state.
  useEffect(() => watchWindowBackground(), []);
  // And so does the window's own theme, which WebView2 draws its right-click menu in.
  useEffect(() => watchWindowTheme(), []);

  const save = useCallback(async (next: Appearance) => {
    setAppearance(next);
    setError(null);
    try {
      const stored = await sync.save(next);
      saved.current = stored;
      setAppearance(stored);
      return null;
    } catch (e) {
      setAppearance(saved.current);
      const why = e instanceof SettingsReadError ? e.message : `Couldn't save the appearance settings: ${e instanceof Error ? e.message : String(e)}`;
      setError(why);
      return why;
    }
  }, [sync]);

  const highContrast = contrastMoreOf(appearance.contrast, contrastMore);
  const value = useMemo(() => ({ appearance, highContrast, ready, save, error, wtFiles, sync }), [appearance, highContrast, ready, save, error, wtFiles, sync]);
  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}

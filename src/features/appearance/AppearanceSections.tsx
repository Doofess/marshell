import { useEffect, useEffectEvent, useId, useMemo, useState, type KeyboardEvent, type ReactNode } from "react";
import { Switch } from "../../components/Switch/Switch";
import type { Appearance } from "../../generated/Appearance";
import type { FoundFile } from "../../generated/FoundFile";
import type { ImportedTheme } from "../../generated/ImportedTheme";
import type { InstalledFonts } from "../../generated/InstalledFonts";
import { getEndpoint } from "../../lib/api/client";
import { settings as settingsApi } from "../../lib/api/settings";
import { shortcutLabel, TERMINAL_COPY, TERMINAL_PASTE, type Os } from "../../lib/keymap";
import { toggledText } from "../browser/browserMenu";
import { SETTINGS_UNREAD } from "../browser/cookies";
import { FontPicker } from "../terminal/FontPicker";
import { useRightClickPastes } from "../terminal/rightClickSetting";
import { fontStack, resolveTerminalFont } from "../terminal/terminalFont";
import { resolveTerminalTheme, type Scheme } from "../terminal/terminalTheme";
import { useAppScheme } from "../terminal/useAppScheme";
import { addImported, removeImported } from "./appearanceEdits";
import { useAppearance } from "./AppearanceProvider";
import { applyChosenFont, chooseFont, draftsOf, NO_FONT, refill, type Draft, type Field, type FontDraft } from "./drafts";
import { importThemeFile, MAX_THEME_FILE } from "./import/importTheme";
import { schemesInFiles } from "./import/windowsTerminal";
import { terminalThemeOf, wtFont } from "./terminalSettings";
import "../settings/Settings.css";
import "./AppearanceSections.css";

/** Where a failed save is shown: next to the part that was changed. */
export type ErrorPlace = "theme" | "terminal" | "imported";

export type AppearanceViewState = {
  appearance: Appearance;
  /** The scheme the app shows now, for the terminal preview. */
  app: Scheme;
  /** Whether High contrast is on, which gives the terminals true black or pure white. */
  highContrast: boolean;
  wtFiles: FoundFile[] | null;
  /** The fonts installed on this PC, for the font list; null while they are read. */
  fonts: InstalledFonts | null;
  error: { at: ErrorPlace; text: string } | null;
  size: Draft;
  /** The terminal font chosen in the list and what Apply did. */
  font: FontDraft;
  /** "Mouse copies and pastes": `on` is null until the settings are read, `failed` after a read that failed. */
  rightClick: { on: boolean | null; failed: boolean };
  importError: string | null;
};

export type AppearanceHandlers = {
  save(next: Appearance, at: ErrorPlace): void;
  /** Chooses a terminal font, which only the preview shows until it is applied. */
  chooseFont(family: string): void;
  applyFont(): void;
  /** Says something through the window's announcer. */
  say(text: string): void;
  onSizeText(text: string): void;
  commitSize(): void;
  setRightClick(on: boolean): void;
  importFile(file: File): void;
  onClose?(): void;
};

const RIGHT_CLICK = "Mouse copies and pastes";
const rightClickHelp = (os: Os) =>
  `When on, highlighting copies and a right-click pastes text. When off, ${shortcutLabel(TERMINAL_COPY, os)} or the menu copies, and ${shortcutLabel(TERMINAL_PASTE, os)} or the menu pastes.`;
const NOT_SAVED = "The setting wasn't saved.";

/** Saves "Mouse copies and pastes" and says what happened. */
export function saveRightClick(set: (on: boolean) => Promise<void>, say: (text: string) => void, on: boolean): Promise<void> {
  return set(on).then(
    () => say(toggledText(RIGHT_CLICK, on)),
    () => say(NOT_SAVED),
  );
}

const ANSI_KEYS =["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white", "brightBlack", "brightRed", "brightGreen", "brightYellow", "brightBlue", "brightMagenta", "brightCyan", "brightWhite"] as const;

const onEnter = (commit: () => void) => (e: KeyboardEvent) => {
  if (e.key === "Enter") commit();
};

function ErrorAt({ at, error }: { at: ErrorPlace; error: AppearanceViewState["error"] }) {
  return error?.at === at ? (
    <p className="appearance__error">{error.text}</p>
  ) : null;
}

/** A native radio group drawn as chips; the chosen one carries the selected mark. */
export function Choice<T extends string>({ legend, help, name, value, options, onPick, disabled, lines }: { legend: string; help?: string; name: string; value: T | null; options: readonly (readonly [T, string])[]; onPick: (v: T) => void; disabled?: string; lines?: Partial<Record<T, string>> }) {
  const helpId = useId();
  const whyId = useId();
  const describedBy = [help ? helpId : null, disabled ? whyId : null].filter((x) => x !== null).join(" ");
  return (
    <fieldset className="appearance__group" aria-describedby={describedBy || undefined} data-disabled={disabled ? "true" : undefined}>
      <legend className="field__label">{legend}</legend>
      {help && (
        <p id={helpId} className="field__help">
          {help}
        </p>
      )}
      <div className="appearance__chips">
        {options.map(([v, label]) => (
          <label key={v} className="appearance__chip is-selected-mark" data-selected={v === value ? "true" : undefined}>
            <input type="radio" name={name} value={v} checked={v === value} disabled={disabled !== undefined} onChange={() => onPick(v)} />
            <span>{label}</span>
          </label>
        ))}
      </div>
      {lines && (
        <ul className="appearance__lines">
          {options.map(([v, label]) => (
            <li key={v} className="field__help">
              <strong>{label}</strong>
              {": "}
              {lines[v]}
            </li>
          ))}
        </ul>
      )}
      {disabled && (
        <p id={whyId} className="field__help">
          {disabled}
        </p>
      )}
    </fieldset>
  );
}

function Section({ title, children }: { title: string; children: ReactNode }) {
  const id = useId();
  return (
    <section className="appearance__section" aria-labelledby={id}>
      <h3 id={id} className="appearance__heading">
        {title}
      </h3>
      {children}
    </section>
  );
}

const setter = (a: Appearance, handlers: AppearanceHandlers) => (patch: Partial<Appearance>, at: ErrorPlace) => handlers.save({ ...a, ...patch }, at);

/** The Appearance section's fields: app theme, contrast and text size. The shell draws the heading and the page. */
export function AppearanceView({ state, handlers }: { state: AppearanceViewState; handlers: AppearanceHandlers }) {
  const { appearance: a, error } = state;
  const set = setter(a, handlers);

  return (
    <div className="appearance">
      <div className="appearance__section">
        <Choice legend="Theme" name="theme" value={a.theme} options={[["follow-system", "Follow system"], ["dark", "Dark"], ["light", "Light"]]} onPick={(theme) => set({ theme }, "theme")} />
        <Choice legend="High contrast" help="Follow system turns this on when Windows asks for more contrast." name="contrast" value={a.contrast} options={[["follow-system", "Follow system"], ["on", "On"], ["off", "Off"]]} onPick={(contrast) => set({ contrast }, "theme")} />
        <Choice legend="Text size" help="Changes the size of StackADE's text. The terminal font size is set in Terminal." name="text-size" value={a.text_size} options={[["default", "Default"], ["large", "Large"], ["larger", "Larger"]]} onPick={(text_size) => set({ text_size }, "theme")} />
        <ErrorAt at="theme" error={error} />
      </div>
    </div>
  );
}

/** The Terminal section's fields: the terminal theme and its preview, the font, the font size, "Mouse copies and pastes", and imported themes. */
export function TerminalView({ state, handlers, os = "windows" }: { state: AppearanceViewState; handlers: AppearanceHandlers; os?: Os }) {
  const { appearance: a, error } = state;
  const ids = { themeHelp: useId(), size: useId(), sizeWhy: useId(), file: useId(), rightClickHelp: useId() };
  const preview = resolveTerminalTheme({ ...terminalThemeOf(a, null), app: state.app, highContrast: state.highContrast }).theme;
  // The preview shows the chosen font before it is applied.
  const font = resolveTerminalFont({ ...a.terminal_font, family: state.font.choice ?? a.terminal_font.family });
  const { themes: found, note: skippedNote } = useMemo(() => schemesInFiles((state.wtFiles ?? []).map((f) => f.text)), [state.wtFiles]);
  const have = new Set(a.imported_themes.map((t) => t.id));
  const set = setter(a, handlers);

  return (
    <div className="appearance">
      <div className="appearance__section">
          <div className="appearance__group">
            <label className="field__label" htmlFor={`${ids.themeHelp}-select`}>
              Terminal theme
            </label>
            <p id={ids.themeHelp} className="field__help">
              Applies to every terminal, unless its shell profile picks its own. A running program may not notice the change until it redraws or restarts.
            </p>
            <select id={`${ids.themeHelp}-select`} className="field__control" aria-describedby={ids.themeHelp} value={a.terminal_theme} onChange={(e) => set({ terminal_theme: e.target.value }, "terminal")}>
              <option value="follow-app">Follow the app</option>
              <option value="dark">Dark</option>
              <option value="light">Light</option>
              {a.imported_themes.map((t) => (
                <option key={t.id} value={t.id}>
                  {t.name}
                </option>
              ))}
            </select>
            <div className="appearance__preview" style={{ background: preview.background, color: preview.foreground, fontFamily: fontStack(font.family, wtFont(state.wtFiles ?? [])?.family) }} role="img" aria-label="Preview of the terminal theme's colours">
              <span className="appearance__preview-text" aria-hidden="true">
                ~/stackade $ ls
              </span>
              <span className="appearance__ansi" aria-hidden="true">
                {ANSI_KEYS.map((k) => (
                  <span key={k} className="appearance__ansi-cell" style={{ background: preview[k] }} />
                ))}
              </span>
            </div>
          </div>

          <div className="appearance__group">
            <FontPicker family={a.terminal_font.family} draft={state.font} fonts={state.fonts} onPick={handlers.chooseFont} onApply={handlers.applyFont} announce={handlers.say} />
          </div>

          <div className="appearance__group">
            <label className="field__label" htmlFor={ids.size}>
              Terminal font size
            </label>
            <input
              id={ids.size}
              type="number"
              min={8}
              max={32}
              step={1}
              className="field__control appearance__size"
              data-field="size"
              value={state.size.text}
              aria-invalid={state.size.reason ? true : undefined}
              aria-describedby={state.size.reason ? ids.sizeWhy : undefined}
              onChange={(e) => handlers.onSizeText(e.target.value)}
              onBlur={handlers.commitSize}
              onKeyDown={onEnter(handlers.commitSize)}
            />
            {state.size.reason && (
              <p id={ids.sizeWhy} className="field__why">
                {state.size.reason}
              </p>
            )}
          </div>
          <ErrorAt at="terminal" error={error} />
      </div>

      <div className="appearance__section">
        <Switch label={RIGHT_CLICK} checked={state.rightClick.on === true} disabled={state.rightClick.on === null} reason={state.rightClick.on === null && state.rightClick.failed ? SETTINGS_UNREAD : undefined} describedBy={ids.rightClickHelp} onChange={handlers.setRightClick} />
        <p id={ids.rightClickHelp} className="field__help">
          {rightClickHelp(os)}
        </p>
      </div>

        <Section title="Imported themes">
          <div className="appearance__group">
            <label className="field__label" htmlFor={ids.file}>
              Import a theme file
            </label>
            <p className="field__help">A Windows Terminal settings or scheme file, an iTerm2 .itermcolors file, or a VS Code colour theme.</p>
            <input
              id={ids.file}
              type="file"
              accept=".json,.itermcolors"
              className="appearance__file"
              onChange={(e) => {
                const file = e.target.files?.[0];
                if (file) handlers.importFile(file);
                e.target.value = "";
              }}
            />
            {state.importError && (
              <p className="field__why">
                {state.importError}
              </p>
            )}
          </div>

          {a.imported_themes.length > 0 && (
            <ul className="appearance__list" aria-label="Your imported themes">
              {a.imported_themes.map((t) => (
                <li key={t.id} className="appearance__row">
                  <ThemeDots theme={t} />
                  <span className="appearance__row-name">{t.name}</span>
                  <button type="button" className="settings__btn" aria-label={`Remove ${t.name}`} onClick={() => handlers.save(removeImported(a, t.id), "imported")}>
                    Remove
                  </button>
                </li>
              ))}
            </ul>
          )}

          <h4 className="field__label">In your Windows Terminal settings</h4>
          {found.length === 0 ? (
            <p className="field__help">{skippedNote ?? (state.wtFiles?.length ? "Your Windows Terminal settings have no colour schemes." : "No Windows Terminal settings found.")}</p>
          ) : (
            <ul className="appearance__list" aria-label="Schemes in your Windows Terminal settings">
              {found.map((t, i) => (
                <li key={`${t.id}-${i}`} className="appearance__row">
                  <ThemeDots theme={t} />
                  <span className="appearance__row-name">{t.name}</span>
                  <button type="button" className="settings__btn" aria-label={have.has(t.id) ? `${t.name} added` : `Add ${t.name}`} disabled={have.has(t.id)} onClick={() => handlers.save(addImported(a, [t]), "imported")}>
                    {have.has(t.id) ? "Added" : "Add"}
                  </button>
                </li>
              ))}
            </ul>
          )}
          {found.length > 0 && skippedNote && <p className="field__help">{skippedNote}</p>}
          <ErrorAt at="imported" error={error} />
        </Section>
    </div>
  );
}

/** A theme's background with its first eight colours, as a small sample next to its name. */
function ThemeDots({ theme }: { theme: ImportedTheme }) {
  return (
    <span className="appearance__dots" style={{ background: theme.colors.background }} aria-hidden="true">
      {theme.colors.ansi.slice(1, 7).map((c, i) => (
        <span key={i} style={{ background: c }} />
      ))}
    </span>
  );
}

const sizeReason = "Enter a whole number from 8 to 32.";

/** The state and handlers both sections share: the saved settings, the drafts being typed, and where a failed save shows. */
function useAppearanceSection(announce: ((text: string) => void) | undefined, onClose?: () => void) {
  const { appearance, highContrast, save, error, wtFiles } = useAppearance();
  const scheme = useAppScheme();
  const rightClick = useRightClickPastes();
  // Which part this section last saved. A failed save shows (and is said) only in the section that made it.
  const [at, setAt] = useState<ErrorPlace | null>(null);
  const [drafts, setDrafts] = useState(() => draftsOf(appearance));
  const { size } = drafts;
  const setSize = (next: Draft) => setDrafts((d) => ({ ...d, size: next }));
  const [importError, setImportError] = useState<string | null>(null);
  // Held here, so it lasts while the Settings page is open and nothing outside it sees it.
  const [font, setFont] = useState(NO_FONT);
  // The settings may arrive after the section mounted: the fields then take the saved values, except one being typed in.
  const refillNow = useEffectEvent(() => {
    const focused = document.activeElement instanceof HTMLElement ? (document.activeElement.dataset.field as Field | undefined) : undefined;
    setDrafts((d) => refill(d, appearance, focused ?? null));
  });
  useEffect(() => {
    refillNow();
  }, [appearance.terminal_font.size]);
  // The window has one live region (its announcer): failures are said there and shown in words beside their section.
  const say = useEffectEvent((text: string) => announce?.(text));
  const mine = useEffectEvent(() => at !== null);
  useEffect(() => {
    if (error && mine()) say(error);
  }, [error]);
  useEffect(() => {
    if (importError) say(importError);
  }, [importError]);

  const handlers: AppearanceHandlers = {
    save(next, section) {
      setAt(section);
      void save(next);
    },
    chooseFont: (family) => setFont((d) => chooseFont(d, family)),
    applyFont() {
      // Why it failed is said beside Apply, so the section's own error line stays out of it.
      setAt(null);
      applyChosenFont(font, appearance, save, setFont);
    },
    say: (text) => announce?.(text),
    onSizeText: (text) => setSize({ text, reason: null }),
    commitSize() {
      const n = Number(size.text);
      if (!/^\d+$/.test(size.text.trim()) || n < 8 || n > 32) return setSize({ ...size, reason: sizeReason });
      if (n !== appearance.terminal_font.size) handlers.save({ ...appearance, terminal_font: { ...appearance.terminal_font, size: n } }, "terminal");
    },
    setRightClick: (on) => void saveRightClick(rightClick.set, (text) => announce?.(text), on),
    importFile(file) {
      setImportError(null);
      if (file.size > MAX_THEME_FILE) return setImportError(`${file.name} is too large to be a theme file.`);
      file
        .text()
        .then((text) => {
          const result = importThemeFile(file.name, text);
          if (!result.ok) return setImportError(result.reason);
          handlers.save(addImported(appearance, result.themes), "imported");
          const imported = result.themes.length === 1 ? `Imported ${result.themes[0]!.name}.` : `Imported ${result.themes.length} themes.`;
          announce?.(result.note ? `${imported} ${result.note}` : imported);
        })
        .catch(() => setImportError(`Couldn't read ${file.name}.`));
    },
    onClose,
  };

  const state: AppearanceViewState = { appearance, app: appearance.theme === "follow-system" ? scheme : appearance.theme, highContrast, wtFiles, fonts: null, error: error && at ? { at, text: error } : null, size, font, rightClick, importError };
  return { state, handlers };
}

/** The installed fonts, read when the Terminal section first opens (the core reads them at each request, which can take a second). */
function useInstalledFonts(): InstalledFonts | null {
  const [fonts, setFonts] = useState<InstalledFonts | null>(null);
  useEffect(() => {
    let live = true;
    const unlisted = { listed: false, families: [] };
    getEndpoint()
      .then((ep) => settingsApi.fonts(ep))
      .then(
        (read) => live && setFonts(read),
        () => live && setFonts(unlisted),
      );
    return () => {
      live = false;
    };
  }, []);
  return fonts;
}

/**
 * The Appearance section of the Settings page: app theme, contrast and text size. It draws no heading, dialog or Close
 * button (the shell does) and says failures through `announce`. Nothing in it opens a popup, so it never handles Escape.
 */
export function AppearanceSection({ announce }: { announce?: (text: string) => void }) {
  const { state, handlers } = useAppearanceSection(announce);
  return <AppearanceView state={state} handlers={handlers} />;
}

/**
 * The Terminal section: terminal theme and preview, font, font size, "Mouse copies and pastes" and imported themes. The font list's search box prevents
 * its Escape while it holds text, so the page stays open (`settingsKey`); the theme import has no popup.
 */
export function TerminalSection({ announce, os }: { announce?: (text: string) => void; os: Os }) {
  const { state, handlers } = useAppearanceSection(announce);
  const fonts = useInstalledFonts();
  return <TerminalView state={{ ...state, fonts }} handlers={handlers} os={os} />;
}

import type { Appearance } from "../../generated/Appearance";
import type { CreateSessionRequest } from "../../generated/CreateSessionRequest";
import type { FoundFile } from "../../generated/FoundFile";
import type { Profile } from "../../generated/Profile";
import type { Drawn } from "../../lib/api/sessions";
import type { TerminalThemeProp } from "../terminal/TerminalView";
import { appHighContrast, appScheme, resolveTerminalTheme, schemeOfBackground, type Scheme } from "../terminal/terminalTheme";
import { normalizeColor } from "./import/colors";
import { wtDefaultFont } from "./import/windowsTerminal";

/** What a terminal needs from the Appearance settings to pick its theme, with its profile's override (absent: none). */
export function terminalThemeOf(a: Appearance, override: string | null | undefined): TerminalThemeProp {
  return { setting: a.terminal_theme, override: override ?? null, imported: a.imported_themes, protection: a.contrast_protection };
}

/** What the window shows that a terminal's theme follows. */
export type Look = { app: Scheme; highContrast: boolean };

/** Read off the root as `TerminalView` reads it (browser only). */
const windowLook = (): Look => ({ app: appScheme(), highContrast: appHighContrast() });

const hex = (channel: number) => channel.toString(16).padStart(2, "0");

/** A theme's background as the core takes it, `#rrggbb` in lower case. Undefined for what can't be made one, so nothing is sent. */
function sentBackground(colour: string | undefined): string | undefined {
  if (colour === undefined) return undefined;
  const rgb = /^rgba?\(\s*(\d{1,3})[\s,]+(\d{1,3})[\s,]+(\d{1,3})(?:\s*[,/]\s*[\d.]+%?)?\s*\)$/i.exec(colour.trim());
  if (!rgb) return normalizeColor(colour) ?? undefined;
  const channels = rgb.slice(1, 4).map(Number);
  return channels.every((c) => c <= 255) ? `#${channels.map(hex).join("")}` : undefined;
}

/**
 * What a start says of its terminal's colours (#344), from the theme `TerminalView` draws a tab of this profile with, so
 * that there is no second list of colours: `color_scheme` sets COLORFGBG and `terminal_background` TERMINAL_BACKGROUND.
 */
export function terminalColors(a: Appearance, profiles: Profile[], profileId: string | undefined, look: Look = windowLook()): { color_scheme: Scheme; terminal_background: string | undefined } {
  const override = profiles.find((p) => p.id === profileId)?.terminal_theme;
  const drawn = resolveTerminalTheme({ ...terminalThemeOf(a, override), ...look });
  const background = sentBackground(drawn.theme.background);
  return { color_scheme: background === undefined ? drawn.scheme : schemeOfBackground(background), terminal_background: background };
}

/** The request with the colours its session's terminal will show, so the core can set them before the program starts. */
export function withTerminalColors(req: CreateSessionRequest, profiles: Profile[], a: Appearance, look?: Look): CreateSessionRequest & Drawn {
  return { ...req, ...terminalColors(a, profiles, req.profile_id, look) };
}

/**
 * The background for History's Resume and Fork. The core picks their new tab's profile, which the window can't know: the
 * default one, or for a WSL conversation its distro's. Sent only where all of those draw the same, since no value is
 * better than a wrong one.
 */
export function historyBackground(a: Appearance, profiles: Profile[], defaultProfileId: string, look?: Look): string | undefined {
  const starts = [defaultProfileId, ...profiles.filter((p) => p.family === "wsl").map((p) => p.id)];
  const backgrounds = new Set(starts.map((id) => terminalColors(a, profiles, id, look).terminal_background));
  return backgrounds.size === 1 ? [...backgrounds][0] : undefined;
}

/** The default profile font of the first Windows Terminal settings file that names one; a file that doesn't parse is skipped. */
export function wtFont(files: FoundFile[]): { family?: string; size?: number } | null {
  for (const f of files) {
    try {
      const font = wtDefaultFont(f.text);
      if (font.family) return font;
    } catch {
      // Not valid JSON: try the next file.
    }
  }
  return null;
}

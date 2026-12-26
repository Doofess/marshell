import type { InstalledFonts } from "../../generated/InstalledFonts";
import type { TerminalFont } from "../../generated/TerminalFont";

/** Shipped with the app (src/styles/fonts.css), so the terminal always has a font with every box-drawing glyph. */
export const BUNDLED_FONT = "JetBrains Mono";

export type ResolvedFont = { family: string; size: number };

/** The terminal's font: the one you picked, else the bundled one, at your size. */
export function resolveTerminalFont(setting: TerminalFont): ResolvedFont {
  return { family: setting.family?.trim() || BUNDLED_FONT, size: setting.size };
}

/** The fonts shipped with the app (src/styles/fonts.css), in the order the picker lists them. */
export const BUNDLED_FONTS = ["JetBrains Mono", "Cascadia Mono", "Atkinson Hyperlegible Mono"] as const;

/** One font in the picker's list. `aliases` are the other names it answers to; `missing` says this PC doesn't have it. */
export type FontRow = { name: string; aliases: readonly string[]; missing?: boolean };

const same = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();

/**
 * The picker's rows and the one the saved family means: the bundled fonts, then the installed fixed-width ones by name (as the
 * core sends them), each once. The saved font is always among them: an installed one that isn't fixed-width stays in place,
 * and one no font answers to leads the list. `fonts` is null while the list is read; only a list that was read can say a font
 * is missing.
 */
export function fontRows(saved: string | null | undefined, fonts: InstalledFonts | null): { rows: FontRow[]; chosen: FontRow } {
  const name = saved?.trim() || BUNDLED_FONT;
  const installed = fonts?.listed ? fonts.families : [];
  const answers = (r: FontRow) => [r.name, ...r.aliases].some((n) => same(n, name));
  const bundled: FontRow[] = BUNDLED_FONTS.map((b) => ({ name: b, aliases: installed.find((f) => same(f.name, b))?.other_names ?? [] }));
  const others = installed
    .filter((f) => !BUNDLED_FONTS.some((b) => same(b, f.name)))
    .map((f) => ({ row: { name: f.name, aliases: f.other_names } as FontRow, fixed: f.fixed_width }))
    .filter(({ row, fixed }) => fixed || answers(row))
    .map(({ row }) => row);
  const rows = [...bundled, ...others];
  const found = rows.find((r) => same(r.name, name)) ?? rows.find(answers);
  if (found) return { rows, chosen: found };
  const chosen: FontRow = fonts?.listed ? { name, aliases: [], missing: true } : { name, aliases: [] };
  return { rows: [chosen, ...rows], chosen };
}

/** The rows with one name holding every word of the query, ignoring case. An empty query keeps them all. */
export function filterFontRows(rows: readonly FontRow[], query: string): FontRow[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  return rows.filter((r) => [r.name, ...r.aliases].some((n) => words.every((w) => n.toLowerCase().includes(w))));
}

/**
 * The CSS font stack xterm gets: the family, the bundled font for any glyph it lacks, system monospace, then Windows
 * Terminal's (Nerd) font so powerline glyphs still resolve.
 */
export function fontStack(family: string, wtFamily?: string): string {
  const clean = (s: string) => s.replace(/["\\]/g, "");
  const name = clean(family);
  const stack = name === BUNDLED_FONT ? [`"${BUNDLED_FONT}"`, "monospace"] : [`"${name}"`, `"${BUNDLED_FONT}"`, "monospace"];
  const wt = wtFamily ? clean(wtFamily).trim() : "";
  if (wt && wt.toLowerCase() !== name.toLowerCase() && wt.toLowerCase() !== BUNDLED_FONT.toLowerCase()) stack.push(`"${wt}"`);
  return stack.join(", ");
}

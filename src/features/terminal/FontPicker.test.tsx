import { readFileSync } from "node:fs";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { InstalledFonts } from "../../generated/InstalledFonts";
import type { FontDraft } from "../appearance/drafts";
import { FontPicker, pickerKey, SAMPLE_LINE, scrollRowIntoList } from "./FontPicker";
import { fontStack } from "./terminalFont";

const noop = () => {};
const font = (name: string, other_names: string[] = []) => ({ name, other_names, fixed_width: true });
const PC: InstalledFonts = { listed: true, families: [font("Consolas"), font("JetBrainsMono Nerd Font", ["JetBrainsMono NF"])] };
type Over = { family?: string | null; fonts?: InstalledFonts | null; query?: string; choice?: string | null; apply?: FontDraft["apply"] };
const html = ({ family = null, fonts = PC, query, choice = null, apply = null }: Over = {}) => renderToStaticMarkup(<FontPicker family={family} draft={{ choice, apply }} fonts={fonts} defaultQuery={query} onPick={noop} onApply={noop} />);
const options = (m: string) => [...m.matchAll(/<li[^>]*role="option"[^>]*>.*?<\/li>/gs)].map((x) => x[0]);
const nameOf = (option: string) => option.match(/class="font-picker__name"[^>]*>([^<]*)</)?.[1];
const selected = (m: string) => options(m).filter((o) => o.includes('aria-selected="true"')).map(nameOf);
const inUse = (m: string) => options(m).filter((o) => o.includes(">In use<")).map(nameOf);
const esc = (s: string) => s.replace(/"/g, "&quot;");
const input = (m: string) => m.match(/<input[^>]*>/)?.[0] ?? "";
const attr = (tag: string, name: string) => tag.match(new RegExp(` ${name}="([^"]*)"`))?.[1];

describe("FontPicker markup", () => {
  it("is a searchable list named Terminal font: a combobox over a listbox", () => {
    const m = html();
    const box = input(m);
    expect(attr(box, "role")).toBe("combobox");
    expect(m).toMatch(new RegExp(`<label[^>]*for="${attr(box, "id")}"[^>]*>Terminal font</label>`));
    expect(m).toMatch(new RegExp(`<ul[^>]*id="${attr(box, "aria-controls")}"[^>]*role="listbox"`));
    expect(attr(box, "aria-expanded")).toBe("true");
    expect(options(m).map(nameOf)).toEqual(["JetBrains Mono", "Cascadia Mono", "Atkinson Hyperlegible Mono", "Consolas", "JetBrainsMono Nerd Font"]);
  });

  it("draws every row in its own font, with the sample line", () => {
    expect(SAMPLE_LINE).toBe("0O 1lI {} => ~/src $ git status");
    for (const o of options(html())) {
      expect(o).toContain(esc(`font-family:${fontStack(nameOf(o)!)}`));
      expect(o).toContain(SAMPLE_LINE.replace(">", "&gt;"));
    }
  });

  it("marks the chosen font selected, and starts the keys on it", () => {
    expect(selected(html())).toEqual(["JetBrains Mono"]);
    const m = html({ family: "JetBrainsMono NF" });
    expect(selected(m)).toEqual(["JetBrainsMono Nerd Font"]);
    const chosen = options(m).find((o) => o.includes('aria-selected="true"'))!;
    expect(attr(input(m), "aria-activedescendant")).toBe(attr(chosen, "id"));
    expect(chosen).toContain('data-active="true"');
  });

  it("selects the font chosen and not yet applied, starts the keys on it, and still says in words which one is in use", () => {
    const m = html({ choice: "Consolas" });
    expect(selected(m)).toEqual(["Consolas"]);
    const chosen = options(m).find((o) => o.includes('aria-selected="true"'))!;
    expect(attr(input(m), "aria-activedescendant")).toBe(attr(chosen, "id"));
    expect(chosen).not.toContain("In use");
    expect(inUse(m)).toEqual(["JetBrains Mono"]);
  });

  it("marks one row in use when nothing else is chosen, under any name the saved font answers to", () => {
    expect(inUse(html({ family: "JetBrainsMono NF" }))).toEqual(["JetBrainsMono Nerd Font"]);
  });

  it("calls a saved font that isn't installed saved, not in use, since another one is drawn", () => {
    const m = html({ family: "JetBrains Mono Nerd", choice: "Consolas" });
    const row = options(m)[0]!;
    expect(row).toContain(">Saved<");
    expect(row).not.toContain("In use");
    expect(attr(row, "aria-label")).toBe("JetBrains Mono Nerd. Saved. Not found on this PC. JetBrains Mono is drawn instead.");
    expect(inUse(m)).toEqual([]);
  });

  it("says a saved font that isn't installed wasn't found, and which font is drawn, on screen and to a screen reader", () => {
    const m = html({ family: "JetBrains Mono Nerd" });
    const row = options(m)[0]!;
    expect(nameOf(row)).toBe("JetBrains Mono Nerd");
    expect(selected(m)).toEqual(["JetBrains Mono Nerd"]);
    expect(row).toContain(">Not found on this PC. JetBrains Mono is drawn instead.<");
    expect(attr(row, "aria-label")).toBe("JetBrains Mono Nerd. Saved. Not found on this PC. JetBrains Mono is drawn instead.");
    // The box is described by the same words, so they are heard on focus too.
    expect(m).toMatch(new RegExp(`id="${attr(input(m), "aria-describedby")}"[^>]*>Not found on this PC`));
    expect(html({ family: "Consolas" })).not.toContain("Not found");
  });

  it("offers the bundled fonts while the list is read and says so", () => {
    const m = html({ fonts: null });
    expect(options(m).map(nameOf)).toEqual(["JetBrains Mono", "Cascadia Mono", "Atkinson Hyperlegible Mono"]);
    expect(m).toContain("Reading the installed fonts…");
    expect(m).toMatch(new RegExp(`id="${attr(input(m), "aria-describedby")}"[^>]*>Reading the installed fonts…`));
  });

  it("offers the bundled fonts where the installed ones can't be listed and says so", () => {
    const m = html({ fonts: { listed: false, families: [] } });
    expect(options(m)).toHaveLength(3);
    expect(m).toContain("Installed fonts can&#x27;t be listed here, so only Marshell&#x27;s own are shown.");
    expect(m).not.toContain("Not found");
    expect(html()).not.toContain("listed here");
  });

  it("filters by the query, the keys on the first match", () => {
    const m = html({ query: "jetbrains nf" });
    expect(options(m).map(nameOf)).toEqual(["JetBrainsMono Nerd Font"]);
    expect(attr(input(m), "value")).toBe("jetbrains nf");
    expect(attr(input(m), "aria-activedescendant")).toBe(attr(options(m)[0]!, "id"));
    expect(selected(m)).toEqual([]);
  });

  it("says when nothing is found", () => {
    const m = html({ query: "zzz" });
    expect(m).toContain("No font matches “zzz”");
    expect(m).not.toContain('role="listbox"');
    expect(attr(input(m), "aria-expanded")).toBe("false");
    expect(input(m)).not.toMatch(/aria-activedescendant|aria-controls/);
  });

  it("has no text field for another font and no Match my terminal", () => {
    expect(html({ family: "Fira Code" })).not.toMatch(/Another font|Match my terminal|type="radio"/);
  });
});

describe("FontPicker Apply", () => {
  const button = (m: string) => m.match(/<button[^>]*>.*?<\/button>/s)?.[0] ?? "";
  /** The words beside the button: the element it is described by. */
  const line = (m: string) => m.match(new RegExp(`id="${attr(button(m), "aria-describedby")}"[^>]*>([^<]*)<`))?.[1];
  const off = (m: string) => attr(button(m), "aria-disabled") === "true";
  const applied = (name: string, underWay = false, failure: string | null = null) => ({ name, underWay, failure });

  it("has an Apply button after the list, never `disabled`, so it keeps the keyboard", () => {
    const m = html();
    expect(button(m)).toContain(">Apply</button>");
    expect(button(m)).toContain('type="button"');
    expect(button(m)).not.toMatch(/ disabled(=|>| )/);
    expect(m.indexOf("<button")).toBeGreaterThan(m.indexOf("</ul>"));
  });

  it("is off with nothing new chosen and says why", () => {
    for (const choice of [null, "JetBrains Mono"]) {
      const m = html({ choice });
      expect(off(m)).toBe(true);
      expect(line(m)).toBe("JetBrains Mono is already in use.");
    }
    // Chosen again under another of the saved font's names: still nothing new.
    expect(off(html({ family: "JetBrainsMono NF", choice: "JetBrainsMono Nerd Font" }))).toBe(true);
    const missing = html({ family: "Fira Code" });
    expect(off(missing)).toBe(true);
    expect(line(missing)).toBe("Fira Code is already your saved font.");
  });

  it("is on for a font chosen and not applied, and says it isn't applied", () => {
    const m = html({ choice: "Consolas" });
    expect(off(m)).toBe(false);
    expect(line(m)).toBe("Consolas isn&#x27;t applied yet.");
    expect(m).not.toContain("Applied.");
  });

  it("is off while an Apply is under way, whatever is chosen", () => {
    for (const choice of ["Consolas", "Cascadia Mono"]) {
      const m = html({ family: "Consolas", choice, apply: applied("Consolas", true) });
      expect(off(m)).toBe(true);
      expect(line(m)).toBe("Applying Consolas…");
    }
  });

  it("says in words that the font was applied, naming it", () => {
    const m = html({ family: "Consolas", choice: "Consolas", apply: applied("Consolas") });
    expect(off(m)).toBe(true);
    expect(line(m)).toBe("Applied. Your terminals use Consolas.");
  });

  it("says a save that failed and why, with Apply on to try again", () => {
    const m = html({ choice: "Consolas", apply: applied("Consolas", false, "Couldn't save the appearance settings: offline") });
    expect(off(m)).toBe(false);
    expect(line(m)).toBe("Consolas wasn&#x27;t applied. Couldn&#x27;t save the appearance settings: offline");
    expect(selected(m)).toEqual(["Consolas"]);
  });

  it("never says applied while another font is the one in use", () => {
    const m = html({ choice: "Consolas", apply: applied("Consolas") });
    expect(off(m)).toBe(false);
    expect(line(m)).toBe("Consolas isn&#x27;t applied yet.");
  });

  it("says applied when a save made meanwhile stored the font whose own save failed", () => {
    const m = html({ family: "Consolas", choice: "Consolas", apply: applied("Consolas", false, "offline") });
    expect(line(m)).toBe("Applied. Your terminals use Consolas.");
  });
});

describe("pickerKey", () => {
  const key = (k: string, isComposing = false) => ({ key: k, isComposing });
  it("moves with the arrows and picks with Enter", () => {
    expect(pickerKey(key("ArrowDown"), "")).toBe("next");
    expect(pickerKey(key("ArrowUp"), "a")).toBe("previous");
    expect(pickerKey(key("Enter"), "")).toBe("pick");
  });
  it("Esc clears a query, and with none is left to the page", () => {
    expect(pickerKey(key("Escape"), "fi")).toBe("clear");
    expect(pickerKey(key("Escape"), "")).toBeNull();
  });
  it("leaves typing alone, and every key of an input method composing", () => {
    expect(pickerKey(key("a"), "")).toBeNull();
    expect(pickerKey(key("Home"), "")).toBeNull();
    expect(pickerKey(key("Enter", true), "")).toBeNull();
  });
});

describe("scrollRowIntoList", () => {
  const list = (scrollTop: number) => ({ scrollTop, clientHeight: 100 });
  it("scrolls the list, and nothing else, just far enough for the row", () => {
    const below = list(0);
    scrollRowIntoList(below, { offsetTop: 300, offsetHeight: 40 });
    expect(below.scrollTop).toBe(240);
    const above = list(200);
    scrollRowIntoList(above, { offsetTop: 40, offsetHeight: 40 });
    expect(above.scrollTop).toBe(40);
    const seen = list(20);
    scrollRowIntoList(seen, { offsetTop: 40, offsetHeight: 40 });
    expect(seen.scrollTop).toBe(20);
  });
});

describe("FontPicker.css", () => {
  const css = readFileSync(new URL("./FontPicker.css", import.meta.url), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
  const rule = (selector: string) => css.match(new RegExp(`(?:^|\\})\\s*${selector.replace(/[.[\]"=]/g, "\\$&")}\\s*\\{([^{}]*)\\}`))?.[1] ?? "";
  const forced = css.slice(css.indexOf("@media (forced-colors: active)"));

  it("bounds the list by the page's height and scrolls it", () => {
    const list = rule(".font-picker__list");
    expect(list).toMatch(/max-block-size:\s*clamp\([^;]*cqb/);
    expect(list).toMatch(/overflow-y:\s*auto/);
  });

  it("draws a row's font only when it comes into view, at a height no font can change", () => {
    const row = rule(".font-picker__option");
    expect(row).toMatch(/content-visibility:\s*auto/);
    expect(row).toMatch(/(?:^|[\s;])block-size:\s*calc\(/);
    expect(row).toMatch(/line-height:\s*[\d.]+;/);
  });

  it("tells the keys' row from the chosen one in forced colours, by line style and colour", () => {
    expect(forced).toMatch(/\[data-active\]\s*\{[^}]*outline:\s*2px dashed CanvasText/);
    expect(forced).toMatch(/\[data-active\]\[aria-selected="true"\]\s*\{[^}]*outline:\s*2px dashed Highlight/);
  });

  it("tells an Apply that is off by fill and ink, and in forced colours by the system's grey, keeping the focus ring", () => {
    const off = rule('.font-picker__apply.settings__btn[aria-disabled="true"]');
    expect(off).toMatch(/background:\s*var\(--fill\)/);
    expect(off).toMatch(/[\s;]color:\s*var\(--text-2\)/);
    expect(forced).toMatch(/\[aria-disabled="true"\]\s*\{[^}]*color:\s*GrayText/);
    expect(forced).toMatch(/\[aria-disabled="true"\]:not\(:focus-visible\)\s*\{[^}]*outline-color:\s*GrayText/);
  });

  it("lets a scroll or a focus on its page use the whole height, so the preview stays in view: no change strip to clear there", () => {
    const shell = readFileSync(new URL("../settings/SettingsShell.css", import.meta.url), "utf8");
    expect(shell).toMatch(/\.page__body:has\(\.settings-shell__section > div:not\(\[hidden\]\) \.font-picker\)\s*\{\s*scroll-padding-block-end:\s*0;/);
    // The room under Apply that its focus ring needs when the page scrolls to it.
    expect(rule(".font-picker")).toMatch(/scroll-margin-block-end:\s*var\(--space-2\)/);
  });

  it("sets only system colours in forced colours", () => {
    for (const m of forced.matchAll(/(?:^|[\s;{])(?:color|background(?:-color)?)\s*:\s*([^;}]+)/g)) expect(m[1]).toMatch(/^\s*(CanvasText|Canvas|Highlight|HighlightText|GrayText|LinkText|ButtonText|ButtonFace|transparent)\s*$/);
  });
});

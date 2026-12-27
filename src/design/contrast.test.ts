import { readdirSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { parseTokens } from "./cssTokens";
import { contrast, deltaE, minOnSurfaces, overlay, SURFACES } from "./contrast";

const THEMES = ["dark", "light"] as const;
const SURFACE_NAMES = ["--bg-work", "--bg-frame"] as const;
// Read from disk: Vitest hands CSS imports (even ?raw) to tests as empty strings.
const read = (f: string) => readFileSync(new URL(`../styles/${f}`, import.meta.url), "utf8");
const tokensCss = read("tokens.css");
const accentsCss = read("accents.css");
const tokens = parseTokens(tokensCss, ":root");
const appAccent = parseTokens(accentsCss, ":root");

// `color-mix(in oklch, X n%, transparent)` only gives X an alpha; the browser then lays it over what is under it in sRGB.
describe("a wash laid over a surface", () => {
  it("is mixed channel by channel in sRGB, as the browser does it", () => {
    // By hand: 36 + (229 - 36) * 0.08 = 51.44, so 0x33 on each channel.
    expect(overlay("#e5e5e5", "#242424", 0.08)).toBe("#333333");
    expect(overlay("#ff0000", "#0000ff", 0.5)).toBe("#800080");
  });
});

describe("text on surfaces", () => {
  for (const theme of THEMES)
    for (const t of ["--text-1", "--text-2", "--text-3"])
      it(`${t} is at least 4.5:1 on every surface (${theme})`, () => {
        expect(minOnSurfaces(tokens[t]![theme], tokens, theme)).toBeGreaterThanOrEqual(4.5);
      });
});

// An error or a warning is also written as words ("Couldn't save", a refusal line), on either shade.
describe("error and caution as text", () => {
  for (const theme of THEMES)
    for (const t of ["--error", "--caution"])
      it(`${t} is at least 4.5:1 on both shades (${theme})`, () => {
        expect(minOnSurfaces(tokens[t]![theme], tokens, theme)).toBeGreaterThanOrEqual(4.5);
      });
});

describe("code colours", () => {
  const codeTokens = Object.keys(tokens).filter((n) => n.startsWith("--code-token-"));
  it("every_code_token_is_at_least_4_5_to_1_on_every_surface", () => {
    expect(codeTokens).toHaveLength(12);
    for (const theme of THEMES)
      for (const n of codeTokens) expect(minOnSurfaces(tokens[n]![theme], tokens, theme), `${n} (${theme})`).toBeGreaterThanOrEqual(4.5);
  });
  it("the_four_main_code_hues_differ", () => {
    for (const theme of THEMES) {
      const names = ["--code-token-keyword", "--code-token-string", "--code-token-constant", "--code-token-function"];
      for (let i = 0; i < names.length; i++)
        for (let j = i + 1; j < names.length; j++)
          expect(deltaE(tokens[names[i]!]![theme], tokens[names[j]!]![theme]), `${names[i]} and ${names[j]} (${theme})`).toBeGreaterThanOrEqual(15);
    }
  });
});

describe("conflict tints in the editor", () => {
  const css = readFileSync(new URL("../features/editor/Editor.css", import.meta.url), "utf8");
  // The tints are drawn translucent over the paper, so the selection layer behind the line still shows through.
  const alphaOf = (kind: string) => {
    const m = new RegExp(`editor__conflict--${kind}\\s*\\{[^}]*color-mix\\(in oklch, var\\(--code-conflict-\\w+\\) (\\d+)%, transparent\\)`).exec(css);
    return m ? Number(m[1]) / 100 : undefined;
  };
  const tints = [
    ["--code-conflict-mine", "mine"],
    ["--code-conflict-disk", "disk"],
    ["--code-conflict-mark", "mark"],
  ] as const;
  it("defines the three tints", () => {
    for (const [name] of tints) expect(tokens[name], name).toBeDefined();
  });
  for (const theme of THEMES)
    for (const [name, kind] of tints)
      it(`every code colour is at least 4.5:1 on the ${kind} tint over the paper (${theme})`, () => {
        const a = alphaOf(kind);
        expect(a, `alpha of ${kind} in Editor.css`).toBeDefined();
        const bg = overlay(tokens[name]![theme], tokens["--bg-work"]![theme], a!);
        const code = [...Object.keys(tokens).filter((n) => n.startsWith("--code-token-")), "--code-foreground"];
        for (const n of code) {
          const colour = n === "--code-foreground" ? tokens["--text-1"]![theme] : tokens[n]![theme];
          expect(contrast(colour, bg), `${n} on ${kind} (${theme})`).toBeGreaterThanOrEqual(4.5);
        }
      });
});

// The dark side-pane paper is bright enough that a tint laid on it can push text under 4.5:1 (#617).
describe("tints over the side pane's paper", () => {
  const sheet = (f: string) => readFileSync(new URL(`../features/${f}`, import.meta.url), "utf8");
  const changes = sheet("changes/ChangesPanel.css");
  const editor = sheet("editor/Editor.css");
  /** The share of `--wash-*` the rule ending in `selector` draws over the paper. */
  const alphaOf = (css: string, selector: string, wash: string) => {
    const m = new RegExp(`${selector}\\s*\\{[^}]*color-mix\\(in oklch, var\\(${wash}\\) (\\d+)%, transparent\\)`).exec(css);
    expect(m, `${selector} draws ${wash}`).not.toBeNull();
    return Number(m![1]) / 100;
  };
  const code = Object.keys(tokens).filter((n) => n.startsWith("--code-token-"));
  const paper = (theme: (typeof THEMES)[number]) => tokens["--bg-work"]![theme];
  const rows = [
    ["added", "changes__row\\[data-kind=\"add\"\\]", "--wash-add"],
    ["removed", "changes__row\\[data-kind=\"del\"\\]", "--wash-del"],
  ] as const;
  for (const theme of THEMES)
    for (const [kind, selector, wash] of rows)
      it(`code and line numbers are at least 4.5:1 on an ${kind} row (${theme})`, () => {
        const bg = overlay(tokens[wash]![theme], paper(theme), alphaOf(changes, selector, wash));
        for (const n of [...code, "--text-1", "--text-3"]) expect(contrast(tokens[n]![theme], bg), n).toBeGreaterThanOrEqual(4.5);
      });
  for (const [kind, selector, wash] of rows)
    it(`code and line numbers are at least 4.5:1 on a selected ${kind} row (dark)`, () => {
      // A selected row's line number is drawn in the second text colour.
      expect(changes).toMatch(/\.changes__row\[aria-selected="true"\] \.changes__no\s*\{[^}]*color:\s*var\(--text-2\)/);
      // A selected row's own tint is thinner than the plain row's.
      const tinted = overlay(tokens[wash]!.dark, paper("dark"), alphaOf(changes, `${selector}:where\\(\\[aria-selected="true"\\]\\)`, wash));
      const bg = overlay(tokens["--text-1"]!.dark, tinted, 0.07);
      for (const n of [...code, "--text-1", "--text-2"]) expect(contrast(tokens[n]!.dark, bg), n).toBeGreaterThanOrEqual(4.5);
    });
  for (const theme of THEMES)
    it(`a hunk header is at least 4.5:1 on its fill (${theme})`, () => {
      expect(contrast(tokens["--text-1"]![theme], overlay(tokens["--text-1"]![theme], paper(theme), 0.14))).toBeGreaterThanOrEqual(4.5);
    });
  it("a find match keeps code at 4.5:1 (dark)", () => {
    const bg = overlay(tokens["--wash-find"]!.dark, paper("dark"), alphaOf(editor, "cm-searchMatch", "--wash-find"));
    // The comment and the removed-line colours were under 4.5 on a match before this.
    for (const n of [...code.filter((c) => !/comment|deleted/.test(c)), "--text-1"]) expect(contrast(tokens[n]!.dark, bg), n).toBeGreaterThanOrEqual(4.5);
  });
  // What the tints and their paper were before the two shades. The light paper is the same colour as it was.
  const before = {
    paper: { light: "oklch(97% 0.003 85)", dark: "oklch(18% 0 none)" },
    error: { light: "oklch(56% 0.22 27)", dark: "oklch(67% 0.21 29)" },
    caution: { light: "oklch(52% 0.11 100)", dark: "oklch(90% 0.17 100)" },
  };
  // Under 4.5:1 then and still (#617's limits): the dark current match is held to what it was.
  it("the current find match is no harder to read than before (dark)", () => {
    const bg = overlay(tokens["--wash-find-current"]!.dark, paper("dark"), alphaOf(editor, "cm-searchMatch\\.cm-searchMatch-selected", "--wash-find-current"));
    const old = overlay(before.caution.dark, before.paper.dark, 0.52);
    expect(contrast(tokens["--text-1"]!.dark, bg)).toBeGreaterThanOrEqual(contrast(tokens["--text-1"]!.dark, old));
  });
  for (const [name, selector, share] of [
    ["a find match", "cm-searchMatch", 0.24],
    ["the current find match", "cm-searchMatch\\.cm-searchMatch-selected", 0.52],
  ] as const)
    it(`${name} is no harder to read than before (light)`, () => {
      const wash = share === 0.24 ? "--wash-find" : "--wash-find-current";
      expect(alphaOf(editor, selector, wash)).toBe(share);
      const bg = overlay(tokens[wash]!.light, paper("light"), share);
      const old = overlay(before.caution.light, before.paper.light, share);
      for (const n of [...code, "--text-1"]) expect(contrast(tokens[n]!.light, bg), n).toBeGreaterThanOrEqual(contrast(tokens[n]!.light, old));
    });
  for (const theme of THEMES)
    it(`code on a bracket with no partner is no harder to read than before, or 4.5:1 (${theme})`, () => {
      const bg = overlay(tokens["--wash-del"]![theme], paper(theme), alphaOf(editor, "cm-nonmatchingBracket", "--wash-del"));
      const old = overlay(before.error[theme], before.paper[theme], 0.22);
      for (const n of [...code, "--text-1"])
        expect(contrast(tokens[n]![theme], bg), n).toBeGreaterThanOrEqual(Math.min(4.5, contrast(tokens[n]![theme], old)));
    });
  // The reply box is filled, and an error on that fill is under 4.5:1 on the dark paper, so the sentence has the paper under it.
  for (const theme of THEMES)
    it(`a refused reply's sentence is at least 4.5:1 on what it stands on (${theme})`, () => {
      expect(changes).toMatch(/\.changes__box-error\s*\{[^}]*background:\s*var\(--bg-work\)/);
      expect(contrast(tokens["--error"]![theme], paper(theme))).toBeGreaterThanOrEqual(4.5);
    });
});

// A status word stands on either shade and inside a filled card or bar, which in light is darker than the shade under it.
describe("status words", () => {
  for (const theme of THEMES)
    for (const status of ["--ok", "--error", "--caution"])
      for (const shade of SURFACES) {
        const card = () => overlay(tokens["--text-1"]![theme], tokens[shade]![theme], 0.08);
        it(`${status} is at least 4.5:1 on ${shade} (${theme})`, () => {
          expect(contrast(tokens[status]![theme], tokens[shade]![theme])).toBeGreaterThanOrEqual(4.5);
        });
        // In dark the only red on a filled block is the pull request bar's glyph for a failed check, a mark beside its word, so it
        // needs 3:1; a red sentence in such a block has a surface of its own under it (filledText.test.ts). A red bright enough for
        // 4.5:1 there is a coral, and stays clear of Claude's terracotta only with its hue turned too, which would repaint every
        // red in the dark theme.
        const floor = theme === "dark" && status === "--error" ? 3 : 4.5;
        it(`${status} is at least ${floor}:1 on a filled card over ${shade} (${theme})`, () => {
          expect(contrast(tokens[status]![theme], card())).toBeGreaterThanOrEqual(floor);
        });
        // The pointer adds its wash to a row inside a filled block: the pull request bar's checks, on the brighter shade.
        if (shade === "--bg-work")
          it(`${status} is at least ${floor}:1 on a hovered row of that card (${theme})`, () => {
            expect(contrast(tokens[status]![theme], overlay(tokens["--text-1"]![theme], card(), 0.04))).toBeGreaterThanOrEqual(floor);
          });
      }
});

// The status colours are text, and moved to hold their contrast; a tint that moved with them would take it from the words on it.
describe("status tints", () => {
  const src = new URL("../", import.meta.url);
  const sheets = (readdirSync(src, { recursive: true }) as string[]).filter((f) => f.endsWith(".css"));
  it("no stylesheet mixes a tint from a status colour itself", () => {
    expect(sheets.length).toBeGreaterThan(50);
    const mixing = sheets.filter((f) => /color-mix\([^;]*var\(--(ok|error|caution)\)/.test(readFileSync(new URL(f.replaceAll("\\", "/"), src), "utf8")));
    expect(mixing).toEqual([]);
  });
  it("the plain tints are the hues they were", () => {
    expect(tokens["--wash-ok"]).toEqual({ light: "oklch(55% 0.14 147)", dark: "oklch(76.5% 0.19 147)" });
    expect(tokens["--wash-error"]).toEqual({ light: "oklch(56% 0.22 27)", dark: "oklch(67% 0.21 29)" });
    expect(tokens["--wash-caution"]).toEqual({ light: "oklch(52% 0.11 100)", dark: "oklch(90% 0.17 100)" });
  });
  // On High contrast's true black nothing is lifted far enough to cost text its contrast, so the paper takes the plain tints.
  it("High contrast tints the side pane's paper with the plain tints", () => {
    const appearance = readFileSync(new URL("styles/appearance.css", src), "utf8");
    const block = /:root\[data-contrast="more"\]\s*\{([^}]*)\}/.exec(appearance)![1];
    for (const [paper, plain] of [["add", "ok"], ["del", "error"], ["find", "caution"], ["find-current", "caution"]])
      expect(block, paper).toContain(`--wash-${paper}: var(--wash-${plain});`);
  });
});

describe("paper tints in a PDF", () => {
  // A page is white paper in both themes; the tints are one value, drawn opaque with mix-blend-mode: multiply.
  for (const name of ["--paper-match", "--paper-match-current"])
    it(`black print on ${name} over white paper is at least 7:1`, () => {
      expect(tokens[name], name).toBeDefined();
      const bg = overlay(tokens[name]!.light, "#ffffff", 1);
      expect(contrast("#000000", bg), name).toBeGreaterThanOrEqual(7);
    });
});

const SHELL_COLOURS = ["--tool-powershell", "--tool-cmd", "--tool-gitbash", "--tool-bash", "--tool-zsh", "--tool-wsl"];
const STATUS_AND_BRAND = ["--error", "--ok", "--caution", "--brand-claude", "--brand-claude-mark", "--brand-codex", "--brand-openai", "--brand-cyan", "--brand-deepseek", "--brand-violet", "--brand-generic", ...SHELL_COLOURS];

describe("status and brand colours on surfaces", () => {
  const names = STATUS_AND_BRAND;
  for (const theme of THEMES)
    for (const n of names)
      it(`${n} is at least 3:1 on every surface (${theme})`, () => {
        expect(minOnSurfaces(tokens[n]![theme], tokens, theme)).toBeGreaterThanOrEqual(3);
      });
});

describe("the app accent", () => {
  it("is sand, on :root alone: no preset blocks and no data-accent", () => {
    expect(appAccent["--accent"]).toEqual({ light: "oklch(42% 0.028 70)", dark: "oklch(80% 0.045 75)" });
    expect(appAccent["--accent-ink"]).toEqual({ light: "oklch(100% 0 none)", dark: "oklch(0% 0 none)" });
    expect(accentsCss).not.toContain("data-accent");
  });
  for (const theme of THEMES) {
    it(`is at least 3:1 on every surface (${theme})`, () => {
      expect(minOnSurfaces(appAccent["--accent"]![theme], tokens, theme)).toBeGreaterThanOrEqual(3);
    });
    it(`its ink is at least 4.5:1 on it (${theme})`, () => {
      expect(contrast(appAccent["--accent-ink"]![theme], appAccent["--accent"]![theme])).toBeGreaterThanOrEqual(4.5);
    });
  }
});

describe("distinctness", () => {
  for (const theme of THEMES)
    for (const s of ["--error", "--ok", "--caution"])
      it(`the app accent is ΔE ≥ 15 from ${s} (${theme})`, () => {
        expect(deltaE(appAccent["--accent"]![theme], tokens[s]![theme])).toBeGreaterThanOrEqual(15);
      });
  // The window's own colour (no session in play) must not read as a vendor's: Codex is a neutral grey, OpenAI a pale yellow.
  for (const theme of THEMES)
    for (const b of ["--brand-codex", "--brand-openai", "--brand-claude"])
      it(`the app accent is ΔE ≥ 12 from ${b} (${theme})`, () => {
        expect(deltaE(appAccent["--accent"]![theme], tokens[b]![theme])).toBeGreaterThanOrEqual(12);
      });
});

describe("composited and derived colours (final review)", () => {
  for (const theme of THEMES)
    it(`--ok-dim (the seen check) is at least 3:1 on every surface (${theme})`, () => {
      expect(minOnSurfaces(tokens["--ok-dim"]![theme], tokens, theme)).toBeGreaterThanOrEqual(3);
    });
  const brands = ["--brand-claude", "--brand-codex", "--brand-openai", "--brand-cyan", "--brand-deepseek", "--brand-violet", "--brand-generic", ...SHELL_COLOURS];
  for (const theme of THEMES)
    for (const s of ["--error", "--ok", "--caution"])
      for (const b of brands)
        it(`${s} is ΔE ≥ 15 from ${b} (${theme})`, () => {
          expect(deltaE(tokens[s]![theme], tokens[b]![theme])).toBeGreaterThanOrEqual(15);
        });
});

describe("text on the blocked-row tints", () => {
  for (const theme of THEMES)
    for (const t of ["--text-1", "--text-2"])
      for (const surface of SURFACE_NAMES)
        it(`${t} is at least 4.5:1 on the app accent's needs-you tint (${theme}, ${surface})`, () => {
          const bg = overlay(appAccent["--accent"]![theme], tokens[surface]![theme], 0.12);
          expect(contrast(tokens[t]![theme], bg)).toBeGreaterThanOrEqual(4.5);
        });
  for (const theme of THEMES)
    for (const t of ["--text-1", "--text-2"])
      for (const surface of SURFACE_NAMES)
        it(`${t} is at least 4.5:1 on the error tint (${theme}, ${surface})`, () => {
          const bg = overlay(tokens["--error"]![theme], tokens[surface]![theme], 0.1);
          expect(contrast(tokens[t]![theme], bg)).toBeGreaterThanOrEqual(4.5);
        });
});

describe("OpenAI's light yellow and Antigravity's cyan (agent colours)", () => {
  for (const theme of THEMES)
    for (const [name, other] of [
      ["--brand-openai", "--brand-codex"],
      ["--brand-cyan", "--brand-deepseek"],
    ] as const)
      it(`${name} is ΔE ≥ 15 from ${other} (${theme})`, () => {
        expect(deltaE(tokens[name]![theme], tokens[other]![theme])).toBeGreaterThanOrEqual(15);
      });
  for (const theme of THEMES)
    for (const name of ["--brand-openai", "--brand-cyan"])
      for (const t of ["--text-1", "--text-2"])
        for (const surface of SURFACE_NAMES)
          it(`${t} is at least 4.5:1 on the ${name} blocked-row tint (${theme}, ${surface})`, () => {
            const bg = overlay(tokens[name]![theme], tokens[surface]![theme], 0.12);
            expect(contrast(tokens[t]![theme], bg)).toBeGreaterThanOrEqual(4.5);
          });
  for (const theme of THEMES)
    for (const name of ["--brand-openai", "--brand-cyan"])
      it(`the mark on a ${name} badge (the needs-you ink) is at least 3:1 (${theme})`, () => {
        const ink = theme === "dark" ? "oklch(0% 0 none)" : "oklch(100% 0 none)";
        expect(contrast(ink, tokens[name]![theme])).toBeGreaterThanOrEqual(3);
      });
});

describe("text on hover and selected rows (batch 1 deferred minor)", () => {
  for (const theme of THEMES)
    for (const [state, alpha] of [["hover", 0.04], ["selected", 0.07]] as const)
      for (const t of ["--text-2", "--text-3"])
        for (const surface of SURFACE_NAMES)
          it(`${t} is at least 4.5:1 on ${surface} under ${state} (${theme})`, () => {
            const bg = overlay(tokens["--text-1"]![theme], tokens[surface]![theme], alpha);
            expect(contrast(tokens[t]![theme], bg)).toBeGreaterThanOrEqual(4.5);
          });
});

describe("high contrast", () => {
  const appearanceCss = read("appearance.css").replace(/\/\*[\s\S]*?\*\//g, "");
  const hc = { ...tokens, ...parseTokens(appearanceCss, ':root[data-contrast="more"]') };
  // The overlays mix --text-1 into transparent, so their strength is the percentage in the block.
  const block = /:root\[data-contrast="more"\]\s*\{([^}]*)\}/.exec(appearanceCss)?.[1] ?? "";
  const alpha = (name: string) => {
    const m = new RegExp(`${name}:\\s*color-mix\\(in oklch, var\\(--text-1\\) (\\d+)%, transparent\\)`).exec(block);
    return m ? Number(m[1]) / 100 : undefined;
  };
  const OVERLAYS = ["--hairline", "--fill", "--fill-strong", "--hover", "--selected"];
  const TEXT = ["--text-1", "--text-2", "--text-3"];

  // High contrast draws other surfaces (true black, pure white), so what must hold on a surface must hold on these too.
  it("has surfaces of its own", () => {
    for (const theme of THEMES) for (const s of SURFACE_NAMES) expect(hc[s]![theme], `${s} (${theme})`).not.toBe(tokens[s]![theme]);
  });
  it("every code token is at least 4.5:1 on every high contrast surface", () => {
    const codeTokens = Object.keys(hc).filter((n) => n.startsWith("--code-token-"));
    expect(codeTokens).toHaveLength(12);
    for (const theme of THEMES) for (const n of codeTokens) expect(minOnSurfaces(hc[n]![theme], hc, theme), `${n} (${theme})`).toBeGreaterThanOrEqual(4.5);
  });
  it("every status and brand colour is at least 3:1 on every high contrast surface", () => {
    for (const theme of THEMES) for (const n of STATUS_AND_BRAND) expect(minOnSurfaces(hc[n]![theme], hc, theme), `${n} (${theme})`).toBeGreaterThanOrEqual(3);
  });
  it("the app accent is at least 3:1 on every high contrast surface", () => {
    for (const theme of THEMES) expect(minOnSurfaces(appAccent["--accent"]![theme], hc, theme), theme).toBeGreaterThanOrEqual(3);
  });

  for (const theme of THEMES)
    for (const t of TEXT)
      it(`high contrast text reaches 7:1: ${t} on every surface (${theme})`, () => {
        expect(minOnSurfaces(hc[t]![theme], hc, theme)).toBeGreaterThanOrEqual(7);
      });
  for (const name of OVERLAYS)
    it(`${name} is at least 20% in high contrast`, () => {
      expect(alpha(name)).toBeGreaterThanOrEqual(0.2);
    });
  for (const theme of THEMES)
    for (const surface of SURFACE_NAMES)
      it(`the hairline divider is at least 3:1 on ${surface} in high contrast (${theme})`, () => {
        const line = overlay(hc["--text-1"]![theme], hc[surface]![theme], alpha("--hairline")!);
        expect(contrast(line, hc[surface]![theme])).toBeGreaterThanOrEqual(3);
      });
  for (const theme of THEMES)
    for (const state of ["--hover", "--selected", "--fill"])
      for (const t of TEXT)
        it(`${t} stays at least 7:1 under ${state} in high contrast (${theme})`, () => {
          const bg = overlay(hc["--text-1"]![theme], hc["--bg-frame"]![theme], alpha(state)!);
          expect(contrast(hc[t]![theme], bg)).toBeGreaterThanOrEqual(7);
        });
});

// The places the app writes text on a filled row or box, where washes stack or a rule picks the text's colour for what it
// stands on (#655). contrast.test.ts holds every text tier on the plain washes. Each place reads its colours from the sheet
// that draws it, so a change there is measured here.
import { readdirSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { AGENT_IDS } from "../components/AgentMark/agents";
import { TOOL_IDS } from "../components/AgentMark/tools";
import { contrast, mixed, overlay } from "./contrast";
import { parseTokens } from "./cssTokens";

const THEMES = ["dark", "light"] as const;
type Theme = (typeof THEMES)[number];

const read = (f: string) => readFileSync(new URL(`../${f}`, import.meta.url), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

/** A sheet without its forced-colors blocks, where the system picks the colours. */
function themed(f: string): string {
  let css = read(f);
  for (;;) {
    const start = css.indexOf("@media (forced-colors: active)");
    if (start < 0) return css;
    let depth = 0;
    let end = css.indexOf("{", start);
    for (; end < css.length; end++) {
      if (css[end] === "{") depth++;
      else if (css[end] === "}" && --depth === 0) break;
    }
    css = css.slice(0, start) + css.slice(end + 1);
  }
}

/** A selector list's parts: a comma inside parentheses is not a break. */
const parts = (list: string) => list.split(/,(?![^()]*\))/).map((s) => s.trim().replace(/\s+/g, " "));

/** What the rules for these selectors declare, the later selector winning, as the cascade has it for these sheets. */
function rules(file: string, ...selectors: string[]): Record<string, string> {
  const css = themed(file);
  const out: Record<string, string> = {};
  for (const selector of selectors) {
    let found = false;
    for (const m of css.matchAll(/([^{}@;]+)\{([^{}]*)\}/g)) {
      if (!parts(m[1]!.trim()).includes(selector)) continue;
      found = true;
      for (const decl of m[2]!.split(";")) {
        const i = decl.indexOf(":");
        if (i > 0) out[decl.slice(0, i).trim()] = decl.slice(i + 1).trim();
      }
    }
    // A selector that no rule has is not an error: the first selector of a list must be there, the later ones refine it.
    if (!found && selector === selectors[0]) throw new Error(`${file} has no rule for ${selector}`);
  }
  return out;
}

const tokens = parseTokens(read("styles/tokens.css"), ":root");
const accents = parseTokens(read("styles/accents.css"), ":root");
const washes = rules("styles/tokens.css", ":root");

/** A theme with or without more contrast, whose block on the root overrides tokens (appearance.css). */
type Look = { theme: Theme; tokens: typeof tokens; washes: Record<string, string> };
const moreBlock = rules("styles/appearance.css", ':root[data-contrast="more"]');
// What the block sets through var() or color-mix() is not among its parsed tokens, so the plain value must not answer for it.
const moreTokens = {
  ...Object.fromEntries(Object.entries(tokens).filter(([name]) => !(name in moreBlock))),
  ...parseTokens(read("styles/appearance.css"), ':root[data-contrast="more"]'),
};
const LOOKS = THEMES.flatMap((theme) => [
  { name: theme, theme, tokens, washes },
  { name: `${theme}, more contrast`, theme, tokens: moreTokens, washes: { ...washes, ...moreBlock } },
]);

type Env = Record<string, string>;
type Paint = { color: string; alpha: number };

/** The colour a CSS value paints in one look, for the forms these sheets use. */
function paint(value: string, env: Env, look: Look): Paint {
  const v = value.replace(/^inset 0 0 0 100vmax /, "");
  const gradient = /^linear-gradient\((var\(--[\w-]+\)), \1\)$/.exec(v);
  if (gradient) return paint(gradient[1]!, env, look);
  const ref = /^var\((--[\w-]+)(?:,\s*(.+))?\)$/.exec(v);
  if (ref) {
    const [, name, fallback] = ref;
    if (env[name!]) return paint(env[name!]!, env, look);
    const token = look.tokens[name!] ?? accents[name!];
    if (token) return { color: token[look.theme], alpha: 1 };
    if (look.washes[name!]) return paint(look.washes[name!]!, env, look);
    if (fallback) return paint(fallback, env, look);
    throw new Error(`nothing sets ${name}`);
  }
  const mix = /^color-mix\(in (oklch|srgb), (var\(.+?\)) (\d+%|var\(--[\w-]+\)), (transparent|var\(.+\))\)$/.exec(v);
  if (mix) {
    const [, space, a, share, b] = mix;
    const first = paint(a!, env, look).color;
    // A share may be a token of its own (the faint end of a waiting row's pulse).
    const s = Number((look.washes[share!.slice(4, -1)] ?? share!).replace("%", "")) / 100;
    if (b === "transparent") return { color: first, alpha: s };
    // The second colour may be a wash itself: the browser mixes premultiplied, so its alpha weighs it.
    const second = paint(b!, env, look);
    // In sRGB over an opaque colour, the mix is channel for channel what laying the first at that share over it paints.
    if (space === "srgb" && second.alpha === 1) return { color: overlay(first, second.color, s), alpha: 1 };
    if (space === "srgb") throw new Error(`cannot read ${value}`);
    const alpha = s + (1 - s) * second.alpha;
    return { color: mixed(first, second.color, s / alpha), alpha };
  }
  if (v === "inherit" && env.inherit) return paint(env.inherit, env, look);
  throw new Error(`cannot read ${value}`);
}

/** A token by name, or what a sheet's rules declare. */
type Ref = string | { file: string; at: string[]; prop?: string };
const sheet = (file: string) => (...at: string[]): Ref => ({ file, at });
const shadow = (ref: Ref): Ref => ({ ...(ref as Exclude<Ref, string>), prop: "box-shadow" });

/** The value a reference stands for; nothing when the rules declare no such property. */
function declared(ref: Ref, kind: "text" | "layer"): string | undefined {
  if (typeof ref === "string") return `var(${ref})`;
  const d = rules(ref.file, ...ref.at);
  if (ref.prop) return d[ref.prop];
  return kind === "text" ? d.color : (d["background-color"] ?? d["background-image"] ?? d.background);
}

type Place = {
  name: string;
  /** Bottom first: the surface, then every wash or fill over it. */
  under: Ref[];
  text: Record<string, Ref>;
  /** Custom properties the element carries here: those of the rules named, then those given. */
  from?: Ref[];
  env?: Env;
};

function env(place: Place): Env {
  const out: Env = {};
  for (const ref of place.from ?? []) {
    const r = ref as Exclude<Ref, string>;
    for (const [name, value] of Object.entries(rules(r.file, ...r.at))) if (name.startsWith("--")) out[name] = value;
  }
  return { ...out, ...place.env };
}

function background(place: Place, look: Look): string {
  let bg = "";
  for (const layer of place.under) {
    const value = declared(layer, "layer");
    if (value === undefined || value === "none" || value === "transparent") continue;
    const p = paint(value, env(place), look);
    bg = p.alpha === 1 ? p.color : overlay(p.color, bg, p.alpha);
  }
  return bg;
}

const places: Place[] = [];
const place = (p: Place) => places.push(p);

// ---------------------------------------------------------------- Changes
const changes = sheet("features/changes/ChangesPanel.css");
const code = Object.fromEntries(Object.keys(tokens).filter((n) => n.startsWith("--code-token-")).map((n) => [n, n]));
const atRest = { "at rest": [], "under the pointer": ["--hover"], selected: ["--selected"] } as Record<string, Ref[]>;

for (const [state, wash] of Object.entries(atRest))
  place({
    name: `a file's title row, ${state}`,
    under: ["--bg-work", changes(".changes__file-head"), ...wash],
    text: {
      folder: changes(".changes__dir"),
      "added name": changes('.changes__file-head[data-status="added"] .changes__name'),
      "deleted name": changes('.changes__file-head[data-status="deleted"] .changes__name'),
      "renamed name": changes('.changes__file-head[data-status="renamed"] .changes__name'),
      "added count": changes(".changes__added"),
      "removed count": changes(".changes__removed"),
    },
  });

for (const [state, wash] of Object.entries(atRest))
  place({ name: `a hunk header, ${state}`, under: ["--bg-work", changes('.changes__row[data-kind="hunk"]'), ...wash], text: { header: changes('.changes__row[data-kind="hunk"]') } });

for (const kind of ["add", "del"]) {
  const rest = changes(`.changes__row[data-kind="${kind}"]`);
  for (const [state, wash] of [["at rest", []], ["under the pointer", ["--hover"]]] as const)
    place({ name: `a diff's ${kind} row, ${state}`, under: ["--bg-work", rest, ...wash], text: { ...code, code: "--text-1", "line number": changes(".changes__no") } });
  place({
    name: `a diff's ${kind} row, selected`,
    under: ["--bg-work", changes(`.changes__row[data-kind="${kind}"]`, `.changes__row[data-kind="${kind}"]:where([aria-selected="true"])`), "--selected"],
    text: { ...code, code: "--text-1", "line number": changes('.changes__row[aria-selected="true"] .changes__no') },
  });
}
place({ name: "a diff's unchanged row, selected", under: ["--bg-work", "--selected"], text: { ...code, code: "--text-1" } });

for (const [state, wash] of Object.entries(atRest)) {
  place({
    name: `a draft comment, ${state}`,
    under: ["--bg-work", changes(".changes__comment"), ...wash],
    text: { comment: changes(".changes__comment"), "moved note": changes(".changes__comment-changed") },
  });
  // What the preview's Markdown draws straight on the tint; its code blocks and inline code have paper of their own.
  const onTint = ["function", "keyword", "string", "string-expression", "constant", "parameter", "link"].map((n) => [n, `--code-token-${n}`]);
  place({
    name: `a GitHub comment, ${state}`,
    under: ["--bg-work", changes(".changes__thread"), ...wash],
    from: [state === "selected" ? changes(".changes__thread", '.changes__thread:where([aria-selected="true"])') : changes(".changes__thread")],
    text: { ...Object.fromEntries(onTint), body: "--text-1", meta: changes('.changes__thread-comment [data-part="meta"]'), quote: changes(".changes__thread-quote") },
  });
}
place({ name: "the comment box", under: ["--bg-work", changes(".changes__box")], text: { hint: changes(".changes__box-hint") } });
place({
  name: "a Send bar button that is off",
  under: ["--bg-work", changes(".changes__send"), changes(".changes__send-button", '.changes__send-button[aria-disabled="true"]')],
  text: { label: changes(".changes__send-button", '.changes__send-button[aria-disabled="true"]') },
});
const pull = sheet("features/changes/PullBar.css");
place({
  name: "a pull request bar button that is off",
  under: ["--bg-work", pull(".pull-bar"), pull(".pull-bar__button", '.pull-bar__button[aria-disabled="true"]')],
  text: { label: pull(".pull-bar__button", '.pull-bar__button[aria-disabled="true"]') },
});

// ---------------------------------------------------------------- Files and Browser
const tree = sheet("features/files/FileTree.css");
const selectedRow = {
  selected: ["--selected"],
  "selected under the pointer": ["--hover", "--selected"],
  "selected and pressed": ["--fill", "--selected"],
} as Record<string, Ref[]>;
for (const [state, wash] of Object.entries(selectedRow))
  place({
    name: `a Files row, ${state}`,
    under: ["--bg-work", ...wash],
    text: {
      "ignored name": tree('.file-tree__row[data-ignored="true"] .file-tree__name', '.file-tree__row[aria-selected="true"][data-ignored="true"] .file-tree__name'),
      "search count": tree(".search-results__count", ':where(.file-tree__row[aria-selected="true"]) .search-results__count'),
      "search line number": tree(".search-results__no", ':where(.file-tree__row[aria-selected="true"]) .search-results__no'),
      "search text": tree(".search-results__text"),
    },
  });
place({
  name: "the Files filter",
  under: ["--bg-work", tree(".file-tree-filter")],
  text: { placeholder: tree(".file-tree-filter::placeholder"), mark: tree(".file-tree-filter__mark") },
});
const browser = sheet("features/browser/BrowserTab.css");
place({ name: "the Browser's address bar", under: ["--bg-work", browser(".url-bar__box")], text: { placeholder: browser(".url-bar__box::placeholder") } });

// ---------------------------------------------------------------- Sidebar
const row = sheet("features/sidebar/SessionRow.css");
const agentColours = read("components/AgentMark/agent-colors.css");
/** What can tint a blocked row: the accent outside a session, an error, and each agent's and shell's signal. */
const signals: Record<string, Env> = { "the accent": {}, "an error": { "--agent-signal": "var(--error)" } };
for (const id of [...AGENT_IDS, ...TOOL_IDS])
  signals[id] = { "--agent-signal": new RegExp(String.raw`\[data-agent="${id}"\][^{]*\{[^}]*--agent-signal:\s*(var\(--[\w-]+\))`).exec(agentColours)![1]! };

const rowStates = { "at rest": [], "under the pointer": ["--hover"], selected: ["--selected"], "selected under the pointer": ["--hover", "--selected"] } as Record<string, Ref[]>;
const rowText = {
  project: row(".session-row__project"),
  branch: row(".session-row__branch-head"),
  "branch end": row(".session-row__branch-tail"),
  time: row(".session-row__time"),
  details: row(".session-row__details"),
  separator: row(".session-row__sep"),
  age: row(".session-row__age"),
  usage: row(".session-row__usage"),
};
for (const [state, wash] of Object.entries(rowStates)) {
  const selected = state.startsWith("selected");
  place({
    name: `a sidebar row, ${state}`,
    under: ["--bg-frame", ...wash],
    from: [row(".session-row", ...(selected ? ['.session-row[aria-selected="true"]'] : []))],
    text: rowText,
  });
  place({
    name: `an ended sidebar row, ${state}`,
    under: ["--bg-frame", ...wash],
    from: [row(".session-row", ...(selected ? ['.session-row[aria-selected="true"]'] : []))],
    text: { "whole row": row(".session-row[data-ended]") },
  });
  const end = (prop: string): Ref => ({ file: "features/sidebar/SessionRow.css", at: [".session-row"], prop });
  for (const [signal, set] of Object.entries(signals))
    // A calling row pulses (#801) between the blocked tint and a fainter one: the steady fill and both ends are measured.
    for (const [at, fill] of [
      ["", row(".session-row[data-blocked]")],
      [" at the faint end of its pulse", end("--pulse-low")],
      [" at the top of its pulse", end("--pulse-high")],
    ] as const) {
      // In the sheet's order: the blocked rule comes after the selected one.
      const from = (rule: string) => [row(".session-row", ...(selected ? ['.session-row[aria-selected="true"]'] : []), rule)];
      place({
        name: `a blocked sidebar row tinted by ${signal}, ${state}${at}`,
        under: ["--bg-frame", fill, ...wash],
        from: from(".session-row[data-blocked]"),
        env: set,
        text: { ...rowText, reason: row(".session-row[data-blocked] .session-row__phrase") },
      });
      // A Done nobody has seen takes the same fill, and its words keep their colour.
      place({
        name: `an unread Done row tinted by ${signal}, ${state}${at}`,
        under: ["--bg-frame", fill, ...wash],
        from: from(".session-row[data-calls]"),
        env: set,
        text: { ...rowText, phrase: row(".session-row__phrase"), model: row(".session-row__model") },
      });
    }
}

// An unread Done's check now lies on its row's tint (#801), a glyph beside its word: 3:1 on every signal and fill of a row at
// rest. Under the pointer or selected, the tint takes some vendors' colours below it (claude in light: 2.99 and 2.84), where an
// error row's glyph already is; the check's colour is #809's.
describe("an unread Done's check on its tinted row", () => {
  for (const look of LOOKS)
    it(`is at least 3:1 at rest (${look.name})`, () => {
      const low: string[] = [];
      for (const p of places.filter((p) => p.name.startsWith("an unread Done row") && p.name.includes(", at rest"))) {
        const check = paint("var(--agent-signal, var(--ok))", env(p), look).color;
        const ratio = contrast(check, background(p, look));
        if (ratio < 3) low.push(`${p.name}: ${ratio.toFixed(2)}`);
      }
      expect(low).toEqual([]);
    });
});

// ---------------------------------------------------------------- History, Settings, dialogs
const history = sheet("features/history/History.css");
for (const [state, wash, inherit] of [["under the pointer", "--hover", "var(--text-2)"], ["selected", "--selected", "var(--text-1)"]] as const)
  place({
    name: `a match in a History row ${state}`,
    under: ["--bg-frame", wash, history(".history__snippet mark")],
    env: { inherit },
    text: { match: history(".history__snippet mark") },
  });

const settings = sheet("features/settings/Settings.css");
const company = sheet("features/companies/CompanySection.css");
const offButton = [".settings__btn", ".settings__btn:disabled"];
for (const [where, card] of [["on the page", []], ["inside a field", [settings(".field")]]] as const) {
  place({ name: `a Settings button that is off, ${where}`, under: ["--bg-frame", ...card, settings(...offButton)], text: { label: settings(...offButton) } });
  // The pointer's and the press's wash replaces the button's own.
  place({ name: `a Settings button that is off and hovered, ${where}`, under: ["--bg-frame", ...card, "--selected"], text: { label: settings(...offButton) } });
}
// CompanySection.css loads after Settings.css, so its busy rule wins over the primary button's too.
place({
  name: "a company button that is off",
  under: ["--bg-frame", settings(".field"), company('.settings__btn[aria-disabled="true"]')],
  text: { label: company('.settings__btn[aria-disabled="true"]') },
});
place({
  name: "a Settings control that is off",
  under: ["--bg-frame", settings(".field"), settings(".field__control", ".field__control:disabled")],
  text: { value: settings(".field__control", ".field__control:disabled") },
});

const onboarding = sheet("features/onboarding/Onboarding.css");
place({
  name: "a consent card's error",
  under: ["--bg-frame", onboarding(".consent"), onboarding(".consent__error")],
  text: { sentence: onboarding(".consent__error") },
});
const own = sheet("features/agents/OwnAgentsSection.css");
place({
  name: "an agent of your own",
  under: ["--bg-frame", own(".own-agents"), own(".own-agents__item")],
  text: { command: own(".own-agents__command"), problem: own(".own-agents__problem") },
});
// A field inside a filled box stacks two fills, and a placeholder with no rule of its own has a grey nothing here measures.
const invalid = own(".own-agents__input", '.own-agents__input[aria-invalid="true"]');
// Refused or not, the placeholder stays quieter than a typed value: in the primary text it reads as one.
for (const [state, box] of [
  ["", own(".own-agents__input")],
  [" that is refused", invalid],
] as const)
  place({ name: `an empty field of your own agent${state}`, under: ["--bg-frame", own(".own-agents"), box], text: { placeholder: own(".own-agents__input::placeholder") } });
const fieldOn = own(".own-agents__input");
const fieldOff = own(".own-agents__input", ".own-agents__input:disabled");
place({ name: "a field of your own agent that is off", under: ["--bg-frame", own(".own-agents"), fieldOff], text: { value: fieldOff } });
place({
  name: "an unset Settings field",
  under: ["--bg-frame", settings(".field"), settings(".field__control")],
  text: { dash: settings(".field__control::placeholder") },
});
const pdf = sheet("features/preview/pdf/PdfView.css");
place({ name: "the PDF's find field", under: ["--bg-work", pdf(".pdf__findfield")], text: { placeholder: pdf(".pdf__findfield::placeholder") } });
const approve = sheet("features/approval/ApproveCard.css");
place({
  name: "a risky approve card",
  under: ["--bg-frame", approve('.approve-card[data-risk="risky"]'), shadow(approve(".approve-card"))],
  text: { folder: approve(".approve-card__cwd", '.approve-card[data-risk="risky"] .approve-card__cwd') },
});
const diff = sheet("components/DiffView/DiffView.css");
// The consent card is drawn on the work shade in the first-run steps and on the darker one in Settings. Other diffs sit in a
// filled box on the darker one.
const diffBoxes: [string, Ref[]][] = [
  ...["--bg-work", "--bg-frame"].map((surface): [string, Ref[]] => [
    `the consent card over ${surface}`,
    [surface, onboarding(".consent"), diff(".diff__lines"), onboarding(".consent .diff__lines")],
  ]),
  ["a filled box", ["--bg-frame", "--fill", diff(".diff__lines")]],
];
for (const [where, lines] of diffBoxes) {
  place({
    name: `an unchanged line of a diff inside ${where}`,
    under: lines,
    text: { "line number": diff(".diff__no"), code: "--text-1", note: diff('.diff__line[data-kind="meta"]') },
  });
  for (const kind of ["add", "del"])
    place({
      name: `a changed line (${kind}) of a diff inside ${where}`,
      under: [...lines, diff(`.diff__line[data-kind="${kind}"]`)],
      text: { "line number": diff(".diff__no", '.diff__line:where([data-kind="add"], [data-kind="del"]) .diff__no'), code: "--text-1" },
    });
}

describe("text on filled rows and boxes", () => {
  for (const look of LOOKS)
    for (const p of places)
      it(`${p.name} (${look.name})`, () => {
        const bg = background(p, look);
        const low = Object.entries(p.text)
          .map(([what, ref]) => [what, contrast(paint(declared(ref, "text")!, env(p), look).color, bg)] as const)
          .filter(([, ratio]) => ratio < 4.5)
          .map(([what, ratio]) => `${what} ${ratio.toFixed(2)} on ${bg}`);
        expect(low, low.join("; ")).toEqual([]);
      });
});

// The rule tokens.css states: which text tiers each plain wash takes, on either shade.
describe("every text tier on the washes it may stand on", () => {
  const takes = { "--fill": ["--text-1", "--text-2", "--text-3"], "--fill-strong": ["--text-1", "--text-2"] };
  for (const look of LOOKS)
    for (const surface of ["--bg-work", "--bg-frame"])
      for (const [wash, tiers] of Object.entries(takes))
        it(`${tiers.join(", ")} on ${wash} over ${surface} (${look.name})`, () => {
          const bg = background({ name: "", under: [surface, wash], text: {} }, look);
          for (const t of tiers) expect(contrast(look.tokens[t]![look.theme], bg), t).toBeGreaterThanOrEqual(4.5);
        });
});

// The places above cover text a rule inherits or that stacks; this catches any one rule that pairs a wash with a tier itself.
describe("no rule writes a tier on a wash that cannot take it", () => {
  const src = new URL("../", import.meta.url);
  const sheets = (readdirSync(src, { recursive: true }) as string[]).map((f) => f.replaceAll("\\", "/")).filter((f) => f.endsWith(".css"));
  const pairs = sheets.flatMap((file) =>
    [...themed(file).matchAll(/([^{}@;]+)\{([^{}]*)\}/g)].flatMap((m) => {
      const wash = /(?:^|;)\s*background(?:-color)?:\s*var\((--(?:fill|fill-strong|hover|selected))[,)]/.exec(m[2]!)?.[1];
      const tier = /(?:^|;)\s*color:\s*var\((--text-[123])\)/.exec(m[2]!)?.[1];
      return wash && tier ? [{ where: `${file} ${m[1]!.trim().replace(/\s+/g, " ")}`, wash, tier }] : [];
    }),
  );
  it("finds the rules it is meant to check", () => expect(pairs.length).toBeGreaterThan(50));
  for (const look of LOOKS)
    for (const surface of ["--bg-work", "--bg-frame"])
      it(`over ${surface} (${look.name})`, () => {
        const low = pairs.flatMap(({ where, wash, tier }) => {
          const ratio = contrast(look.tokens[tier]![look.theme], background({ name: "", under: [surface, wash], text: {} }, look));
          return ratio < 4.5 ? [`${where}: ${tier} on ${wash} ${ratio.toFixed(2)}`] : [];
        });
        expect(low, low.join("; ")).toEqual([]);
      });
});

// The fill is all that tells the two apart: an emptied field that is off has no text to dim.
describe("a field that is off does not look like one that is on", () => {
  const box = { name: "", under: ["--bg-frame", own(".own-agents")], text: {} };
  const more = rules("styles/appearance.css", ':root[data-contrast="more"]');
  const shades: [string, Env][] = [
    ["as shipped", {}],
    ["in high contrast", { "--fill": more["--fill"]!, "--fill-strong": more["--fill-strong"]!, "--hover": more["--hover"]! }],
  ];
  for (const theme of THEMES)
    for (const [when, set] of shades)
      it(`${when} (${theme})`, () => {
        const [on, off] = [fieldOn, fieldOff].map((field) => background({ ...box, under: [...box.under, field], env: set }, { theme, tokens, washes }));
        expect(off).not.toBe(on);
      });
});

describe("a wash is not laid where the text cannot take it", () => {
  const selectors = (f: string) => [...read(f).matchAll(/([^{}@;]+)\{/g)].flatMap((m) => parts(m[1]!.trim()));
  it("the pointer adds none to a selected change, whose code would fall under 4.5:1 in dark", () => {
    const all = selectors("features/changes/ChangesPanel.css");
    expect(all).toContain('.changes__item:where(:not([aria-selected="true"])):hover');
    expect(all.filter((s) => s === ".changes__item:hover")).toHaveLength(1); // the forced-colors reset
  });
  it("a press never fills a tray line that is off", () => {
    expect(selectors("features/tray/Tray.css")).toContain('.tray-menu__item:active:where(:not([aria-disabled="true"]))');
  });
  it("a primary onboarding button that is off keeps its fill under the pointer", () => {
    expect(selectors("features/onboarding/Onboarding.css")).toContain(".onboarding__primary:hover:where(:not(:disabled))");
  });
});

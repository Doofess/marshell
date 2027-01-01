import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { COMMANDS, MOVED_COMMANDS } from "../../lib/keymap";
import { PALETTE_SESSIONS } from "./fixtures";
import { terminalLabel } from "../sidebar/labels";
import { Palette, keepActiveInView, pressInPalette, type QuickFiles } from "./Palette";

const html = (query = "", os: "windows" | "mac" | "linux" = "windows", activeIndex = 0) => renderToStaticMarkup(<Palette view={{ query, activeIndex }} os={os} />);
const withSessions = (query = "", os: "windows" | "mac" | "linux" = "windows", activeIndex = 0) =>
  renderToStaticMarkup(<Palette view={{ query, activeIndex }} sessions={PALETTE_SESSIONS} os={os} />);
const mutedSessions = PALETTE_SESSIONS.map((s) => ({ ...s, muted: true }));
const count = (s: string, re: RegExp) => (s.match(re) ?? []).length;
const options = (h: string) => count(h, /role="option"/g);

describe("Palette: empty", () => {
  const h = html();
  it("is a modal dialog with a combobox over a listbox", () => {
    expect(h).toContain('role="dialog"');
    expect(h).toContain('aria-modal="true"');
    expect(h).toContain('role="combobox"');
    expect(h).toContain('role="listbox"');
  });
  it("lists every command, grouped, in the keymap's order", () => {
    for (const c of COMMANDS) expect(h, c.id).toContain(c.label.replace(/'/g, "&#x27;"));
    for (const g of ["Terminals", "In the terminal", "Window", "App"]) expect(h).toContain(g);
  });
  it("shows each command's shortcut, rebindable, per OS", () => {
    expect(h).toContain("Ctrl+Shift+T");
    expect(html("", "mac")).toContain("⌘T");
    expect(h).toContain("Rebind in Settings");
  });
  it("gives every option an id and points the input at the active one", () => {
    expect(h).toMatch(/aria-activedescendant="[^"]*-opt-0"/);
    expect(options(h)).toBe(COMMANDS.length);
  });
  it("shows commands that have no shortcut without a gap or a dash", () => {
    expect(h).toContain("Open Instructions");
  });
  it("says so when a search finds nothing", () => {
    expect(html("qqqzzz")).toContain("No command matches");
  });
});

describe("Palette: recent, moved and second list", () => {
  const MOVED = MOVED_COMMANDS;
  const lean = (query = "", activeIndex = 0, recent: string[] = ["find"]) =>
    renderToStaticMarkup(<Palette view={{ query, activeIndex }} sessions={PALETTE_SESSIONS.slice(0, 1)} recent={recent} moved={MOVED} />);
  const labelOfActive = (h: string) => /data-active="true"[^>]*>(?:<span class="palette__mark"[^>]*>.*?<\/span>)?<span class="palette__label"[^>]*>(.*?)<\/span>/.exec(h)?.[1] ?? "";
  const text = (s: string) => s.replace(/<[^>]*>/g, "");

  it("an_empty_box_starts_with_recent_then_sessions_then_the_groups", () => {
    const h = lean();
    const at = (t: string) => h.indexOf(`>${t}</span>`);
    expect(at("Recent")).toBeGreaterThan(-1);
    expect(at("Recent")).toBeLessThan(at("Open terminals"));
    expect(at("Open terminals")).toBeLessThan(at("Terminals"));
    expect(at("Terminals")).toBeLessThan(at("App"));
    expect(h).not.toContain("Settings: Appearance…");
    expect(h).not.toContain("Mode: Plan…");
    expect(h).not.toContain("Mode: Plan,");
  });
  it("typing_finds_a_moved_item_and_a_mode", () => {
    expect(text(lean("appear"))).toContain("Settings: Appearance…");
    expect(text(lean("bypass"))).toContain("Mode: Bypass, nothing asks");
  });
  it("enter_runs_the_row_shown_active_in_every_group", () => {
    const first = COMMANDS.find((c) => c.group === "Terminals")!;
    const firstSessionCmd = text(first.label);
    const shown = [0, 1, 2].map((i) => text(labelOfActive(lean("", i))));
    expect(shown[0]).toBe("Search in scrollback");
    expect(shown[1]).toContain("api-server");
    expect(shown[2]).toBe(firstSessionCmd);
  });
  it("a_second_list_shows_one_group_and_its_prompt", () => {
    const modes = COMMANDS.filter((c) => c.id.startsWith("mode-"));
    const h = renderToStaticMarkup(<Palette view={{ query: "", activeIndex: 0 }} sessions={PALETTE_SESSIONS} commands={modes} list={{ title: "Modes", prompt: "Type a mode" }} recent={["find"]} moved={MOVED} />);
    expect(h).toContain(">Modes</span>");
    expect(h).toContain('aria-label="Type a mode"');
    expect(h).not.toContain("Open terminals");
    expect(h).not.toContain("Recent");
    expect(options(h)).toBe(modes.length);
  });
});

describe("Palette: filtering", () => {
  it("ranks the best match first and highlights it", () => {
    const h = html("search");
    expect(h).toContain("Search</mark>");
    expect(h).toContain("<mark");
    expect(options(h)).toBeLessThan(COMMANDS.length);
  });
  it("drops the group headings while filtering", () => {
    expect(html("search")).not.toContain("palette__group");
  });
  it("says what happened when nothing matches", () => {
    const h = html("qqqq");
    expect(h).toContain("No command matches");
    expect(h).toContain('role="status"');
    expect(h).not.toContain('role="listbox"');
    expect(h).not.toContain("aria-controls");
    expect(h).toContain('aria-expanded="false"');
  });
  it("renders hostile text as text", () => {
    expect(html("<img src=x onerror=alert(1)>")).not.toContain("<img");
  });
});

describe("Palette: open terminals, found by their text", () => {
  const h = withSessions();
  it("lists every open session first, under its own heading, with no number", () => {
    expect(h).toContain("Open terminals");
    expect(h).not.toContain("palette__num");
    expect(h.indexOf("Open terminals")).toBeLessThan(h.indexOf("New terminal"));
  });
  it("shows the mark, the name and where it runs on every session, AI agent or manual CLI", () => {
    for (const s of PALETTE_SESSIONS) {
      expect(h, s.name).toContain(s.name);
      expect(h, s.name).toContain(`Go to ${terminalLabel(s)}, `);
    }
    expect(h).toContain('data-agent="powershell"');
    expect(h).toContain('data-agent="claude"');
  });
  it("carries no Ctrl+Shift+ key hint on a terminal row", () => {
    const rows = [...h.matchAll(/data-kind="session"[\s\S]*?<\/li>/g)].map((m) => m[0]);
    expect(rows.length).toBe(PALETTE_SESSIONS.length);
    for (const r of rows) expect(r).not.toContain("Ctrl+Shift+");
    expect(withSessions("", "mac").match(/data-kind="session"[\s\S]*?<\/li>/)![0]).not.toContain("palette__kbd");
  });
  it("draws no question mark and says no question for a command's end (#801)", () => {
    const h = renderToStaticMarkup(<Palette view={{ query: "", activeIndex: 0 }} sessions={[{ id: "s", name: "pwsh", project: "my-app", kind: "powershell", status: "needs-question", commandEnded: true }]} os="windows" />);
    const row = h.match(/data-kind="session"[\s\S]*?<\/li>/)![0];
    expect(row).toContain('data-kind="done-seen"');
    expect(row).not.toMatch(/question/i);
    expect(h).toMatch(/aria-label="Go to [^"]*, Needs you"/);
  });
  it("marks a muted terminal's glyph, so its check does not play its draw here either", () => {
    const rows = (sessions: typeof PALETTE_SESSIONS) =>
      [...renderToStaticMarkup(<Palette view={{ query: "", activeIndex: 0 }} sessions={sessions} os="windows" />).matchAll(/<svg class="status-glyph"[^>]*>/g)].map((m) => m[0]);
    // An idle terminal draws no glyph (#495), so it has none to mark.
    expect(rows(mutedSessions).length).toBe(PALETTE_SESSIONS.filter((s) => s.status !== "idle").length);
    for (const g of rows(mutedSessions)) expect(g).toContain("data-muted");
    for (const g of rows(PALETTE_SESSIONS)) expect(g).not.toContain("data-muted");
  });
  it("marks the glyph of a terminal the person marked unread, so its check does not redraw here either", () => {
    const glyphs = (sessions: typeof PALETTE_SESSIONS) =>
      [...renderToStaticMarkup(<Palette view={{ query: "", activeIndex: 0 }} sessions={sessions} os="windows" />).matchAll(/<svg class="status-glyph"[^>]*>/g)].map((m) => m[0]);
    for (const g of glyphs(PALETTE_SESSIONS.map((s) => ({ ...s, marked: true })))) expect(g).toContain("data-marked");
    for (const g of glyphs(PALETTE_SESSIONS)) expect(g).not.toContain("data-marked");
  });
  it("gives a recognised harness's terminal its name and no glyph, and its accessible name says no status", () => {
    const grok = { ...PALETTE_SESSIONS[0]!, status: "none" as const, agent: "grok" as const };
    const h = renderToStaticMarkup(<Palette view={{ query: "", activeIndex: 0 }} sessions={[grok]} os="windows" />);
    const row = /data-kind="session"[\s\S]*?<\/li>/.exec(h)![0];
    expect(row).not.toContain("status-glyph");
    expect(/aria-label="Go to ([^"]*)"/.exec(h)![1]).not.toMatch(/Needs you|Working|Idle|Done|Ended|Paused|Stuck|Error/i);
  });
  it("lists the terminals and every command", () => {
    expect(options(h)).toBe(PALETTE_SESSIONS.length + COMMANDS.length);
  });
  it("gives every option an id and points the input at the active one", () => {
    const target = /aria-activedescendant="([^"]*-opt-0)"/.exec(h)?.[1];
    expect(target).toBeTruthy();
    expect(h).toContain(`id="${target}"`);
  });
  it("asks for a command or a terminal's name", () => {
    expect(h).toContain("placeholder=\"Type a command or a terminal&#x27;s name\"");
  });
});

describe("Palette: a plain shell's option says nothing about idleness (#539)", () => {
  const shell = { id: "p", name: "pwsh", project: "my-app", kind: "powershell", status: "idle" } as const;
  const label = (s: Parameters<typeof Palette>[0]["sessions"]) => /aria-label="Go to ([^"]*)"/.exec(renderToStaticMarkup(<Palette view={{ query: "", activeIndex: 0 }} sessions={s} os="windows" />))![1];
  it("names a shell at its prompt with no status word", () => {
    expect(label([shell])).not.toContain("Idle");
  });
  it("still says Idle for an agent, and for a tab under a shell's mark that carries a note", () => {
    expect(label([{ ...shell, kind: "claude" }])).toMatch(/, Idle$/);
    expect(label([{ ...shell, kind: "bash", note: "Status Limited" }])).toMatch(/, Idle$/);
  });
});

describe("Palette: a number is only text", () => {
  it("no option's label starts with Go to session 6 for the query 6", () => {
    const h = withSessions("6");
    for (const m of h.matchAll(/aria-label="([^"]*)"/g)) expect(m[1], m[1]).not.toMatch(/^Go to session 6/);
  });
  it("never says No session 12. Open terminals:", () => {
    for (const q of ["12", "#12", "session 12", "#4"]) expect(withSessions(q)).not.toContain("Open terminals:");
    expect(withSessions("#4")).not.toContain("No session 4");
  });
  it("finds a session by name or folder, highlighted", () => {
    const h = withSessions("bill");
    expect(h).toContain("<mark");
    expect(h).toContain("Go to payments · billing, ");
  });
  it("still finds commands, below the sessions", () => {
    const h = withSessions("search");
    expect(h).toContain("Search</mark>");
    expect(h).not.toContain("palette__group");
  });
  it("renders hostile text as text", () => {
    expect(withSessions("<img src=x onerror=alert(1)>")).not.toContain("<img");
  });
  it("says session or command when nothing matches", () => {
    expect(withSessions("qqqq")).toContain("No terminal or command matches");
  });
});

describe("Palette: hygiene", () => {
  it("never puts a literal colour in markup", () => {
    expect(html()).not.toMatch(/#[0-9a-f]{3,8}\b|rgb\(|oklch\(/i);
    expect(withSessions()).not.toMatch(/#[0-9a-f]{3,8}\b|rgb\(|oklch\(/i);
  });
});

describe("Palette: a stale active row", () => {
  it("clamps an active index that no longer exists, so the input never points at a missing option and one row is selected", () => {
    for (const idx of [999, -3, 1.5, Number.NaN]) {
      const h = withSessions("", "windows", idx);
      const target = /aria-activedescendant="([^"]*)"/.exec(h)?.[1];
      expect(target, String(idx)).toBeTruthy();
      expect(h, String(idx)).toContain(`id="${target}"`);
      expect(count(h, /aria-selected="true"/g), String(idx)).toBe(1);
    }
  });
  it("uses ids that are unique when two palettes are on one page (the review page shows many)", () => {
    const h = renderToStaticMarkup(
      <>
        <Palette view={{ query: "", activeIndex: 0 }} />
        <Palette view={{ query: "", activeIndex: 0 }} />
      </>,
    );
    const ids = [...h.matchAll(/ id="([^"]+)"/g)].map((m) => m[1]);
    expect(new Set(ids).size).toBe(ids.length);
  });
});

describe("Palette: commands", () => {
  it("lists the commands it is given and no others", () => {
    const some = COMMANDS.filter((c) => c.id === "launcher" || c.id === "profiles");
    const h = renderToStaticMarkup(<Palette view={{ query: "", activeIndex: 0 }} commands={some} os="windows" />);
    expect(options(h)).toBe(2);
    expect(h).toContain("Shell profiles");
    expect(h).not.toContain("Open Departures board");
    // A search only finds among them.
    expect(renderToStaticMarkup(<Palette view={{ query: "departures", activeIndex: 0 }} commands={some} os="windows" />)).toContain("No command matches");
  });
  it("lists every command when none are given", () => {
    expect(options(html())).toBe(COMMANDS.length);
  });
});

describe("Palette: the pointer and the keys", () => {
  const press = (target: string) => {
    const calls: string[] = [];
    pressInPalette({ target: { closest: (sel: string) => (target === sel ? {} : null) }, preventDefault: () => calls.push("kept focus") }, () => calls.push("closed"));
    return calls;
  };
  it("closes when the dimmed window around the sheet is pressed", () => {
    expect(press(".palette__backdrop")).toEqual(["kept focus", "closed"]);
  });
  it("keeps the keys in the box when a heading or a row is pressed, so Esc and the arrows still work", () => {
    expect(press(".palette__sheet")).toEqual(["kept focus"]);
  });
  it("lets a press in the box itself place the caret", () => {
    expect(press(".palette__input")).toEqual([]);
  });
  it("scrolls the list to the row the arrows chose", () => {
    const asked: unknown[] = [];
    keepActiveInView({ querySelector: (sel: string) => (asked.push(sel), { scrollIntoView: (o: unknown) => asked.push(o) }) }, "p-opt-12");
    expect(asked).toEqual(['[id="p-opt-12"]', { block: "nearest" }]);
  });
});

describe("Palette: quick open", () => {
  const files = { seen: ["src/manual.ts"], list: ["src/main.rs", "docs/mainly.md"], folder: "stackade" };
  const withFiles = (query: string, f: { only?: boolean; truncated?: boolean } = {}) =>
    renderToStaticMarkup(<Palette view={{ query, activeIndex: 0 }} sessions={PALETTE_SESSIONS} files={{ ...files, ...f }} />);
  it("lists seen paths, then the folder's files, after sessions and commands once 2 characters are typed", () => {
    const h = withFiles("ma");
    expect(h).toContain("Seen in output");
    expect(h).toContain("Files in stackade");
    expect(h.indexOf("Seen in output")).toBeLessThan(h.indexOf("Files in stackade"));
    expect(h.lastIndexOf('data-kind="session"')).toBeLessThan(h.indexOf("Files in stackade"));
    expect(h).toContain("main.rs, src");
  });
  it("shows no file group for one character", () => {
    const h = withFiles("m");
    expect(h).not.toContain("Files in stackade");
    expect(h).not.toContain("Seen in output");
  });
  it("shows only file groups in the Open file mode, the seen paths for an empty query", () => {
    const h = withFiles("", { only: true });
    expect(h).toContain("Seen in output");
    expect(h).not.toContain("Files in stackade");
    expect(h).not.toContain("Go to session");
    expect(options(h)).toBe(1);
    const q = withFiles("m", { only: true });
    expect(q).toContain("Files in stackade");
    expect(q).not.toContain("Go to session");
  });
  it("names a file option by its name and folder", () => {
    expect(withFiles("manual")).toContain('aria-label="manual.ts, src"');
  });
  it("notes a truncated list", () => {
    expect(withFiles("ma", { truncated: true })).toContain("Showing the first 20 000 files");
    expect(withFiles("ma")).not.toContain("Showing the first");
  });
});

describe("Palette: quick open while the list loads or fails", () => {
  const base = { seen: ["src/manual.ts"], list: [] as string[], folder: "" };
  const only = (query: string, f: Partial<QuickFiles>) =>
    renderToStaticMarkup(<Palette view={{ query, activeIndex: 0 }} sessions={PALETTE_SESSIONS} files={{ ...base, only: true, ...f }} />);
  it("says it is listing, never that nothing matches, while loading", () => {
    const h = only("zzz", { status: "loading", seen: [] });
    expect(h).toContain("Listing files…");
    expect(h).not.toContain("No file matches");
  });
  it("says it can't list the folder on an error", () => {
    expect(only("zzz", { status: "error", folder: "stackade", seen: [] })).toContain("Can&#x27;t list the files in stackade.");
    const h = only("zzz", { status: "error", seen: [] });
    expect(h).toContain("Can&#x27;t list the files.");
    expect(h).not.toContain("No file matches");
  });
  it("renders the seen paths while the list loads", () => {
    const h = only("manual", { status: "loading" });
    expect(h).toContain("Seen in output");
    expect(h).toContain('aria-label="manual.ts, src"');
  });
  it("says no file matches once the list is ready", () => {
    expect(only("zzz", { status: "ready", seen: [] })).toContain("No file matches “zzz”");
  });
});

describe("Palette: a repeated name", () => {
  it("names the option with its place after the label, and draws no place", () => {
    const sessions = [{ ...PALETTE_SESSIONS[0]!, twin: { index: 2, of: 3 } }];
    const h = renderToStaticMarkup(<Palette view={{ query: "", activeIndex: 0 }} sessions={sessions} os="windows" />);
    expect(h).toContain(`aria-label="Go to ${terminalLabel(sessions[0]!)}, 2 of 3, `);
    expect(h.replace(/aria-label="[^"]*"/g, "")).not.toContain("2 of 3");
  });
});

describe("Palette: an idle tab draws no status glyph (#495)", () => {
  it("draws nothing in the status cell", () => {
    const idle = { ...PALETTE_SESSIONS[0]!, status: "idle" as const };
    const h = renderToStaticMarkup(<Palette view={{ query: "", activeIndex: 0 }} sessions={[idle]} os="windows" />);
    expect(/data-kind="session"[\s\S]*?<\/li>/.exec(h)![0]).not.toContain("status-glyph");
  });
});

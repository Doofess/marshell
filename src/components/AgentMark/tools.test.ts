import { readFileSync } from "node:fs";
import { renderToStaticMarkup } from "react-dom/server";
import { createElement } from "react";
import { describe, expect, it } from "vitest";
import { contrast } from "../../design/contrast";
import { parseTokens } from "../../design/cssTokens";
import { AGENT_IDS } from "./agents";
import { AgentMark } from "./AgentMark";
import { isTool, kindName } from "./kinds";
import { TOOL_IDS, TOOL_NAMES, TOOL_PATHS, isToolId } from "./tools";

const read = (p: string) => readFileSync(new URL(p, import.meta.url), "utf8");
const colors = read("./agent-colors.css");
const tokens = parseTokens(read("../../styles/tokens.css"), ":root");
/** The tokens as High contrast draws them: its own surfaces over the rest. */
const highContrast = { ...tokens, ...parseTokens(read("../../styles/appearance.css").replace(/\/\*[\s\S]*?\*\//g, ""), ':root[data-contrast="more"]') };
const THEMES = ["dark", "light"] as const;
const SURFACES = ["--bg-work", "--bg-frame"] as const;
const signalToken = (id: string) => colors.match(new RegExp(String.raw`\[data-agent="${id}"\][^{]*\{[^}]*--agent-signal:\s*var\((--[\w-]+)\)`))![1]!;
/** The shells that have a mark of their own. */
const SHELLS = ["powershell", "cmd", "gitbash", "bash", "zsh", "wsl"] as const;

describe("shell marks", () => {
  it("marks the six shells, and a tab whose profile is gone as an unnamed shell", () => {
    expect([...TOOL_IDS].sort()).toEqual([...SHELLS, "shell"].sort());
  });
  it("never reuses an AI agent's id", () => {
    for (const id of TOOL_IDS) expect(AGENT_IDS as readonly string[]).not.toContain(id);
  });
  it("gives each shell a colour of its own, and the unnamed one the neutral grey", () => {
    for (const id of SHELLS) expect(signalToken(id), id).toBe(`--tool-${id}`);
    expect(signalToken("shell")).toBe("--brand-generic");
    for (const theme of THEMES) expect(new Set(SHELLS.map((id) => tokens[`--tool-${id}`]![theme])).size, theme).toBe(SHELLS.length);
  });
  for (const id of TOOL_IDS) {
    it(`draws ${id} with a name and an outline, in its colour`, () => {
      expect(TOOL_NAMES[id].length).toBeGreaterThan(0);
      expect(TOOL_PATHS[id].length).toBeGreaterThan(10);
      const html = renderToStaticMarkup(createElement(AgentMark, { agent: id }));
      expect(html).toContain(`data-agent="${id}"`);
      expect(html).toContain(`aria-label="${TOOL_NAMES[id]}"`);
      expect(html).toContain('fill="currentColor"');
      expect(isTool(id)).toBe(true);
      expect(kindName(id)).toBe(TOOL_NAMES[id]);
      expect(colors).toMatch(new RegExp(String.raw`\[data-agent="${id}"\][^{]*\{[^}]*--agent:\s*var\(--(tool|brand)-`));
    });
    it(`${id} stays still, even for a running command`, () => {
      const html = renderToStaticMarkup(createElement(AgentMark, { agent: id, working: true }));
      expect(html).not.toContain("data-working");
      expect(html).not.toContain("agent-mark__piece");
      expect(html).not.toContain("agent-mark__layer");
    });
    for (const theme of THEMES) {
      // The accent follows the tab, so a button on a shell tab writes its ink on this colour.
      it(`the ink on the ${id} badge holds 4.5:1 and its focus ring holds 3:1 on every surface (${theme})`, () => {
        const c = tokens[signalToken(id)]![theme];
        expect(contrast(theme === "dark" ? "#000000" : "#ffffff", c)).toBeGreaterThanOrEqual(4.5);
        for (const s of SURFACES) expect(contrast(c, tokens[s]![theme])).toBeGreaterThanOrEqual(3);
      });
      it(`${id} holds 3:1 on every surface in high contrast (${theme})`, () => {
        for (const s of SURFACES) expect(contrast(highContrast[signalToken(id)]![theme], highContrast[s]![theme])).toBeGreaterThanOrEqual(3);
      });
    }
  }
  it("tells AI agents from shells", () => {
    expect(isToolId("gitbash")).toBe(true);
    expect(isToolId("claude")).toBe(false);
    expect(isTool("claude")).toBe(false);
  });
});

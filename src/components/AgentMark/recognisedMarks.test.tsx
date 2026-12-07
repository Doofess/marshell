import { readFileSync } from "node:fs";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { AgentMark } from "./AgentMark";
import { isAgentId } from "./agents";
import type { SessionKind } from "./kinds";

// Read from disk: the recognised-harness table is the core's (`crates/core/src/agents/recognised.rs`), and the catalog hands
// each entry's `mark` to the frontend, so every mark it names must draw here. Vitest hands CSS imports to tests as empty strings.
const table = readFileSync(new URL("../../../crates/core/src/agents/recognised.rs", import.meta.url), "utf8");
const colours = readFileSync(new URL("./agent-colors.css", import.meta.url), "utf8");
const markCss = readFileSync(new URL("./AgentMark.css", import.meta.url), "utf8");

/** Each `harness("id", "name", "cli", "mark")` in the table. */
const RECOGNISED = [...table.matchAll(/harness\("([^"]+)", "([^"]+)", "([^"]+)", "([^"]+)"\)/g)].map(([, id, name, , mark]) => ({ id: id!, name: name!, mark: mark! }));

describe("the recognised harnesses' marks (#361)", () => {
  it("reads all nine from the core's table", () => {
    expect(RECOGNISED.map((r) => r.id)).toEqual(["qwen", "copilot", "cursor", "opencode", "amp", "grok", "kimi", "aider", "crush"]);
  });
  for (const { id, name, mark } of RECOGNISED) {
    it(`draws ${id}'s mark, named ${name}, in its brand colour`, () => {
      expect(isAgentId(mark), mark).toBe(true);
      const html = renderToStaticMarkup(<AgentMark agent={mark as SessionKind} label={name} />);
      expect(html).toContain(`data-agent="${mark}"`);
      expect(html).toContain(`aria-label="${name}"`);
      expect(colours).toMatch(new RegExp(String.raw`\[data-agent="${mark}"\][^{]*\{[^}]*--agent:\s*var\(--brand-`));
    });
    // The working loops themselves are #364's to remove; this only checks a still mark carries no moving parts.
    it(`draws ${id}'s still mark with no moving parts`, () => {
      const html = renderToStaticMarkup(<AgentMark agent={mark as SessionKind} label={name} />);
      expect(html).not.toContain("data-working");
      expect(html).not.toMatch(/agent-mark__(charge|pieces|cursor|parts|leg)/);
    });
    it(`draws ${id}'s mark in forced colours: one current colour, never a literal one or an opt-out`, () => {
      const html = renderToStaticMarkup(<AgentMark agent={mark as SessionKind} label={name} />);
      expect(html).toContain('fill="currentColor"');
      expect(html).not.toMatch(/#[0-9a-f]{3,8}\b|rgb\(|oklch\(/i);
    });
  }
  it("never opts the mark out of forced colours, so the system's text colour draws it there", () => {
    expect(markCss).not.toMatch(/forced-color-adjust/);
    expect(colours).not.toMatch(/forced-color-adjust/);
  });
});

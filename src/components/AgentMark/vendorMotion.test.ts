import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { AGENT_IDS } from "./agents";

// Read from disk: Vitest hands CSS imports to tests as empty strings.
const motion = readFileSync(new URL("../../styles/motion.css", import.meta.url), "utf8");
const tokens = readFileSync(new URL("../../styles/tokens.css", import.meta.url), "utf8");

/**
 * The marks of the recognised harnesses (`crates/core/src/agents/recognised.rs`) never work: Marshell reads no status of one, so
 * it has no loop to draw for them (#364, recognisedMarks.test.tsx). Aider and Crush draw the generic mark, whose loop is the person's own agents'.
 */
const STILL = ["copilot", "cursor", "opencode", "amp", "qwen", "grok", "kimi"];
/** The marks that still have a working loop: the three supported harnesses, DeepSeek and the person's own agents. */
const LOOPING = AGENT_IDS.filter((id) => !STILL.includes(id));

/** Claude's critter walks: the loop sits on its body, and its legs have their own (critterWalk.test.tsx). */
const WALKS = ["claude"];

/** The `animation:` value of the rule for one vendor's working mark. */
function animationOf(id: string): string | null {
  // The custom agent keeps its frame and prompt still; its loop is on the underscore alone.
  if (id === "generic") return motion.match(/\.agent-mark__piece:nth-child\(3\)\s*\{[^}]*animation:\s*([^;]+);/)?.[1]?.trim() ?? null;
  // Claude's torso bobs while its legs step, so its loop sits on the body of the mark.
  const target = WALKS.includes(id) ? String.raw` \.agent-mark__body` : "";
  const re = new RegExp(String.raw`\.agent-mark\[data-working\]\[data-agent="${id}"\]${target}(?:,[^{]*)?\s*\{([^}]*)\}`);
  const body = motion.match(re)?.[1] ?? "";
  return body.match(/animation:\s*([^;]+);/)?.[1]?.trim() ?? null;
}

describe("a working session animates its vendor mark", () => {
  it("lists the three supported harnesses, DeepSeek and the generic mark as the ones that move", () => {
    expect([...LOOPING]).toEqual(["claude", "codex", "antigravity", "deepseek", "generic"]);
  });
  for (const id of LOOPING)
    it(`${id} has its own loop`, () => {
      expect(animationOf(id), id).not.toBeNull();
    });
  for (const id of STILL)
    it(`${id}, a recognised harness's mark, has no loop and no rule at all`, () => {
      expect(motion, id).not.toContain(`data-agent="${id}"`);
    });
  it("gives every moving vendor a different animation", () => {
    const all = LOOPING.map((id) => animationOf(id));
    expect(new Set(all).size).toBe(LOOPING.length);
  });
  it("defines the keyframes each loop uses", () => {
    for (const id of LOOPING) {
      const name = animationOf(id)!.split(/\s+/)[0]!;
      expect(motion, `${id} uses ${name}`).toContain(`@keyframes ${name}`);
    }
  });
  it("loops with duration tokens, never a literal time", () => {
    for (const id of LOOPING) expect(animationOf(id), id).toMatch(/var\(--dur-loop(-slow)?\)/);
    expect(tokens).toMatch(/--dur-loop:\s*\d/);
    expect(tokens).toMatch(/--dur-loop-slow:\s*\d/);
  });
  it("never uses ease-in", () => {
    for (const id of LOOPING) expect(animationOf(id), id).not.toMatch(/\bease-in\b(?!-out)/);
  });
  it("turns the mark about its own centre", () => {
    expect(motion).toMatch(/\.agent-mark\s*\{[^}]*transform-origin:\s*center/);
  });
});

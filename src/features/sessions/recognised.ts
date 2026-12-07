/**
 * The recognised harnesses (`GLOSSARY.md`): harnesses Marshell labels with a mark, colour and name and starts with their plain
 * command, but never hooks and never reads a status of. The table is the core's `RECOGNISED` table
 * (`crates/core/src/agents/recognised.rs`, which a test here compares), and an own agent can never take one of its ids.
 * A row is built before the catalog arrives, so the row model reads this list and not the catalog's `harness` field.
 */
export const RECOGNISED = [
  { id: "qwen", name: "Qwen", cli: "Qwen Code" },
  { id: "copilot", name: "GitHub Copilot", cli: "Copilot CLI" },
  { id: "cursor", name: "Cursor", cli: "Cursor CLI" },
  { id: "opencode", name: "opencode", cli: "opencode" },
  { id: "amp", name: "Amp", cli: "Amp" },
  { id: "grok", name: "Grok", cli: "Grok Build" },
  { id: "kimi", name: "Kimi", cli: "Kimi Code CLI" },
  { id: "aider", name: "Aider", cli: "Aider" },
  { id: "crush", name: "Crush", cli: "Crush" },
] as const;

export const RECOGNISED_IDS = RECOGNISED.map((r) => r.id);

export const isRecognised = (agent: string | null | undefined): boolean => agent !== null && agent !== undefined && (RECOGNISED_IDS as string[]).includes(agent);

/** The table's entry for a recognised harness, or undefined. */
export const recognisedEntry = (agent: string | null | undefined) => RECOGNISED.find((r) => r.id === agent);

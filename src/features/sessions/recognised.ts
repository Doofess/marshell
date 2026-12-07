/**
 * The recognised harnesses (`GLOSSARY.md`): harnesses Marshell labels with a mark, colour and name and starts with their plain
 * command, but never hooks and never reads a status of. The ids are the core's `RECOGNISED` table
 * (`crates/core/src/agents/recognised.rs`, which a test here compares), and an own agent can never take one of them.
 * A row is built before the catalog arrives, so the row model reads this list and not the catalog's `harness` field.
 */
export const RECOGNISED_IDS = ["qwen", "copilot", "cursor", "opencode", "amp", "grok", "kimi", "aider", "crush"] as const;

export const isRecognised = (agent: string | null | undefined): boolean => agent !== null && agent !== undefined && (RECOGNISED_IDS as readonly string[]).includes(agent);

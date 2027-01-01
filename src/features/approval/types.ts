import type { AgentId } from "../../components/AgentMark/agents";

export type Risk = { level: "normal" | "risky"; reason?: string };
export type DiffLine = { kind: "context" | "add" | "del"; text: string };
export type ToolDetail =
  | { kind: "bash"; command: string; cwd?: string }
  | { kind: "edit"; path: string; add: number; del: number; hunk: DiffLine[] }
  | { kind: "write"; path: string; preview: string; isNew: boolean }
  | { kind: "fetch"; url: string }
  | { kind: "mcp"; server: string; tool: string; args: Record<string, string> }
  /** A tool the card has no layout for (NotebookEdit, ...): its name and input as `key: value` lines. */
  | { kind: "other"; tool: string; args: Record<string, string> }
  | { kind: "question"; question: string; options: string[] };
export type CardState =
  /** `notice`: the core refused the answer (409) and the request is still waiting. */
  | { phase: "pending"; notice?: string }
  /** The request left before the answer reached it. */
  | { phase: "gone"; message: string }
  | { phase: "decided"; verdict: "allowed" | "denied" }
  | { phase: "terminal" }
  | { phase: "released"; afterMs: number };
export type ApprovalRequest = {
  id: string;
  /** `project` is the label of the terminal's project, said before its name ("billing · infra"); absent, the name stands alone. */
  session: { name: string; agent: AgentId; project?: string; twin?: { index: number; of: number } };
  sessionCwd: string;
  waitingMs: number;
  /** How long the core holds the request before it answers on its own (its `deadline_ms` less `at_ms`); absent when it doesn't say. */
  holdMs?: number;
  detail: ToolDetail;
  risk: Risk;
  /** The exact rule "Always allow" would add, e.g. "Bash(npm test:*)". Absent when no rule can be offered. */
  alwaysRule?: string;
  state: CardState;
  /** The session runs as administrator: the card shows the shield and offers no "Always allow". */
  elevated?: boolean;
  /** The session's tab, so the card can jump to it and the badge can tell muted sessions. */
  tab: string;
  /** A session needing you with no held request (the CLI asks in its own terminal): said by its row and never a card. Departures alone draws it as a one-liner. */
  terminalOnly?: boolean;
  /** What a terminal-only entry's session waits for, from its row's status; its `detail` carries only the row's phrase. */
  asks?: "permission" | "question";
  /** A terminal-only entry for a shell command that ended (#800): nothing was asked (#801). */
  commandEnded?: boolean;
  /** A terminal-only entry for a sign-in: neither a question nor a permission (`RowModel.signIn`). */
  signIn?: boolean;
  /** An answer is on its way: the card is inert. */
  busy?: boolean;
  /** One-shot: the receipt is leaving (140 ms). */
  leaving?: boolean;
};

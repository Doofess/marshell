import type { SessionKind } from "../../components/AgentMark/kinds";
import type { SessionRef } from "../launcher/filter";
import type { RowStatus } from "../sidebar/types";

/** What the palette needs to list a session: its id, where it runs, what it runs, and what it is doing (nothing, for a recognised harness). */
export type PaletteSession = SessionRef & { kind: SessionKind; status: RowStatus; note?: string; muted?: boolean; marked?: boolean; commandEnded?: boolean; signIn?: boolean; twin?: { index: number; of: number } };

/**
 * Open sessions in the stories, in the sidebar's order. Four are shell tabs.
 */
export const PALETTE_SESSIONS: PaletteSession[] = [
  { id: "s1", name: "api-server", project: "my-app", branch: "feat/auth-flow", kind: "claude", status: "working" },
  { id: "s2", name: "billing", project: "payments", branch: "fix/retry-backoff", kind: "claude", status: "needs-permission" },
  { id: "s3", name: "infra", project: "terraform", branch: "chore/upgrade-aws-provider", kind: "codex", status: "needs-question" },
  { id: "s5", name: "docs", project: "my-app", branch: "main", kind: "antigravity", status: "done-unseen" },
  { id: "s6", name: "PowerShell", project: "my-app", branch: "main", kind: "powershell", status: "idle" },
  { id: "s7", name: "docker compose up", project: "my-app", branch: "main", kind: "gitbash", status: "running" },
  { id: "s8", name: "ssh prod-eu", project: "ops", kind: "wsl", status: "ended" },
  { id: "s9", name: "scratch", project: "scratch", kind: "claude", status: "idle" },
  { id: "s12", name: "load-test", project: "tools", branch: "main", kind: "cmd", status: "running" },
];

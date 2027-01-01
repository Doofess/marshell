import { isTool } from "../../components/AgentMark/kinds";
import type { RowModel, RowStatus } from "./types";

/** A row that needs the person: a permission or an answer, a program's call, or a shell command that ended. */
export const needsYou = (status: RowStatus): boolean => status === "needs-permission" || status === "needs-question";

/**
 * Whether a tab's fill pulses (#801): it needs the person, it isn't muted, and it isn't a shell tab that is the selected
 * one, which keeps a steady tint for its bell. A session tab pulses whether it is selected or not.
 */
export const pulses = (row: Pick<RowModel, "status" | "agent" | "muted">, selectedTab: boolean): boolean =>
  needsYou(row.status) && !row.muted && !(selectedTab && isTool(row.agent));

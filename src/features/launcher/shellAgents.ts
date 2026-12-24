import type { ShellAgentProblem } from "../../generated/ShellAgentProblem";
import type { ShellAgents } from "../../generated/ShellAgents";
import type { LaunchProgram, LauncherChoice, ProgramId } from "./launchChoice";

/** What the agent chip can offer for the chosen shell: still asking, the shell could not be asked, or the answer. */
export type ShellOffer =
  | { state: "checking" }
  | { state: "unreached" }
  | { state: "ready"; offered: LaunchProgram[]; missing: MissingAgent[] };

/** An agent the shell lacks, and why: `note` is the core's own sentence, where it has one. */
export type MissingAgent = { label: string; problem: ShellAgentProblem; note?: string };

/**
 * Turns the core's answer for a shell into what the chip lists. `undefined` is not asked yet and an answer for another shell is
 * not this one's, so both are checking; a request that failed, or a shell the core could not reach, offers only the shell.
 * A preset is offered exactly when the agent it starts is, and is never listed as missing (the agent is).
 */
export function offerFor(agents: LaunchProgram[], answer: ShellAgents | "failed" | undefined, shellId: string): ShellOffer {
  if (answer === undefined) return { state: "checking" };
  if (answer === "failed") return { state: "unreached" };
  if (answer.profile_id !== shellId) return { state: "checking" };
  if (!answer.reached) return { state: "unreached" };
  const found = new Map(answer.agents.map((a) => [a.id, a]));
  const offered = agents.filter((p) => found.get(p.agent ?? p.id)?.problem === null);
  const missing = agents.flatMap((p): MissingAgent[] => {
    const { problem, note } = found.get(p.id) ?? { problem: null };
    return p.preset === undefined && problem !== null ? [{ label: p.label, problem, ...(note === undefined ? {} : { note }) }] : [];
  });
  return { state: "ready", offered, missing };
}

const REASONS: Record<ShellAgentProblem, string> = {
  not_installed: "not installed",
  not_driven_here: "Marshell runs it in WSL later",
  path_has_space: "its path has a space, which Command Prompt can't start",
};

/**
 * The one line under the agent list for the agents the shell lacks, or null when it lacks none. An agent with a note from the core
 * gets that sentence, as sent; the others follow, each named with why. The sentences lead, since each ends in its own full stop.
 */
export function missingLine(shellLabel: string, missing: MissingAgent[]): string | null {
  if (missing.length === 0) return null;
  const notes = missing.flatMap((m) => (m.note === undefined ? [] : [m.note]));
  const rest = missing.filter((m) => m.note === undefined).map((m) => `${m.label} (${REASONS[m.problem]})`);
  return [...notes, ...(rest.length === 0 ? [] : [`Not in ${shellLabel}: ${rest.join(", ")}`])].join(" ");
}

/**
 * The agent a folder with nothing remembered starts with, so no CLI is the default by its name: the first agent the shell offers.
 * While the shell is being asked, the first one `found` on this machine (in the catalog's order), so the chip keeps it when the
 * answer agrees. Just the shell when the shell offers no agent. A preset is never the default by itself.
 */
export function firstAgent(offer: ShellOffer, found: readonly ProgramId[]): ProgramId | null {
  if (offer.state === "checking") return found[0] ?? null;
  if (offer.state === "unreached") return null;
  return offer.offered.find((p) => p.preset === undefined)?.id ?? null;
}

/**
 * The agent a start uses: the chosen one only while the shell offers it. While the shell is being asked it is the chosen one (Start
 * waits); once the answer is in, an agent the shell lacks becomes Just the shell, and so does any agent when the shell is unreached.
 */
export function effectiveAgent(choice: Pick<LauncherChoice, "agent">, offer: ShellOffer): ProgramId | null {
  if (choice.agent === null) return null;
  if (offer.state === "checking") return choice.agent;
  if (offer.state === "unreached") return null;
  return offer.offered.some((p) => p.id === choice.agent) ? choice.agent : null;
}

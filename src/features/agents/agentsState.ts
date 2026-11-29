import type { AgentSetup } from "../../generated/AgentSetup";
import type { ConfigPreview } from "../../generated/ConfigPreview";
import type { HookPlanRequest } from "../../generated/HookPlanRequest";
import { deletedFiles, previewDiff, toDetection, type HookAgent } from "../../lib/api/agents";
import { addsStatusLine, CAPABILITIES, CLI_NAME, consentHeadline, fileName, opensDiff, removalCopy, skillUndo, type Capability, type CliId, type ConsentPlan, type Detection } from "../onboarding/consent";

/** The capabilities offered for a new Claude Code setup. */
export const OFFER: Capability[] = ["status", "approve", "statusline", "skill"];
/** Codex has no status line, so its card has no status line controls. */
const CODEX_OFFER: Capability[] = ["status", "approve", "skill"];
export type Want = HookPlanRequest;
export const DEFAULT_WANT: Want = { status: true, statusline: true, approve: true, skill: true };
/** Approval can be added on its own; chaining still needs status. */
export const installRequest = (w: Want, agent: HookAgent = "claude", distro?: string): HookPlanRequest => ({
  status: w.status,
  statusline: agent !== "codex" && w.status && w.statusline,
  // A CLI that asks in its own terminal (Copilot) has no approve hook to ask for.
  approve: w.approve && CAPABILITIES[agent].approve.available,
  // The core installs no skill file inside a distro.
  skill: distro === undefined && w.skill,
  ...(distro === undefined ? {} : { distro }),
});
const onOf = (w: Want, agent: HookAgent = "claude", distro?: string) => installRequest(w, agent, distro);
const ON = onOf(DEFAULT_WANT);

/** An existing status install needs only the permission hook. */
export const setupWant = (s: AgentSetup): Want => ({ ...(s.hooks === "installed" ? { status: false, statusline: false, approve: true } : DEFAULT_WANT), skill: s.skill !== "installed" && s.skill !== "unavailable" });

/** Where the Agents dialog opens from a session row's "set up" link: on that row's agent's Set up card. */
export type SetupStart = { setup: HookAgent };
export const rowSetupStart = (agent: string): SetupStart => ({ setup: agent === "codex" || agent === "antigravity" || agent === "qwen" || agent === "copilot" ? agent : "claude" });

/** Whether an agent's live status is on: it is unless the agent is in the settings' `status_off`. */
export const liveStatusOn = (statusOff: string[], agent: string): boolean => !statusOff.includes(agent);

/** The setup's file does not parse: there is nothing to set up or turn off until it is fixed. */
const refused = (s: AgentSetup) => s.settings_state === "unparsable";

/** The CLI isn't found, but Marshell's entries are still in its files (#62): its section stays, offering only Hooks off. */
export const leftover = (s: AgentSetup): boolean => !s.found && s.hooks !== "none";

/** The agents whose card the first run offers, in order: each found one that has something to set up. One card each, never a bulk allow. */
export const consentQueue = (setups: AgentSetup[]): AgentSetup[] => setups.filter((s) => actions(s).includes("setup"));

/** One line on what Marshell's hooks are doing in an agent's settings file (Claude Code's settings, Codex's hooks.json). */
export function setupLine(s: AgentSetup): string {
  const name = CLI_NAME[s.agent as CliId];
  if (leftover(s)) return `${name} was not found on this computer, but Marshell's hooks are still in ${s.hooks_path ?? s.settings_path}. Turn them off to remove them.`;
  if (!s.found) return `${name} was not found on this computer.`;
  if (refused(s)) return consentHeadline(toDetection(s), ON);
  // Antigravity keeps its hooks in a file of their own.
  const file = s.hooks_path ?? s.settings_path;
  switch (s.hooks) {
    case "none":
      return "Not set up. Terminals show limited status.";
    case "installed":
      // Codex runs hooks only after the person trusts them (slice 6a decision 10), so an untrusted or changed set reports nothing yet.
      return s.agent === "codex" && (s.trust === "untrusted" || s.trust === "changed")
        ? `Hooks on in ${file}. New terminals report status once Codex trusts them.`
        : `Hooks on in ${file}. New terminals report status.`;
    case "partial":
      return `Some hooks are missing in ${file}. Set up again to repair them.`;
    case "orphaned": {
      // agy and Copilot CLI (6n1 spike Q6) block a tool call whose PreToolUse command can't start (6d research, A3); the others only report it.
      const effect = s.agent === "antigravity" || s.agent === "copilot" ? "blocks every tool call, outside Marshell too" : "reports a failing hook each time one fires";
      return `Marshell's hooks are in ${file}, but the bridge at ${s.bridge_path} is missing, so ${name} ${effect}. Turn the hooks off, or set up again.`;
    }
  }
}

/** What the person may do about it. Orphaned hooks can be turned off or set up again. */
export function actions(s: AgentSetup): Array<"setup" | "hooksOff"> {
  if (refused(s)) return [];
  if (!s.found) return leftover(s) ? ["hooksOff"] : [];
  switch (s.hooks) {
    case "none":
      return ["setup"];
    case "installed":
      // A CLI whose approve hook can't be installed (Copilot asks in its own terminal) has nothing more to set up.
      return s.approve_installed || CAPABILITIES[s.agent as CliId]?.approve.available === false ? ["hooksOff"] : ["setup", "hooksOff"];
    case "partial":
    case "orphaned":
      return ["setup", "hooksOff"];
  }
}

/** The notice after the hooks are turned off. */
export const hooksOffNotice = (statuslineLeft: boolean): string =>
  `Hooks off. Terminals started from now show limited status.${statuslineLeft ? STATUSLINE_LEFT : ""}`;

const STATUSLINE_LEFT = " Your status line was changed since setup, so it was left as it is.";

/** The Hooks off the person can still undo, for one CLI on Windows or inside one distro. `refused` is set once an undo found the files changed. */
export type HooksUndo = { agent: HookAgent; distro?: string; snapshotId: string; statuslineLeft: boolean; refused?: string };

/** The line of the undo block; `where` is the CLI's name, or `<name> in <distro>`. */
export const hooksUndoLine = (where: string, statuslineLeft: boolean): string => `Hooks off for ${where}. Terminals started from now show limited status.${statuslineLeft ? STATUSLINE_LEFT : ""}`;

/** What the announcer says when the undo went through. */
export const hooksUndone = (where: string): string => `Hooks are back for ${where}, as they were before Hooks off.`;

/** The undo found the files changed since Hooks off and wrote nothing; the block shows this and no button. */
export function hooksUndoRefused(paths: readonly string[]): string {
  const files = paths.length === 0 ? "a file" : paths.length === 1 ? paths[0]! : `${paths.slice(0, -1).join(", ")} and ${paths[paths.length - 1]}`;
  return `Nothing was undone: ${files} changed since Hooks off, so undo would overwrite ${paths.length > 1 ? "them" : "it"}.`;
}

/** The undo failed for another reason; the button stays. */
export const hooksUndoFailed = (message: string): string => `Couldn't undo Hooks off: ${message}`;

/** Whether a Set up's diff starts open: an edited skill that is about to be replaced is shown, never replaced silently. */
export const startsOpen = (want: Want, skill: AgentSetup["skill"] | undefined): boolean => opensDiff(want.skill, skill);

/** Where a Set up is: the preview the core made (none when the file is refused), and what the card says about it. */
/** `distro` is set when the flow is for a WSL distro: the card then shows the core's words and no skill switch. */
export type InstallFlow = { preview: ConfigPreview | null; open: boolean; busy: boolean; error?: string; conflict?: boolean; want?: Want; distro?: string };

/** The first file the core refuses, as the sentence that says so. */
function refusal(p: ConfigPreview): string | undefined {
  for (const f of p.files) if (f.status.kind === "refused") return `Marshell will not edit ${f.path}: ${f.status.detail}`;
  return undefined;
}

/** A preview that cannot be applied and has nothing to change: the hooks are already as asked. */
const alreadyDone = (p: ConfigPreview) => !p.can_apply && p.files.every((f) => f.status.kind === "noChange");

/** Why a removal preview cannot be applied, in the core's words (a refused file named first); nothing when it can be. */
export function removalBlock(p: ConfigPreview): string | undefined {
  return p.can_apply ? undefined : (refusal(p) ?? p.reason);
}

/**
 * The setup as the card should read it for a WSL distro: nothing of the Windows files shows, the settings file is the one the preview
 * names, and there is no skill file. Whether the distro already has hooks is not read (that would boot it); the preview says what changes.
 */
function distroSetup(s: AgentSetup, flow: InstallFlow): AgentSetup {
  return {
    ...s,
    settings_path: flow.preview?.files[0]?.path ?? flow.distro ?? s.settings_path,
    hooks: "none",
    hooks_path: undefined,
    approve_installed: false,
    chained: false,
    has_own_statusline: false,
    needs_trust: false,
    skill: "unavailable",
    skill_problem: undefined,
  };
}

/** The consent card's input for the core's setup and preview. A refused file gets a headline that says nothing will change. */
export function consentProps(windows: AgentSetup, flow: InstallFlow) {
  const s = flow.distro === undefined ? windows : distroSetup(windows, flow);
  const want = flow.want ?? setupWant(s);
  const cli = s.agent as CliId;
  const statuslinePreset = Boolean(s.statusline_preset);
  // A preset status line is left as it is: no status line is added or chained, so the card promises neither.
  const wanted = onOf(want, cli === "codex" ? "codex" : "claude", flow.distro);
  const on = statuslinePreset ? { ...wanted, statusline: false } : wanted;
  const files = flow.preview?.files ?? [];
  const detected = toDetection(s);
  const base = statuslinePreset ? { ...detected, hasOwnStatusLine: true } : detected;
  // With a preview, whether hooks.json exists is what the core read: a file with a hash before it.
  const hooksFile = s.hooks_path === undefined || !flow.preview ? undefined : files.find((f) => f.path === s.hooks_path);
  const detection: Detection = base.hooks && flow.preview ? { ...base, hooks: { path: base.hooks.path, exists: hooksFile?.before_hash !== undefined } } : base;
  const chain = files.find((f) => /statusline-chain\.json$/.test(f.path));
  const unchanged = Boolean(flow.preview && alreadyDone(flow.preview));
  const installed = s.hooks !== "none" || s.approve_installed || s.chained;
  const done = unchanged && installed;
  const plan: ConsentPlan = {
    cli,
    on,
    configPath: s.settings_path,
    backupPath: s.snapshots_dir,
    // A preset status line is left as it is, so there is nothing of it to put back.
    removal: removalCopy(cli, on, s.hooks_path === undefined ? undefined : { hooksFile: fileName(s.hooks_path), created: true }, undefined, addsStatusLine(detection, on), skillUndo(on.skill, s.skill)),
    diff: flow.preview ? previewDiff(flow.preview) : "",
    deleted: flow.preview ? deletedFiles(flow.preview) : undefined,
    oneLineSpread: files.some((f) => f.one_line_spread === true),
    needsTrust: s.needs_trust,
    chainPath: chain?.path,
    // A Partial install's repair changes only what is missing or wrong (the diff shows which), so it isn't the whole install's count.
    headline: flow.preview ? (refusal(flow.preview) ?? (flow.distro !== undefined ? flow.preview.reason : done ? `Already set up. Nothing in ${s.settings_path} changes.` : unchanged ? "Nothing will change: status is off." : s.hooks === "partial" ? `Repair the hook entries Marshell added in ${s.settings_path}.` : undefined)) : flow.error ? `Marshell will not edit ${s.settings_path}, so nothing will change.` : `Checking ${s.settings_path}…`,
  };
  // Allow is for a preview the core can apply; `done` is the one that has nothing left to change, whose Skip becomes Done.
  const allow = Boolean(flow.preview?.can_apply) && !flow.conflict;
  return { scenario: { detection, plan }, distro: flow.distro, statuslinePreset, on, offer: flow.distro !== undefined ? (cli === "codex" ? CODEX_OFFER : OFFER).filter((c) => c !== "skill") : s.hooks === "installed" ? (["approve", "skill"] as Capability[]) : cli === "codex" ? CODEX_OFFER : OFFER, open: flow.open, busy: flow.busy, error: flow.error, allow, done };
}

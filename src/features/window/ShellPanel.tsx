import type { ReactNode } from "react";
import { commandById, shortcutLabel, type Os } from "../../lib/keymap";
import { ScriptedTerminal } from "../terminal/ScriptedTerminal";
import { SHELL_SIZE, shellSession, type ShellName } from "../terminal/scriptedShell";
import type { TerminalThemeSetting } from "../terminal/terminalTheme";
import "./ShellPanel.css";

/** The operating system's own default shell, which is what a plain command prompt means to the person using it. */
export const shellNameFor = (os: Os): ShellName => (os === "mac" ? "zsh" : os === "linux" ? "bash" : "PowerShell");

const icon = (d: string) => (
  <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round">
    <path d={d} />
  </svg>
);
/** Also what the window announces when the shell panel's shell could not be started. */
export const SHELL_FAILED = "The shell didn't start.";
/** What the window announces when "Open as a session" failed. */
export const OPEN_AS_SESSION_FAILED = "Couldn't move the shell to the list.";
/** What the pane's Changes says while the panel's shell has no tab id yet. */
export const SHELL_STARTING = "The shell is still starting.";
const PROMPT = "M2 3.5L5 6L2 8.5M6.5 9h3.5";
/** An arrow leaving a box: the shell moves out into a session of its own. */
const POP_OUT = "M5.5 2.5h-3v7h7v-3M7.5 2.5h2v2M9.5 2.5L6 6";
const CHEVRON_DOWN = "M3 4.5L6 7.5L9 4.5";
const CHEVRON_UP = "M3 7.5L6 4.5L9 7.5";

export type ShellPanelProps = {
  /** The panel's whole height, from `shellLayout`. */
  height: number;
  /** The folder the scripted terminal plays in: the focused session's project. The header shows no folder. */
  cwd?: string;
  /** The operating system's shell, which the scripted terminal plays. */
  shellName?: ShellName;
  /** The running shell's profile name, for the header and its move button; "Sidebar Shell" until it is known. */
  headerName?: string;
  /** Header only. */
  collapsed?: boolean;
  /** The panel folded itself away because the list needed the room; the user did not ask for it. */
  auto?: boolean;
  os?: Os;
  setting?: TerminalThemeSetting;
  /** The live terminal, shown instead of the scripted one while the panel is open. */
  terminal?: ReactNode;
  /** The shell could not be started: the body says so, with a button that asks again. */
  failed?: boolean;
  onRetry?: () => void;
  /** There is no live shell to open (still starting, or failed): the button is there but does nothing. */
  openDisabled?: boolean;
  /** The toggle button: hide the panel, or show it again. */
  onToggle?: () => void;
  /** The "open as a session" button. */
  onOpenAsSession?: () => void;
};

/**
 * A plain command prompt in the sidebar, for the commands a person still runs by hand. It belongs to no agent: no vendor
 * stripe or accent, no prompt bar, and nothing typed here ever reaches a session. It can open as a session, and it can hide.
 */
export function ShellPanel({ height, cwd, shellName = "PowerShell", headerName = "Sidebar Shell", collapsed = false, auto = false, os = "windows", setting = "follow-app", terminal, failed = false, onRetry, openDisabled = false, onToggle, onOpenAsSession }: ShellPanelProps) {
  const keys = shortcutLabel(commandById("shell-panel").binding!, os);
  return (
    <section className="shell-panel" aria-label="Sidebar Shell" style={{ blockSize: height }} data-collapsed={collapsed || undefined} data-auto={(collapsed && auto) || undefined}>
      <header className="shell-panel__header">
        <span className="shell-panel__icon">{icon(PROMPT)}</span>
        <span className="shell-panel__name" dir="auto">
          {headerName}
        </span>
        <span className="shell-panel__spacer" />
        <button type="button" className="shell-panel__button" aria-label={`Move ${headerName} to the list`} title={`Move ${headerName} to the list`} aria-disabled={openDisabled || undefined} onClick={openDisabled ? undefined : onOpenAsSession}>
          {icon(POP_OUT)}
        </button>
        <button
          type="button"
          className="shell-panel__button"
          aria-label="Sidebar Shell"
          aria-expanded={!collapsed}
          title={`${collapsed ? "Show" : "Hide"} the shell (${keys})`}
          onClick={onToggle}
        >
          {icon(collapsed ? CHEVRON_UP : CHEVRON_DOWN)}
        </button>
      </header>
      {!collapsed &&
        (failed ? (
          <div className="shell-panel__failed">
            <p className="shell-panel__failed-text">{SHELL_FAILED}</p>
            <button type="button" className="shell-panel__retry" onClick={onRetry}>
              Try again
            </button>
          </div>
        ) : terminal !== undefined ? (
          <div className="shell-panel__terminal">{terminal}</div>
        ) : (
          <ScriptedTerminal setting={setting} label={`${shellName} terminal`} script={shellSession({ shell: shellName, cwd })} size={SHELL_SIZE} />
        ))}
    </section>
  );
}

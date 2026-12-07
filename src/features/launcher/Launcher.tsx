import { useEffect, useId, useLayoutEffect, useRef, useState, type CSSProperties, type FocusEvent, type KeyboardEvent, type ReactNode, type RefObject } from "react";
import { AgentMark } from "../../components/AgentMark/AgentMark";
import { AuxGlyph } from "../../components/StatusGlyph/StatusGlyph";
import { ADMIN_LABEL, ADMIN_MODE_REASON, BYPASS_ACK_TEXT, WAITING_FOR_ADMIN } from "../../lib/adminCopy";
import type { Os } from "../../lib/keymap";
import { tabbableIn } from "../../lib/focusGuard";
import { usePopupFocus } from "../../lib/usePopupFocus";
import { useCoverPage } from "../browser/pageCover";
import type { ConfirmScripts } from "../scripts/confirmScripts";
import { ScriptsTrust } from "../scripts/ScriptsTrust";
import { CommandList } from "../tasks/CommandList";
import { branchHint } from "../tasks/taskName";
import { headerDanger, modeLabel } from "../window/SessionHeader";
import type { FolderInfo } from "../../generated/FolderInfo";
import { filterProjects, highlight, projectLabel, type Project, type Range } from "./filter";
import { browseKey, folderEnter, folderRows, rowEnabled, type FolderRow, type PathCheck } from "./folderRows";
import {
  LAUNCH_AGENTS,
  LAUNCH_SHELLS,
  MODES,
  MAX_SESSION_NAME,
  PACES,
  adminChip,
  cleanName,
  defaultSessionName,
  launcherSentence,
  programById,
  rememberedNote,
  type LaunchProgram,
  type LaunchShell,
  type LauncherChoice,
  type Remembered,
} from "./launchChoice";
import { effectiveAgent, missingLine, type ShellOffer } from "./shellAgents";
import { effectiveMode, offeredMode } from "../modes/sessionModes";
import { adminKeyClaimed, backdropPress, chipLetter, escapeStep, exitDelay, focusLeftDrop, focusReturn, letterPick, listNavKeys, listToClose, menuPresence, nameKeyClaimed, openFor, opensDropdown, pressOutside, sheetHandoff, sheetRefocus, stepActive, type OpenList } from "./launcherKeys";
import { menuPlacement, roomAround } from "./menuPlacement";
import "./Launcher.css";
import "../sessions/CloseBar.css";

/** The confirm step for a task: waiting for the core's plan, the commands it will run, or why it cannot be made. */
export type TaskConfirm =
  | { state: "loading" }
  /** `commands` are the git commands exactly as the core will run them; `scripts` is what the repo's marshell.json adds, shown apart from them. */
  | { state: "ready"; commands: string[]; scripts?: ConfirmScripts }
  | { state: "refused"; reason: string };

export type LauncherView = {
  choice: LauncherChoice;
  /** Every folder the launcher knows, most recently used first; the chip and the sentence read from it. */
  projects: Project[];
  /** Non-null when the folder chip is open for typing; the listbox shows `filterProjects(query, projects)`. */
  query: string | null;
  /** What the core said about the typed path, shown as the first row; null or absent when the text only filters. */
  pathCheck?: PathCheck | null;
  /** The highlighted option of whichever list is open. */
  activeIndex: number;
  /** True while the shell chip's list is open. */
  shellsOpen?: boolean;
  /** True while the agent chip's list is open. */
  agentsOpen?: boolean;
  /** True while the mode chip's list is open. A locked mode chip (Administrator on) never opens. */
  modesOpen?: boolean;
  remembered?: Remembered;
  prompt?: string;
  /** The Administrator chip is on. Launcher state only: it is not part of `choice` and is never remembered. */
  elevated?: boolean;
  /** The administrator Bypass warning was explicitly acknowledged for this program. */
  bypassAcknowledged?: boolean;
  /** The task name field's text. The field shows while the worktree chip is on in a folder in git; without this it never shows. */
  taskName?: string;
  /** What was typed in the Name field; "" while untouched. */
  name?: string;
  /** What an empty Name means: the Task name while a task is made, else the name the core gives. Absent, the launcher works out the core's default. */
  namePlaceholder?: string;
  /** When set, the confirm view replaces the sentence, the lists and the prompt line. */
  confirm?: TaskConfirm;
};

type Props = {
  view: LauncherView;
  /** `pick: false` marks a letter typed in an open list: the choice moves, but nothing is settled yet, so focus must not move on. */
  onChange?: (patch: Partial<LauncherChoice>, how?: { pick: boolean }) => void;
  onQuery?: (q: string | null) => void;
  onPick?: (projectId: string) => void;
  /** The typed path exists: use that folder. */
  onUsePath?: (folder: FolderInfo) => void;
  /** Open the native folder picker (the Browse… row, or Ctrl+O in the folder field). */
  onBrowse?: () => void;
  onShells?: (open: boolean) => void;
  onAgents?: (open: boolean) => void;
  onModes?: (open: boolean) => void;
  onActive?: (index: number) => void;
  onPrompt?: (text: string) => void;
  onStart?: () => void;
  /** The Administrator chip was toggled (the chip, or Alt+A anywhere in the sheet). */
  onElevated?: (on: boolean) => void;
  onBypassAck?: (on: boolean) => void;
  onTaskName?: (text: string) => void;
  /** The Name field changed (Alt+N moves to it). */
  onName?: (text: string) => void;
  /** Create and start, in the confirm view. */
  onConfirm?: () => void;
  /** Back to the sentence, in the confirm view. */
  onBack?: () => void;
  /** The trust card's first button: allow this repo's scripts, then go on. */
  onAllow?: () => void;
  /** The trust card's second button: go on without the scripts. */
  onSkipScripts?: () => void;
  onClose?: () => void;
  /** False hides the pace chip (the live app, until pace has an effect); the mode chip always shows for an agent, and the worktree chip then shows only for a folder in git. Default true. */
  paceChip?: boolean;
  /** A create is in flight (not just the lists loading). With the Administrator chip on, the launcher then says it waits for approval. */
  pending?: boolean;
  /** The platform; the Administrator chip is available on Windows only. Default "windows". */
  os?: Os;
  /** What the shell chip lists. Defaults to `LAUNCH_SHELLS`. */
  shells?: LaunchShell[];
  /** The agents the agent chip can list. Defaults to `LAUNCH_AGENTS`. */
  agents?: LaunchProgram[];
  /** What the chosen shell offers (`offerFor`). Absent means every agent in `agents`. */
  offer?: ShellOffer;
  /** Why the core refused the launch, shown under Start. */
  error?: string;
  /** A launch is in flight: Start is disabled and keeps its label. In the confirm view it is the worktree being made. */
  busy?: boolean;
  /** The confirm view's one status line while busy: the worktree being made, then the program starting. Default "Creating the worktree…". */
  busyText?: string;
};

const PATH_VERB: Record<PathCheck["state"], string> = { found: "Use", missing: "No folder at", checking: "Checking", failed: "Couldn't check" };

const CONFIRM_TITLE = "Start a task in a new worktree";

const Marked = ({ text, ranges }: { text: string; ranges: Range[] }) => (
  <>
    {highlight(text, ranges).map((s, i) =>
      s.hit ? (
        <mark key={i} dir="auto">
          {s.text}
        </mark>
      ) : (
        <span key={i}>{s.text}</span>
      ),
    )}
  </>
);

const cycle = <T,>(all: T[], now: T) => all[(all.indexOf(now) + 1) % all.length]!;

/** The system's setting or the app's own switch (the same two reads as `window/motion.ts`); read when a dropdown closes. Without a window nothing animates. */
function prefersReducedMotion(): boolean {
  if (typeof window === "undefined" || typeof document === "undefined") return true;
  return window.matchMedia("(prefers-reduced-motion: reduce)").matches || document.documentElement.dataset.motion === "reduce";
}

/** One row of a chip's dropdown: what it shows, whether it is the chip's current choice, and what taking it does. */
type DropOption = { key: string; label: ReactNode; mark: ReactNode; current: boolean; pick: () => void };

/**
 * The launcher sheet (docs/PLAN.md "Launch a session"): one sentence of chips and a prompt line. Tab moves between the
 * chips, typing in the folder chip filters folders, letters pick values, Enter starts. The first chip picks the shell and the
 * second the agent that shell offers, or Just the shell, which is a plain terminal with no mode or pace chip and no prompt line
 * (it can still run in a worktree). The prompt line is set like the one in every pane (a flat command line), in the vendor's colour for an
 * agent. Presentational: the parent owns the state.
 */
export function Launcher({ view, onChange, onQuery, onPick, onUsePath, onBrowse, onShells, onAgents, onModes, onActive, onPrompt, onStart, onElevated, onBypassAck, onTaskName, onName, onConfirm, onBack, onAllow, onSkipScripts, onClose, paceChip = true, os = "windows", pending = false, shells = LAUNCH_SHELLS, agents = LAUNCH_AGENTS, offer: offerProp, error, busy = false, busyText = "Creating the worktree…" }: Props) {
  const { choice, projects, query, activeIndex, remembered, taskName, confirm } = view;
  const project = projects.find((p) => p.id === choice.projectId);
  const offer: ShellOffer = offerProp ?? { state: "ready", offered: agents, missing: [] };
  const shell: LaunchShell = shells.find((x) => x.id === choice.shell) ?? shells[0] ?? { id: choice.shell, label: "…", kind: "program", family: "posix" };
  // The agent list: every agent while the shell is being asked, none once it could not be reached, else what it offers. Just the shell is always row 0.
  const listed = offer.state === "ready" ? offer.offered : offer.state === "checking" ? agents : [];
  const agentId = effectiveAgent(choice, offer);
  const program = agentId === null ? undefined : programById(agentId, agents);
  const agentRun = program !== undefined;
  const checking = offer.state === "checking";
  const cmdShell = shell.family === "cmd";
  // A worktree needs git: without the pace chip the chip is offered only for a folder that has a branch. Any program can use one.
  const inGit = project?.branch !== undefined;
  const showWorktree = paceChip || inGit;
  const showTask = showWorktree && choice.worktree && inGit && taskName !== undefined;
  // The modes this agent offers; none means no mode chip. The chosen mode shown is one of them.
  const modes = program?.modes ?? MODES;
  const admin = adminChip(view.elevated, os, program?.adminUnavailable);
  // Administrator starts request Manual and lock the chip; an agent's own setting may still make that Bypass.
  const modeLocked = admin.on && agentRun;
  const pickedMode = modeLocked ? "manual" : (offeredMode(program?.modes, choice.mode) ?? choice.mode);
  const mode = effectiveMode(pickedMode, program?.skipsAll !== undefined);
  const settingBypass = program?.skipsAll;
  const needsAck = admin.on && agentRun && (mode === "bypass" || program?.adminSetupFailed === true);
  // While the shell is asked, only an agent waits: it may be one the shell lacks. Just the shell always starts.
  const canStart = !busy && !(checking && agentRun) && !(admin.on && program?.adminSetupPending) && (!needsAck || view.bypassAcknowledged === true);
  const namePlaceholder = view.namePlaceholder ?? defaultSessionName(agentId, agents, shell);
  const nameField = useRef<HTMLInputElement>(null);
  const start = () => {
    if (canStart) onStart?.();
  };
  const note = agentRun && !modeLocked ? rememberedNote(project?.name ?? "this folder", remembered, program?.modes) : null;
  const folderOpen = query !== null;
  const shellsOpen = !folderOpen && view.shellsOpen === true;
  const agentsOpen = !folderOpen && !shellsOpen && view.agentsOpen === true;
  // A locked mode chip (Administrator on) has nothing to choose, so it never opens.
  const modesOpen = !folderOpen && !shellsOpen && !agentsOpen && view.modesOpen === true && agentRun && modes.length > 0 && !modeLocked;
  const options = folderOpen ? filterProjects(query, projects) : [];
  const rows = folderOpen ? folderRows(view.pathCheck ?? null, options) : [];
  const listSize = shellsOpen ? shells.length : agentsOpen ? listed.length + 1 : modesOpen ? modes.length : rows.length;
  const agentLabels = ["Just the shell", ...listed.map((p) => p.label)];
  const agentIndex = agentId === null ? 0 : listed.findIndex((p) => p.id === agentId) + 1;
  const pickAgent = (i: number, pick = true) => onChange?.({ agent: i <= 0 ? null : (listed[i - 1]?.id ?? null) }, { pick });
  const missing = offer.state === "ready" ? missingLine(shell.label, offer.missing) : null;
  // A row's click and Enter do the same; a row that can't be taken does nothing.
  const takeRow = (row: FolderRow | undefined) => {
    const act = folderEnter(row);
    if (act?.kind === "pick") onPick?.(act.id);
    else if (act?.kind === "use") onUsePath?.(act.folder);
    else if (act?.kind === "browse") onBrowse?.();
  };
  // Ids belong to one launcher (the review page shows many at once).
  const uid = useId();
  const id = (name: string) => `${uid}-${name}`;
  // Focus stays on a chip while its list is open (aria-activedescendant), so a note is read only through the chip it is about.
  // The note is about a first prompt Command Prompt can't pass: an agent that takes none (a recognised harness) has nothing to say.
  const cmdNote = agentRun && cmdShell && !program?.noFirst;
  const notes = (...shown: [boolean, string][]) => shown.filter(([on]) => on).map(([, name]) => id(name)).join(" ") || undefined;
  const agentNotes = notes([checking, "checking"], [offer.state === "unreached", "unreached"], [agentsOpen && missing !== null, "missing"], [cmdNote, "cmd-note"]);
  const toggleAdmin = () => {
    if (admin.enabled) onElevated?.(!admin.on);
  };

  // The chips, so a dropdown that closes can hand the focus back to its own chip (the effect after `closeList`).
  const folderChip = useRef<HTMLButtonElement>(null);
  const shellChip = useRef<HTMLButtonElement>(null);
  const agentChip = useRef<HTMLButtonElement>(null);
  const modeChip = useRef<HTMLButtonElement>(null);
  const chipOf: Record<OpenList, RefObject<HTMLButtonElement | null>> = { folder: folderChip, shells: shellChip, agents: agentChip, modes: modeChip };
  // The open dropdown, and the one still drawn while it shrinks back into its chip. The folder's rows are kept for that shrink: closing the field empties `rows`.
  const openNow = listToClose({ folderOpen, shellsOpen, agentsOpen, modesOpen });
  const [lastOpen, setLastOpen] = useState<OpenList | null>(openNow);
  const { shown, closing } = menuPresence(openNow, lastOpen, prefersReducedMotion());
  const heldRows = useRef<FolderRow[]>([]);
  if (folderOpen) heldRows.current = rows;
  const shownRows = folderOpen ? rows : heldRows.current;
  useEffect(() => {
    if (openNow !== null) {
      setLastOpen(openNow);
      return;
    }
    const timer = setTimeout(() => setLastOpen(null), exitDelay(prefersReducedMotion()));
    return () => clearTimeout(timer);
  }, [openNow]);
  // Where the open dropdown goes and how tall it may be (`menuPlacement`): measured before paint each time one opens or its rows change, and kept while it shrinks back.
  const [placement, setPlacement] = useState<{ kind: OpenList; side: "up" | "down"; room: number } | null>(null);
  useLayoutEffect(() => {
    const at = sheet.current;
    if (openNow === null || at === null) return;
    const drop = at.querySelector(".launcher__drop[data-open]");
    const launcher = at.closest(".launcher");
    if (drop === null || launcher === null) return;
    const needed = drop.querySelector(".launcher__programs, .launcher__list")?.scrollHeight ?? 0;
    const next = { kind: openNow, ...menuPlacement({ ...roomAround(drop.getBoundingClientRect(), launcher.getBoundingClientRect()), needed }) };
    setPlacement((p) => (p !== null && p.kind === next.kind && p.side === next.side && p.room === next.room ? p : next));
    // eslint-disable-next-line react-hooks/exhaustive-deps -- `sheet` is a ref; the rows' count is what changes a list's height
  }, [openNow, listSize]);
  const placed = placement !== null && placement.kind === shown ? placement : null;
  const placeProps = { "data-side": placed?.side === "down" ? "down" : undefined, style: placed === null ? undefined : ({ "--menu-room": `${placed.room}px` } as CSSProperties) };
  const shellIndex = shells.findIndex((x) => x.id === shell.id);
  const modeIndex = modes.indexOf(pickedMode);
  // A dropdown's rows, as the shell, agent and mode chips draw them (the folder's are its own).
  const shellOptions: DropOption[] = shells.map((x) => ({
    key: x.id,
    label: x.label,
    mark: <AgentMark agent={x.kind} size={16} />,
    current: x.id === shell.id,
    pick: () => {
      onChange?.({ shell: x.id });
      onShells?.(false);
    },
  }));
  const agentOptions: DropOption[] = [null, ...listed].map((p, i) => ({
    key: p === null ? "none" : p.id,
    label: p === null ? "Just the shell" : p.label,
    mark: <AgentMark agent={p === null ? shell.kind : p.kind} size={16} />,
    current: i === agentIndex,
    pick: () => {
      pickAgent(i);
      onAgents?.(false);
    },
  }));
  const modeOptions: DropOption[] = modes.map((m, i) => ({
    key: m,
    label: modeLabel(m),
    mark: headerDanger(m) ? <span className="launcher__risk">{"⚠"}</span> : null,
    current: i === modeIndex,
    pick: () => {
      onChange?.({ mode: m });
      onModes?.(false);
    },
  }));

  // A letter picks the choice; on an open dropdown the active row follows it (`letterPick`).
  const letter = (labels: string[], current: number, key: string, set: (i: number, pick: boolean) => void, open: boolean) => {
    const hit = letterPick(labels, current, key, open);
    if (hit === null) return;
    set(hit.choose, hit.pick);
    if (hit.active !== null) onActive?.(hit.active);
  };

  // The confirm view: Enter on the default creates. Focus stays on Create (it is aria-disabled, never `disabled`, while the plan
  // or the launch is pending, so it keeps focus and an Enter or key repeat does nothing); only a refusal moves it to Back.
  const createButton = useRef<HTMLButtonElement>(null);
  const backButton = useRef<HTMLButtonElement>(null);
  const confirmState = confirm?.state;
  // A repo's scripts waiting for a yes: its card replaces Create and start, and focus goes to its heading, so Enter cannot allow by reflex.
  const scripts = confirm?.state === "ready" ? confirm.scripts : undefined;
  const asking = scripts?.kind === "ask" ? scripts : undefined;
  const askKey = asking === undefined ? "" : asking.only ? "only" : "ask";
  const trustHeading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    if (confirmState === undefined) return;
    if (askKey !== "") trustHeading.current?.focus();
    else (confirmState === "refused" ? backButton.current : createButton.current)?.focus();
  }, [confirmState, askKey]);
  const canCreate = confirm?.state === "ready" && !busy && asking === undefined;
  const create = () => {
    if (canCreate) onConfirm?.();
  };
  const back = () => {
    // Once the task exists, going back would leave a worktree with no session: the card's two buttons are the only ways on.
    if (!busy && asking?.only !== true) onBack?.();
  };

  // The prompt line is missing in the confirm view and for a program with no first command; then the first control is the way back.
  const sheet = useRef<HTMLDivElement>(null);
  useCoverPage();
  usePopupFocus(sheet, () => sheet.current?.querySelector<HTMLElement>(".launcher__prompt") ?? (sheet.current ? tabbableIn(sheet.current)[0] : null));

  // The prompt line, as drawn below: an agent that takes a first prompt, outside Command Prompt and the confirm view.
  const promptShown = !confirm && agentRun && !cmdShell && !program?.noFirst;
  useEffect(() => {
    const at = sheet.current;
    const to = sheetHandoff({ onSheet: at !== null && document.activeElement === at, prompt: promptShown, canStart });
    if (to) at?.querySelector<HTMLElement>(to === "prompt" ? ".launcher__prompt" : ".launcher__start")?.focus();
  }, [promptShown, canStart]);

  const closeList = (open: OpenList) => {
    if (open === "folder") onQuery?.(null);
    else if (open === "shells") onShells?.(false);
    else if (open === "agents") onAgents?.(false);
    else onModes?.(false);
  };

  // Esc, a pick or a press outside closes a dropdown: focus must not fall to the page (the folder field is swapped for its button), or Esc and Enter go dead.
  const wasOpen = useRef(openNow);
  useEffect(() => {
    const active = document.activeElement;
    const nowhere = active === null || active === document.body || active === sheet.current;
    const back = focusReturn(wasOpen.current, openNow, nowhere);
    wasOpen.current = openNow;
    if (back !== null) chipOf[back].current?.focus();
    // eslint-disable-next-line react-hooks/exhaustive-deps -- the chips are refs
  }, [openNow]);

  // A press outside the open dropdown (its chip and its menu) closes it without picking. The dimmed window's own press is Esc already (`backdropPress`).
  const closeOpen = useRef(closeList);
  closeOpen.current = closeList;
  useEffect(() => {
    if (openNow === null) return;
    const press = (e: MouseEvent) => {
      if (e.button !== 0 || (e.target instanceof Element && e.target.closest(".launcher__backdrop") !== null)) return;
      if (pressOutside(e.target, sheet.current?.querySelector(".launcher__drop[data-open]") ?? null)) closeOpen.current(openNow);
    };
    document.addEventListener("mousedown", press);
    return () => document.removeEventListener("mousedown", press);
  }, [openNow]);

  // The highlighted option stays in view when a dropdown is short of room and scrolls.
  useEffect(() => {
    sheet.current?.querySelector('.launcher__menu [role="option"][data-active]')?.scrollIntoView({ block: "nearest" });
  }, [activeIndex, openNow]);
  // Tab out of the open dropdown closes it (focus that lands on another control), so it is never left open under that control.
  const dropBlur = (kind: OpenList) => (e: FocusEvent<HTMLDivElement>) => {
    if (openNow === kind && focusLeftDrop(e.relatedTarget, e.currentTarget)) closeList(kind);
  };
  const escape = () => {
    const step = escapeStep({ confirm: confirm !== undefined, open: listToClose({ folderOpen, shellsOpen, agentsOpen, modesOpen }) });
    if (step === "back") back();
    else if (step === "close") onClose?.();
    else closeList(step);
  };

  const onSheetKey = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "Escape") {
      e.preventDefault();
      escape();
      return;
    }
    if (confirm) {
      if (e.key === "Enter" && !e.shiftKey && (e.target as HTMLElement).closest("button") === null) {
        e.preventDefault();
        create();
      }
      return;
    }
    // A key from another control (Tab left the dropdown open) is that control's own, not the list's.
    const open = openFor(openNow, e.target, sheet.current?.querySelector(".launcher__drop[data-open]") ?? null);
    if (nameKeyClaimed(e, os)) {
      e.preventDefault();
      if (open !== null) closeList(open);
      nameField.current?.focus();
      return;
    }
    if (adminKeyClaimed(e, admin.enabled)) {
      e.preventDefault();
      // A dropdown left open would come back as it was once Administrator is off again (the mode chip's, locked while it is on).
      if (open !== null) closeList(open);
      toggleAdmin();
      return;
    }
    const listOpen = open !== null;
    if (folderOpen && browseKey(e)) {
      e.preventDefault();
      onBrowse?.();
      return;
    }
    if (listOpen && listSize > 0 && listNavKeys(open).includes(e.key)) {
      e.preventDefault();
      onActive?.(stepActive(activeIndex, e.key, listSize));
      return;
    }
    if (e.key !== "Enter" || e.shiftKey) return;
    const onButton = (e.target as HTMLElement).closest("button") !== null;
    if (listOpen) {
      e.preventDefault();
      if (shellsOpen) {
        const s = shells[activeIndex];
        if (s) onChange?.({ shell: s.id });
        onShells?.(false);
      } else if (agentsOpen) {
        pickAgent(activeIndex);
        onAgents?.(false);
      } else if (modesOpen) {
        const m = modes[activeIndex];
        if (m) onChange?.({ mode: m });
        onModes?.(false);
      } else {
        takeRow(rows[activeIndex]);
      }
    } else if (!onButton) {
      e.preventDefault();
      start();
    }
  };

  // A chip's keys: Alt+Down opens its dropdown (Enter and Space do, through the click), a letter picks a value.
  const chipKeys = (labels: string[], current: number, set: (i: number, pick: boolean) => void, drop?: { open: boolean; show: () => void }) => (e: KeyboardEvent<HTMLButtonElement>) => {
    if (drop && opensDropdown(e, drop.open)) {
      e.preventDefault();
      drop.show();
      return;
    }
    const key = chipLetter(e);
    if (key !== null) letter(labels, current, key, set, drop?.open === true);
  };

  // A dropdown, grown from its chip: a press on a row never takes the focus off the chip, which keeps the keyboard.
  const menu = (kind: "shells" | "agents" | "modes", name: string, label: string, rowId: string, rows: DropOption[]) => (
    <div className="launcher__menu" {...placeProps} data-closing={(closing && shown === kind) || undefined} aria-hidden={(closing && shown === kind) || undefined} onMouseDown={(e) => e.preventDefault()}>
      <div className="launcher__programs" id={id(name)} role={closing ? undefined : "listbox"} aria-label={closing ? undefined : label}>
        <div className="launcher__choices">
          {rows.map((o, i) => (
            <div
              key={o.key}
              id={id(`${rowId}-${i}`)}
              role="option"
              aria-selected={o.current}
              className="launcher__program"
              data-active={i === activeIndex || undefined}
              data-current={o.current || undefined}
              onClick={o.pick}
            >
              {o.mark !== null && (
                <span aria-hidden="true" className="launcher__mark">
                  {o.mark}
                </span>
              )}
              {o.label}
            </div>
          ))}
        </div>
      </div>
    </div>
  );

  const folderClosing = closing && shown === "folder";
  const folderMenu = (
    <div className="launcher__menu" {...placeProps} data-closing={folderClosing || undefined} aria-hidden={folderClosing || undefined} onMouseDown={(e) => e.preventDefault()}>
      <ul className="launcher__list" id={id("list")} role={folderClosing ? undefined : "listbox"} aria-label={folderClosing ? undefined : "Folders"}>
        {shownRows.map((row, i) => (
          <li
            key={row.kind === "project" ? row.hit.item.id : row.kind}
            id={id(`opt-${i}`)}
            role="option"
            aria-selected={row.kind === "project" && row.hit.item.id === choice.projectId}
            aria-disabled={rowEnabled(row) ? undefined : true}
            className="launcher__opt"
            data-active={i === activeIndex || undefined}
            onClick={() => takeRow(row)}
          >
            {row.kind === "project" && (
              <>
                <span className="launcher__opt-name" dir="auto">
                  <Marked text={projectLabel(row.hit.item)} ranges={row.hit.ranges} />
                </span>
                <span className="launcher__opt-path" dir="auto">
                  {row.hit.item.path}
                </span>
              </>
            )}
            {row.kind === "path" && (
              <>
                <span className="launcher__opt-name" dir="auto">
                  {PATH_VERB[row.check.state]}
                </span>{" "}
                <span className="launcher__opt-path" dir="auto">
                  {row.check.path}
                  {row.check.state === "checking" ? "…" : ""}
                </span>
              </>
            )}
            {row.kind === "browse" && (
              <>
                <span className="launcher__opt-name">Browse…</span>
                <kbd>Ctrl+O</kbd>
              </>
            )}
          </li>
        ))}
      </ul>
    </div>
  );

  return (
    <div className="launcher" data-open={folderOpen || shellsOpen || agentsOpen || modesOpen || undefined}>
      {/* A press on the dimmed window is Esc, as in the palette. */}
      <div
        className="launcher__backdrop"
        onMouseDown={(e) => backdropPress(e, busy, escape)}
      />
      <div
        ref={sheet}
        className="launcher__sheet"
        role="dialog"
        aria-modal="true"
        aria-label={confirm ? CONFIRM_TITLE : "New terminal"}
        aria-describedby={id("desc")}
        tabIndex={-1}
        onFocus={(e) => sheetRefocus(e.target, e.currentTarget, e.relatedTarget as HTMLElement | null)?.focus()}
        data-agent={program?.kind}
        data-manual={!agentRun || undefined}
        onKeyDown={onSheetKey}
      >
        {confirm ? (
          <>
            <h2 className="launcher__title">{CONFIRM_TITLE}</h2>
            {confirm.state === "loading" && (
              <p className="launcher__pending">Checking the folder…</p>
            )}
            {confirm.state === "refused" && (
              <p className="launcher__error" role="alert">
                {confirm.reason}
              </p>
            )}
            {asking && <ScriptsTrust scripts={asking.scripts} allowLabel={asking.allowLabel} cancelLabel={asking.cancelLabel} busy={busy} headingRef={trustHeading} onAllow={() => onAllow?.()} onCancel={() => onSkipScripts?.()} />}
            {confirm.state === "ready" && asking?.only !== true && (
              <>
                <p className="launcher__lede">Marshell will run these commands, then start {program?.label ?? shell.label} in the new folder.</p>
                <CommandList commands={scripts?.kind === "setup" ? [...confirm.commands, `setup: ${scripts.script}`] : confirm.commands} />
                {scripts?.kind === "problem" && (
                  <p className="launcher__error" dir="auto">
                    {scripts.text}
                  </p>
                )}
              </>
            )}
            {busy && (
              <p className="launcher__pending" role="status">
                {busyText}
              </p>
            )}
            {asking?.only !== true && (
              <div className="launcher__actions">
                {asking === undefined && (
                  <button ref={createButton} type="button" className="launcher__start" aria-disabled={!canCreate || undefined} onClick={create}>
                    Create and start
                  </button>
                )}
                <button ref={backButton} type="button" className="launcher__back" aria-disabled={busy || undefined} onClick={back}>
                  Back
                </button>
                <span className="launcher__hint">
                  {asking === undefined && (
                    <>
                      <kbd>Enter</kbd> creates {"·"}{" "}
                    </>
                  )}
                  <kbd>Esc</kbd> goes back
                </span>
              </div>
            )}
          </>
        ) : (
          <>
            <div className="launcher__sentence">
              <div className="launcher__drop" data-open={shellsOpen || undefined} onBlur={dropBlur("shells")}>
                <button
                  ref={shellChip}
                  type="button"
                  className="launcher__chip"
                  role="combobox"
                  aria-label={`Shell: ${shell.label}`}
                  aria-haspopup="listbox"
                  aria-expanded={shellsOpen}
                  aria-controls={shellsOpen ? id("shells") : undefined}
                  aria-activedescendant={shellsOpen ? id(`shell-${activeIndex}`) : undefined}
                  aria-describedby={notes([cmdNote, "cmd-note"])}
                  onClick={(e) => {
                    e.currentTarget.focus();
                    onShells?.(!shellsOpen);
                  }}
                  onKeyDown={chipKeys(
                    shells.map((x) => x.label),
                    shellIndex,
                    (i, pick) => onChange?.({ shell: shells[i]!.id }, { pick }),
                    { open: shellsOpen, show: () => onShells?.(true) },
                  )}
                >
                  <span aria-hidden="true" className="launcher__mark">
                    <AgentMark agent={shell.kind} size={12} />
                  </span>
                  {shell.label}
                </button>
                {shown === "shells" && menu("shells", "shells", "Shells", "shell", shellOptions)}
              </div>
              <span>{agentRun ? " running " : " with "}</span>
              <div className="launcher__drop" data-open={agentsOpen || undefined} onBlur={dropBlur("agents")}>
                <button
                  ref={agentChip}
                  type="button"
                  className="launcher__chip"
                  role="combobox"
                  aria-label={`Agent: ${program?.label ?? "none"}`}
                  aria-haspopup="listbox"
                  aria-expanded={agentsOpen}
                  aria-controls={agentsOpen ? id("agents") : undefined}
                  aria-activedescendant={agentsOpen ? id(`agent-${activeIndex}`) : undefined}
                  aria-describedby={agentNotes}
                  onClick={(e) => {
                    e.currentTarget.focus();
                    onAgents?.(!agentsOpen);
                  }}
                  onKeyDown={chipKeys(agentLabels, agentIndex, pickAgent, { open: agentsOpen, show: () => onAgents?.(true) })}
                >
                  <span aria-hidden="true" className="launcher__mark">
                    <AgentMark agent={program?.kind ?? shell.kind} size={12} />
                  </span>
                  {program?.label ?? "no agent"}
                </button>
                {shown === "agents" && menu("agents", "agents", `Agents in ${shell.label}`, "agent", agentOptions)}
              </div>
              <span> in </span>
              <div className="launcher__drop" data-open={folderOpen || undefined} onBlur={dropBlur("folder")}>
              {folderOpen ? (
                <input
                  className="launcher__input"
                  role="combobox"
                  aria-expanded={rows.length > 0}
                  aria-controls={rows.length > 0 ? id("list") : undefined}
                  aria-activedescendant={rows.length > 0 ? id(`opt-${activeIndex}`) : undefined}
                  aria-label="Folder"
                  value={query}
                  onChange={(e) => onQuery?.(e.target.value)}
                  autoFocus
                />
              ) : (
                <button
                  ref={folderChip}
                  type="button"
                  className="launcher__chip"
                  aria-haspopup="listbox"
                  aria-expanded="false"
                  onClick={() => onQuery?.("")}
                  onKeyDown={(e) => {
                    if (opensDropdown(e, false)) {
                      e.preventDefault();
                      onQuery?.("");
                    }
                  }}
                >
                  {project ? projectLabel(project) : "Choose a folder"}
                </button>
              )}
              {shown === "folder" && shownRows.length > 0 && folderMenu}
              </div>
              {agentRun && modes.length > 0 && (
                <>
                  <span> {"·"} </span>
                  <div className="launcher__drop" data-open={modesOpen || undefined} onBlur={dropBlur("modes")}>
                    <button
                      ref={modeChip}
                      type="button"
                      className="launcher__chip"
                      role="combobox"
                      aria-label={`Mode: ${modeLabel(mode)}`}
                      aria-haspopup="listbox"
                      aria-expanded={modesOpen}
                      aria-controls={modesOpen ? id("modes") : undefined}
                      aria-activedescendant={modesOpen ? id(`mode-${activeIndex}`) : undefined}
                      aria-disabled={modeLocked || undefined}
                      aria-describedby={modeLocked ? id("admin-mode") : undefined}
                      onClick={(e) => {
                        if (modeLocked) return;
                        e.currentTarget.focus();
                        onModes?.(!modesOpen);
                      }}
                      onKeyDown={modeLocked ? undefined : chipKeys(modes, modeIndex, (i, pick) => onChange?.({ mode: modes[i]! }, { pick }), { open: modesOpen, show: () => onModes?.(true) })}
                    >
                      {headerDanger(mode) && (
                        <span className="launcher__risk" aria-hidden="true">
                          {"⚠ "}
                        </span>
                      )}
                      {modeLabel(mode)}
                    </button>
                    {shown === "modes" && menu("modes", "modes", "Modes", "mode", modeOptions)}
                  </div>
                </>
              )}
              {agentRun && paceChip && (
                <>
                  <span> {"·"} </span>
                  <button
                    type="button"
                    className="launcher__chip"
                    aria-label={`Pace: ${choice.pace}`}
                    onClick={() => onChange?.({ pace: cycle(PACES, choice.pace) })}
                    onKeyDown={chipKeys(PACES, PACES.indexOf(choice.pace), (i) => onChange?.({ pace: PACES[i]! }))}
                  >
                    {choice.pace}
                  </button>
                </>
              )}
              {showWorktree && (
                <>
                  <span> {"·"} </span>
                  <button type="button" className="launcher__chip" role="checkbox" aria-checked={choice.worktree} onClick={() => onChange?.({ worktree: !choice.worktree })}>
                    <span className="launcher__box" aria-hidden="true" data-checked={choice.worktree || undefined} />
                    worktree
                  </button>
                </>
              )}
              <span> {"·"} </span>
              <button
                type="button"
                className="launcher__chip"
                role="checkbox"
                aria-checked={admin.on}
                aria-disabled={admin.enabled ? undefined : true}
                aria-describedby={admin.enabled ? undefined : id("admin-off")}
                aria-keyshortcuts={admin.enabled ? "Alt+A" : undefined}
                onClick={toggleAdmin}
              >
                <span className="launcher__box" aria-hidden="true" data-checked={admin.on || undefined} />
                {admin.on && (
                  <span aria-hidden="true" className="launcher__shield">
                    <AuxGlyph kind="elevated" />
                  </span>
                )}
                {ADMIN_LABEL}
              </button>
            </div>

            {!admin.enabled && (
              <p className="launcher__reason" id={id("admin-off")}>
                {admin.reason}
              </p>
            )}
            {modeLocked && (
              <p className="launcher__reason" id={id("admin-mode")}>
                {program?.adminSetupFailed ? "Marshell couldn't read Antigravity's settings, so it may skip every prompt." : program?.skipsAll ? `${program.label} runs as Bypass because its own ${program.skipsAll.setting} setting skips every prompt.` : ADMIN_MODE_REASON}
              </p>
            )}

            {settingBypass && !modeLocked && <p className="launcher__reason">{program?.label} runs as Bypass because its own {settingBypass.setting} setting skips every prompt.</p>}
            {admin.on && program?.adminSetupPending && <p className="launcher__reason">Checking Antigravity's settings…</p>}

            {/* Outside the listbox: only options may live inside one. */}
            {agentsOpen && missing !== null && (
              <p className="launcher__reason" id={id("missing")}>
                {missing}
              </p>
            )}

            {checking && (
              <p className="launcher__reason" id={id("checking")}>
                Checking which agents {shell.label} has…
              </p>
            )}
            {offer.state === "unreached" && (
              <p className="launcher__reason" id={id("unreached")}>
                Marshell couldn't reach {shell.label}, so only the shell is offered.
              </p>
            )}

            {folderOpen && options.length === 0 && !view.pathCheck && (
              // Outside the listbox: only options may live inside one.
              <p className="launcher__empty" role="status">
                No folder matches {"“"}
                {query}
                {"”"}
              </p>
            )}
            {note && !folderOpen && !shellsOpen && !agentsOpen && !modesOpen && <p className="launcher__note">{note}</p>}

            {cmdNote && (
              <p className="launcher__reason" id={id("cmd-note")}>
                Command Prompt can't pass a first prompt. Type it once {program?.label} starts.
              </p>
            )}
            {agentRun && !cmdShell && !program?.noFirst && (
              <div className="launcher__line">
                {/* A drawn chevron, as in the prompt line: a drawing needs 3:1, a text glyph would need 4.5:1 in the vendor colour. */}
                <svg className="launcher__glyph" width="12" height="16" viewBox="0 0 12 16" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                  <path d="M3.5 3.5L8.5 8l-5 4.5" />
                </svg>
                <textarea
                  className="launcher__prompt"
                  aria-label="First prompt (optional)"
                  placeholder={program?.first}
                  rows={2}
                  defaultValue={view.prompt}
                  onChange={(e) => onPrompt?.(e.target.value)}
                />
              </div>
            )}

            {showTask && (
              <div className="launcher__task">
                <label className="launcher__task-label" htmlFor={id("task")}>
                  Task name
                </label>
                <input
                  id={id("task")}
                  className="launcher__task-input"
                  type="text"
                  value={taskName}
                  spellCheck={false}
                  autoComplete="off"
                  aria-describedby={id("task-hint")}
                  onChange={(e) => onTaskName?.(e.target.value)}
                />
                <p className="launcher__task-hint" id={id("task-hint")}>
                  {branchHint(taskName)}
                </p>
              </div>
            )}

            {needsAck && (
              <label className="close-bar__ack" htmlFor={id("bypass-ack")}>
                <input id={id("bypass-ack")} type="checkbox" checked={view.bypassAcknowledged === true} onChange={(e) => onBypassAck?.(e.target.checked)} />
                <span>{BYPASS_ACK_TEXT}</span>
              </label>
            )}

            <footer className="launcher__footer">
              <span className="launcher__hint">
                <kbd>Tab</kbd> moves between choices {"·"} type a letter to pick {"·"} <kbd>Esc</kbd> closes
              </span>
              <span className="launcher__go">
                <span className="launcher__name">
                  <label className="launcher__name-label" htmlFor={id("name")}>
                    Name
                  </label>
                  <input
                    id={id("name")}
                    ref={nameField}
                    className="launcher__name-input"
                    type="text"
                    value={view.name ?? ""}
                    placeholder={namePlaceholder}
                    maxLength={MAX_SESSION_NAME}
                    spellCheck={false}
                    autoComplete="off"
                    {...(os === "mac" ? {} : { "aria-keyshortcuts": "Alt+N" })}
                    onChange={(e) => onName?.(cleanName(e.target.value))}
                  />
                </span>
                <button type="button" className="launcher__start" disabled={!canStart} onClick={start}>
                  Start <kbd>Enter</kbd>
                </button>
                {pending && admin.on && !confirm && (
                  <span className="launcher__pending" role="status">
                    {WAITING_FOR_ADMIN}
                  </span>
                )}
              </span>
            </footer>
          </>
        )}
        {error && (
          <p className="launcher__error" role="alert">
            {error}
          </p>
        )}
        <p className="launcher__sr" id={id("desc")}>
          {launcherSentence({ ...choice, agent: agentId, mode }, projects, agents, admin.on, shells)}
        </p>
      </div>
    </div>
  );
}

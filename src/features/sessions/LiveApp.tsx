import { useCallback, useEffect, useLayoutEffect, useMemo, useReducer, useRef, useState, useSyncExternalStore } from "react";
import type { ComponentProps } from "react";
import { flushSync } from "react-dom";
import type { SessionInfo } from "../../generated/SessionInfo";
import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import type { CreateSessionRequest } from "../../generated/CreateSessionRequest";
import type { CreateSessionResponse } from "../../generated/CreateSessionResponse";
import type { RepoScripts } from "../../generated/RepoScripts";
import type { Endpoint } from "../../generated/Endpoint";
import type { PaneOpenDone } from "../../generated/PaneOpenDone";
import type { Task } from "../../generated/Task";
import type { TaskChanges } from "../../generated/TaskChanges";
import { ApiError } from "../../lib/api/client";
import { sessions } from "../../lib/api/sessions";
import { allowScripts, getScripts, runScript } from "../../lib/api/scripts";
import { readyPending, type PendingSetup } from "../scripts/afterSetup";
import { runControl } from "../scripts/confirmScripts";
import { heldFor, reread, type HeldScripts } from "../scripts/heldScripts";
import { afterReread, askOnRunFailure } from "../scripts/runRetry";
import { ScriptsTrustDialog } from "../scripts/ScriptsTrustDialog";
import { decideAs, release } from "../../lib/api/permissions";
import { createSession } from "../../lib/api/elevated";
import { peek as peekScreen } from "../../lib/api/peek";
import { decisionFor, laneEntries } from "../approval/fromCore";
import { LiveCard, useCards, type Answer } from "../approval/LiveCard";
import { LiveDepartures } from "../departures/LiveDepartures";
import type { ApprovalRequest } from "../approval/types";
import { close as closeWindow, minimize as minimizeWindow, onMaximizedChange, toggleMaximize } from "../../lib/window/appWindow";
import { addFailure, clipboardText, deliveryFor, noticeFor, type Delivery } from "../regions/deliver";
import { regionText } from "../regions/region";
import { pasteAttachment, pastePaths, saveAttachment } from "../regions/regionsApi";
import { pasteNotice } from "../regions/pasteNotice";
import type { SkippedPath } from "../../generated/SkippedPath";
import { toPng } from "../regions/imagePaste";
import { CAPTURE_CANCELLED_NOTICE, CAPTURE_WAIT_NOTICE, cancelCapture, captureFailure, captureRefusal, captureScreenRegion, readClipboardImage, watchFocusCancel } from "../capture/capture";
import { deliveryTo, type DropTarget } from "../drop/dropTarget";
import { useFileDrop } from "../drop/useFileDrop";
import { statFile } from "../preview/previewApi";
import { forgetFileList } from "../preview/quickFiles";
import { copiesOnlyOf, pickerStartOf, placeKeyOf, placeMoved, scriptsDirOf, startDirOf, typedAgentOf, type StartDir } from "../pane/place";
import { inMenu } from "../../components/ContextMenu/menuKeys";
import { canPeek, focusAfterMenu, menuFacts, modeOfItem, runResumeItem } from "./sessionMenuRun";
import { ContextMenu } from "../../components/ContextMenu/ContextMenu";
import { opensApi } from "../../lib/api/opens";
import { tasksApi } from "../../lib/api/tasks";
import { findCommand } from "../../lib/bindings";
import { cancelsCloseBar, commandShortcut, sessionShortcut, waitsForPalette, type SessionShortcut } from "../../lib/appShortcuts";
import { popupHoldsKeys } from "../../lib/focusGuard";
import { nextUnread, nextWaiting } from "../lane/laneLayout";
import { focusPendingCard } from "../approval/focusPendingCard";
import { goToNextWaiting, revealRow } from "./waiting";
import { commandById, MOVED_COMMANDS, osOfPlatform, shortcutLabel } from "../../lib/keymap";
import { paletteSessions } from "../palette/sessions";
import { LiveHistory } from "../history/LiveHistory";
import { LiveSettings } from "../settings/LiveSettings";
import { closesSettings, isTextEntry, freshSettingsStart, paletteSection } from "../settings/settingsRouting";
import { COMPANY_NAMES, type CompanyAgent, type SettingsSection } from "../settings/settingsSections";
import { cliTaskOpenFailure, cliTaskRequest, exitedTasks, runningCount, updateResult, type CliTaskKind, type PendingTask } from "../settings/cliTasks";
import { signInResult, UNREACHABLE } from "../accounts/accountsText";
import { getAccount, getInstall } from "../../lib/api/accounts";
import { pickFile } from "../../lib/filePicker";
import { Preview, type PreviewHandle } from "../preview/Preview";
import type { PdfCommands } from "../preview/pdf/PdfView";
import { isUnsaved, staleDrafts, withUnsaved } from "../editor/drafts";
import { dropDraft, listDrafts } from "../editor/editorApi";
import { LiveInstructions } from "../instructions/LiveInstructions";
import { SaveDialog, type SaveChoice } from "../editor/SaveDialog";
import type { SaveCommands, TextTabCommands } from "../editor/TextTab";
import type { PaneTab } from "../../generated/PaneTab";
import type { CookieRule } from "../../generated/CookieRule";
import { PaneContext, PagePaneContext, type OpenPageInPane } from "../pane/PaneContext";
import { dropCover, modalOnScreen } from "../pane/dropCover";
import { EmptyBrowser, PAGES_UNAVAILABLE } from "../pane/EmptyBrowser";
import { ChangesIcon, EmptyPanel } from "../pane/EmptyPanel";
import { copy as changesCopy, stripTitle } from "../changes/copy";
import { ChangesPanel, type ChangesHandle } from "../changes/ChangesPanel";
import { askReview, postComments } from "../changes/changesApi";
import { stopPushes } from "../changes/githubApi";
import { reviewCommandOf } from "../changes/review";
import { runReview, runSend, type SendResult } from "../changes/send";
import { sendNotice } from "../changes/threadsPanel";
import { EmptyFiles } from "../pane/EmptyFiles";
import { useGoneFiles } from "../pane/goneFiles";
import { PanelStack } from "../pane/PanelStack";
import { KeptTabs } from "../pane/KeptTabs";
import { useBrowserKeys } from "../browser/useBrowserKeys";
import { uncovered, useCoverPage } from "../browser/pageCover";
import { useFocusedPage, usePage } from "../browser/pageStore";
import { BrowserTab } from "../browser/BrowserTab";
import { ClearDataDialog } from "../browser/ClearDataDialog";
import { BLANK, isPageUrl, ownOrigins as ownOriginsOf, shellRefuses } from "../browser/address";
import { browserTabs } from "../browser/available";
import { browserMenuChoice, browserMenuItems, menuTarget, toggledText } from "../browser/browserMenu";
import { useBrowserSettings } from "../browser/browserSettings";
import { viewportReturn } from "../browser/viewportFocus";
import { autoOpenNoteOf } from "../browser/autoOpen";
import { cookiesSaid, needsReload } from "../browser/cookies";
import { saveShot, shotReason, type ShotTarget } from "../browser/screenshot";
import { nextPaint } from "../browser/usePageSlot";
import { saveScreenshot } from "../../lib/api/screenshots";
import { browser, pageKey } from "../browser/browserApi";
import type { UrlBarHandle } from "../browser/UrlBar";
import { useBrowserPages } from "../browser/useBrowserPages";
import { askedFrom, focusPane, panelOfElement } from "../pane/focusPane";
import { closeAsk as tabCloseAsk, tabLimitText, FOLDER_REFUSED, NO_SESSION_TO_OPEN, PANE_NOT_WITH_HISTORY, closeNothingText, noTabText, PAGE_REFUSED, paneToggleOutcome, closeTabOutcome, commandPanel, firstWith, hideFocus, landingPanel, panelButtonsFor, panelOrder, unseenPanels, panelHiddenText, panelToggleOutcome, shouldPin, closedText, coverText, movedText, openCheck, openedText, pageOpenCheck, pageOpenedText, leavePaneOutcome, besideAgainText, handsToSession, keyboardLost, releaseOutcome, receiptWithPaneHidden, paneHiddenText, paneTabFocus, paneTabOutcome, recentProjectOf } from "../pane/paneCommands";
import { isPanelId, onScreen, PANEL_COMMAND, PANEL_LABEL, panelOf, panelOfPath, panelTabs, activeIn, stackOf, stackPanels, type PanelId } from "../pane/panels";
import { viewportOf, viewportRows, viewportChoice, viewportSaid, type ViewportId } from "../browser/viewport";
import { activeTab, currentEntry, isBrowserTab, paneReducer, previewTab, recentCandidates, recentFor, tabTitles, tabsOf, type OpenTarget, type PaneAction } from "../pane/paneState";
import { dropPlan, limitNews, takeOpens } from "../pane/opens";
import { newsReducer } from "../pane/paneNews";
import { focusOwnerOf, ownerKeyOf, ownerPageKey, paneOwner, renamed, SHELL_DELIVERY, SHELL_OWNER, type OwnerPref } from "../pane/paneOwner";
import { plusChoice, plusMenuItems } from "../pane/plusMenu";
import { SidePane } from "../pane/SidePane";
import { tabKind } from "../pane/tabType";
import { useTerminalFloor } from "../terminal/useTerminalFloor";
import { modeMenuItems, sessionMenuItems } from "../sidebar/sessionMenu";
import type { Mode, RowModel } from "../sidebar/types";
import { rowSetupStart, type HooksUndo, type SetupStart } from "../agents/agentsState";
import { LiveOnboarding } from "../onboarding/LiveOnboarding";
import { getSetup, listAgents, type HookAgent } from "../../lib/api/agents";
import type { HookInstall } from "../../generated/HookInstall";
import type { AgentCatalog } from "../../generated/AgentCatalog";
import { catalogApi } from "../../lib/api/catalog";
import { offeredModes } from "../modes/sessionModes";
import { useAppearance } from "../appearance/AppearanceProvider";
import { listen } from "@tauri-apps/api/event";
import { homeDir } from "@tauri-apps/api/path";
import { needsYouCount } from "../attention/attention";
import { useAttention } from "../attention/useAttention";
import { useHeededDones } from "../attention/heededDones";
import { useMarkedRows } from "../attention/markedRows";
import { useRowFlash } from "../attention/rowFlash";
import { notify } from "../../lib/api/notify";
import { jumpCloses, trayClosesOverlay, traySessions, useTray, useTrayActions, type TrayAction } from "../tray/useTray";
import { CloseDialog } from "../window/CloseDialog";
import { QuitDialog, quitStopFailed } from "../window/QuitDialog";
import { LiveDefaultFolderPrompt, type FolderPromptState } from "../settings/DefaultFolderPrompt";
import { chooseClose as applyCloseChoice } from "../window/closeChoice";
import type { PaneMode } from "../window/paneLayout";
import { mainAreaHidden, selectedOnScreen, type Layer, type OnScreenFacts } from "../notifications/onScreen";
import { useAtLastLine } from "../notifications/useAtLastLine";
import { scrollToLastLine } from "../terminal/terminals";
import { anyUnread, canMarkUnread, goToNextUnread, isUnread, runMark } from "./unread";
import { useViewReport } from "../notifications/useViewReport";
import { focusTarget, linkFocusSelector } from "../notifications/notificationLink";
import { historyBackground, terminalColors, terminalThemeOf, withTerminalColors, wtFont } from "../appearance/terminalSettings";
import { changesFor, keepsOwnKeys, keyBlocked, markTasks, missingTask, paletteHidden, resolveTarget, reviewAgentName, reviewKeyDown, reviewTarget, taskRefresher, type ReviewTarget } from "../tasks/reviewOpen";
import { ReviewSheet } from "../tasks/ReviewSheet";
import { askAgentText } from "../tasks/reviewAsk";
import { reviewApi } from "../tasks/reviewRun";
import { jumpWords } from "../terminal/promptMarks";
import { terminalFocusProps } from "../terminal/terminalFocus";
import { fontStack, resolveTerminalFont } from "../terminal/terminalFont";
import { TerminalView, type TerminalThemeProp } from "../terminal/TerminalView";
import { arrivalAnnouncement, type Notice, type SayInTurn } from "../window/announce";
import { sidebarMode } from "../window/layout";
import { MainWindow } from "../window/MainWindow";
import { useViewState } from "../window/useViewState";
import { COLLAPSED, editorPrefsOf, filesCommandSteps, keepFirst, leavingSession, previewExtras, treeOpen } from "../files/filesActions";
import { FilesPanel, type FilesPanelHandle } from "../files/FilesPanel";
import { filesMenuChoice, filesMenuItems, filesSaid } from "../files/filesMenu";
import { FILES_DEFAULTS, useFilesSettings } from "../files/filesSettings";
import { revealFile } from "../files/reveal";
import { fillsEmptyPane, sidebarPrefOf, sidebarToggleFor, viewReducer, type ViewState } from "../window/viewState";
import { CloseBar } from "./CloseBar";
import { PauseBar } from "./PauseBar";
import { RestartBar } from "./RestartBar";
import { adminCommandHidden, launcherFromPalette, launcherOpens, passesLauncher, type OnboardingShown } from "./launcherOpens";
import { REOPEN_AS_ADMIN } from "../../lib/adminCopy";
import { LiveLauncher } from "./LiveLauncher";
import { AppMenu } from "../appMenu/AppMenuPopup";
import { isMenuTrigger, menuAnchor, pressMenuButton, toggleMenu, type AppMenuRun, type MenuState } from "../appMenu/appMenu";
import { LivePalette } from "./LivePalette";
import { recordsRecent, sessionRowTarget } from "../palette/paletteList";
import { cannotRun } from "../palette/runnable";
import { LiveShortcuts } from "./LiveShortcuts";
import { ResumeBar, barButtonHasKeys, resumeTakesKeyboard } from "./ResumeBar";
import { recordSetupDetection, type SetupDetections } from "./setupDetections";
import { holdsResume, offersModeChange, resumeBarFor, resumeBarOnScreen, resumeBlockedReason, resumeStateOf, sessionRunning } from "./resumeState";
import { PAUSED_TYPING_TEXT, agentLabel, SessionActions, closeBarStale, closeBarText, needsCloseConfirm, pauseBarStale, pauseBarText, reopenBarText, restartBarStale, restartBarText } from "./sessionActions";
import { navNames, topAction, useNavigation } from "./useNavigation";
import type { NavEffect } from "../../lib/navigation/types";
import { installTabHold, sendHeldTab } from "../../lib/navigation/tabHold";
import { Toast } from "./Toast";
import { pruneClosed, without, type StartingTexts } from "./startingTexts";
import { OPEN_AS_SESSION_FAILED, SHELL_FAILED, SHELL_STARTING } from "../window/ShellPanel";
import { SHELL_CHANGES_NOTE } from "../changes/ShellNote";
import { NO_SHELL, nextStep, sayUnlessOpened, shellOpened, shellPagesId, shellPanelReducer } from "./handOff";
import { focusShellTerminal, shellAutoFolded, shellTerminalFocused } from "./shellPanelFocus";
import { shellPanelAsk } from "./shellPanelAsk";
import { shellRespawn } from "./shellRespawn";
import { ENDED_PHRASE, lastSegment, nameAgents, planRing } from "./toRow";
import { useSessions } from "./useSessions";

/** The size a new session starts at until a terminal has been measured. */
const DEFAULT_SIZE = { cols: 120, rows: 30 };
/** What the announcer says when the sidebar is asked to open in a window under 960 px, where it cannot. */
const SIDEBAR_NEEDS_WIDTH = "Widen the window to open the sidebar.";
/** What the announcer says when the shell panel is asked for where it is not drawn: the rail, focus mode, or a window under 960 px. */
const SHELL_PANEL_ELSEWHERE = "The Sidebar Shell is in the expanded sidebar.";
// The footer's and the rail's Menu buttons: a press on one is the toggle's own, so it doesn't count as leaving the menu.
// The menu key opens from the sidebar's or the rail's button, above it; the title bar's brand button opens the same menu under itself.
const MENU_BUTTONS = ".sidebar__menu, .rail__menu";

/**
 * A tab's Resume bar over the core's plan: asked for as the bar comes up and as the tab or the core changes, and forgotten
 * when the bar goes. `held`: Resume is out, so what the bar shows stays. `onScreen`: `resumeBarOnScreen`. What a return to
 * the screen means for the plan is the actions' (`seeResumeBar`).
 */
function SessionResumeBar({ actions, endpoint, info, held, onScreen, ...props }: Omit<ComponentProps<typeof ResumeBar>, "answer" | "refusal" | "needsAck" | "onCheckAgain"> & { actions: SessionActions; endpoint: Endpoint; info: SessionInfo; held: boolean; onScreen: boolean }) {
  const { resumePlans, resumeRefusals } = useSyncExternalStore(actions.subscribe, actions.getState);
  useEffect(() => {
    if (!held) void actions.loadResumePlan(info.tab_id);
  }, [endpoint, info.tab_id, info.state.kind, info.harness, held]);
  useEffect(() => () => actions.forgetResumePlan(info.tab_id), [actions, info.tab_id]);
  // `renderTerminal` gives the bar the keyboard only where it draws no terminal for the tab.
  const takesKeys = props.keyboard && resumeTakesKeyboard(props.keyboard);
  useEffect(() => actions.seeResumeBar(info.tab_id, onScreen, takesKeys), [actions, info.tab_id, onScreen, held, takesKeys]);
  return <ResumeBar {...props} answer={resumePlans[info.tab_id]} refusal={resumeRefusals[info.tab_id]} needsAck={actions.resumeNeedsAck(info.tab_id)} onCheckAgain={() => void actions.recheckResumePlan(info.tab_id, true)} />;
}

/** What the announcer calls a pane tab: a browser tab's title, a file tab's name. */
const paneTabName = (tab: PaneTab, titles: ReadonlyMap<string, string>): string => (isBrowserTab(tab) ? (titles.get(tab.id) ?? "page") : lastSegment(currentEntry(tab).path));

/**
 * The size of the element, kept up to date with a ResizeObserver. Starts at the window's size.
 * The observer hears a new size after that frame's layout and before its paint, so the measure is applied there and then
 * (`flushSync`): everything computed from the size is drawn in the frame the window changed, not one frame behind it.
 */
function useElementSize() {
  const ref = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState({ width: window.innerWidth, height: window.innerHeight });
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    let last = { width: el.clientWidth, height: el.clientHeight };
    // Inside a layout effect React refuses a `flushSync`, and has no need of one: this update is applied before the paint anyway.
    setSize(last);
    const observer = new ResizeObserver(() => {
      const next = { width: el.clientWidth, height: el.clientHeight };
      if (next.width === last.width && next.height === last.height) return;
      last = next;
      flushSync(() => setSize(next));
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  return { ref, ...size };
}

/** The real app: the main window on the core's live session list, and the launcher that adds to it. */
export function LiveApp() {
  // Each hook agent's (Claude Code, Codex, Antigravity) hook state, read when the window opens and again after each change in the Agents dialog or the onboarding. Never polled.
  const [{ detections, detectionFailed }, setSetupDetections] = useState<SetupDetections>(() => ({ detections: [], detectionFailed: new Set() }));
  const [hooks, setHooks] = useState<Partial<Record<HookAgent, HookInstall>>>({});
  const { endpoint, profiles, defaultProfileId, rows: unmarkedRows, infos, closed, conversations, shellPanel, permissions, opens, now, selectedId, loaded, select, reloadProfiles, error } = useSessions(hooks, detections);
  // A row whose unread check came from Mark unread says so (`marked`), so no glyph draws that check in as if a cycle had finished.
  const rows = useMarkedRows(unmarkedRows);
  // The company CLIs found on this machine: Settings lists Accounts and a section for each. Read with the hooks.
  const [found, setFound] = useState<ReadonlySet<CompanyAgent>>(() => new Set());
  const readFound = useCallback(async (): Promise<ReadonlySet<CompanyAgent>> => {
    if (!endpoint) throw new Error("no core yet");
    const list = await listAgents(endpoint);
    return new Set(list.filter((a) => a.found && a.agent in COMPANY_NAMES).map((a) => a.agent as CompanyAgent));
  }, [endpoint]);
  const refreshSetup = useCallback(() => {
    if (!endpoint) return;
    readFound().then(setFound, () => {});
    for (const agent of ["claude", "codex", "antigravity"] as const) {
      getSetup(endpoint, agent).then(
        (s) => {
          setHooks((h) => ({ ...h, [agent]: s.found ? s.hooks : undefined }));
          setSetupDetections((state) => recordSetupDetection(state, agent, s));
        },
        () => setSetupDetections((state) => recordSetupDetection(state, agent)),
      );
    }
  }, [endpoint, readFound]);
  useEffect(refreshSetup, [refreshSetup]);
  const [maximized, setMaximized] = useState(false);
  useEffect(() => onMaximizedChange(setMaximized), []);
  // The window's saved layout: which session is on screen. `undefined` until the list has answered, so an empty first list is never "everything closed".
  const [view, dispatchView, , settled] = useViewState(endpoint, loaded ? infos.map((i) => i.tab_id) : undefined);
  const viewRef = useRef(view);
  viewRef.current = view;
  // Every way to another session ends in a `select` of the view. Before the session on screen changes, its text tabs auto-save (when
  // that setting is on, a tab saves only then): a tab of a session that was closed is gone, and its draft keeps the edits.
  const dispatch = useCallback<typeof dispatchView>(
    (action) => {
      const left = viewRef.current.panes[0] ?? undefined;
      if (left !== undefined && leavingSession(action, left)) {
        for (const tab of tabsOf(viewRef.current.pane, left).tabs) if (!isBrowserTab(tab)) textTabs.current.get(pageKey(left, tab.id))?.autoSave();
      }
      dispatchView(action);
    },
    [dispatchView],
  );
  // The session the window is about is the one on screen; the store's choice only stands in when none is.
  const focusedId = view.panes[0] ?? selectedId;
  // Going to a session is two things: the store's selection and the view's, which puts it on screen.
  const selectRef = useRef(select);
  selectRef.current = select;
  // A link or a banner put focus on a row: no terminal takes it on its own until the person picks a session.
  const [linkHeld, setLinkHeld] = useState(false);
  // What the main area shows: the sessions, or the History view over them (the sidebar stays). Going to any session closes it.
  const [mainView, setMainView] = useState<"sessions" | "history">("sessions");
  // How the side pane sits (MainWindow tells it): "cover" takes the terminal's place, so the terminal isn't seen.
  const [paneMode, setPaneMode] = useState<PaneMode>("hidden");
  // The Menu: where it sits and what had the focus, so Esc and the menu key put it back.
  const [menu, setMenu] = useState<MenuState>(null);
  const mainViewRef = useRef(mainView);
  mainViewRef.current = mainView;
  // Set further down, by what holds the Dones the person has clicked.
  const heedRef = useRef<(id: string) => void>(() => {});
  const pick = useCallback(
    (id: string) => {
      setMainView("sessions");
      setLinkHeld(false);
      heedRef.current(id);
      selectRef.current(id);
      dispatch({ type: "select", tabId: id });
    },
    [dispatch],
  );
  const { ref, width, height } = useElementSize();
  const { appearance, ready: appearanceReady, wtFiles, sync } = useAppearance();
  // A session's theme is the setting with its profile's override. One object per override, kept until the setting changes,
  // so a terminal restyles only when its theme really does (the session list updates far more often).
  const themeFor = useMemo(() => {
    const cache = new Map<string, TerminalThemeProp>();
    return (override: string | undefined) => {
      const key = override ?? "";
      let theme = cache.get(key);
      if (!theme) cache.set(key, (theme = terminalThemeOf(appearance, override)));
      return theme;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- only the terminal parts of the appearance count.
  }, [appearance.terminal_theme, appearance.imported_themes]);
  const overrideOf = useCallback(
    (tabId: string) => {
      const profileId = infos.find((i) => i.tab_id === tabId)?.profile_id;
      return profiles.find((p) => p.id === profileId)?.terminal_theme;
    },
    [infos, profiles],
  );
  const font = resolveTerminalFont(appearance.terminal_font);
  // Windows Terminal's font is only the last fallback, for icons the chosen font lacks.
  const wtFamily = useMemo(() => wtFont(wtFiles ?? [])?.family?.trim() || undefined, [wtFiles]);
  const terminalFont = useMemo(() => ({ family: font.family, size: font.size, wtFamily }), [font.family, font.size, wtFamily]);
  // The side pane stops where the terminal would drop under 80 columns: the columns plus the host's padding and the scrollbar's gutter.
  // It is worked out again when the screen's scale changes or a font finishes loading (useTerminalFloor.ts).
  const terminalMinWidth = useTerminalFloor(80, terminalFont);
  const [launcherOpen, setLauncherOpen] = useState(false);
  // The palette's "New session as administrator" opens the launcher with the Administrator chip on; every other opening starts with it off.
  const [launcherElevated, setLauncherElevated] = useState(false);
  useEffect(() => {
    if (!launcherOpen) setLauncherElevated(false);
  }, [launcherOpen]);
  // The command palette, the Departures board or the Settings page, over the window.
  const [overlay, setOverlay] = useState<"palette" | "settings" | "shortcuts" | "departures" | "instructions" | null>(null);
  // The Settings page's section, and the one shown last in this run: the tray's Settings… reopens that one.
  const [settingsSection, setSettingsSection] = useState<SettingsSection>("appearance");
  const lastSettingsSection = useRef<SettingsSection | null>(null);
  // The folder the Projects section opens on, set when the palette routes there from the focused session.
  const [settingsCwd, setSettingsCwd] = useState<StartDir>(undefined);
  // `null` opens the section shown last in this run, else Appearance. A CLI's section is checked against a fresh read of the CLIs first,
  // since the CLI may have been uninstalled while the page was closed.
  const openSettings = (section: SettingsSection | null) => {
    const show = (next: SettingsSection) => {
      lastSettingsSection.current = next;
      setSettingsSection(next);
      setOverlay("settings");
    };
    if (section) return show(section);
    void freshSettingsStart(lastSettingsSection.current, found, readFound).then(({ start, found: fresh }) => {
      if (fresh) setFound(fresh);
      show(start);
    });
  };
  const showSettingsSection = (section: SettingsSection) => {
    lastSettingsSection.current = section;
    setSettingsSection(section);
  };
  // The agent catalog, for the modes a running manifest agent can switch to. Read when the window opens and again when the Settings
  // page closes (own agents may have changed). Without it a manifest agent offers no mode, never one the core would refuse.
  const [catalog, setCatalog] = useState<AgentCatalog | null>(null);
  const agentsOpen = overlay === "settings";
  useEffect(() => {
    if (!endpoint || agentsOpen) return;
    let live = true;
    catalogApi.get(endpoint).then(
      (c) => live && setCatalog(c),
      () => {},
    );
    return () => {
      live = false;
    };
  }, [endpoint, agentsOpen]);
  const modesOf = useCallback((agent: string) => offeredModes(agent, catalog), [catalog]);
  // The Agents section opened from a row's "set up" starts on the Set up card.
  const [agentsFrom, setAgentsFrom] = useState<SetupStart | null>(null);
  // Leaving the Settings page, by Back, Esc or a jump to a session, forgets that start and reads the hooks again.
  const refreshSetupRef = useRef(refreshSetup);
  refreshSetupRef.current = refreshSetup;
  const settingsOpen = overlay === "settings";
  useEffect(() => {
    if (!settingsOpen) return;
    return () => {
      setAgentsFrom(null);
      refreshSetupRef.current();
    };
  }, [settingsOpen]);
  // The sign-in and update tabs Settings opened, by tab id, and what each is waiting on. They live here, not in Settings, so a tab that
  // exits after the page closed is still checked. A tab counts as exited only once the list has shown it, since a new tab reaches the
  // list a moment after the create answers.
  const pendingTasks = useRef(new Map<string, PendingTask>());
  const seenTasks = useRef(new Set<string>());
  const versionBefore = useRef(new Map<string, string | null>());
  const openingTask = useRef(false);
  const [accountsRefresh, setAccountsRefresh] = useState(0);
  // Bumped by a hooks change, so mounted Company pages with no edit in progress read their file again (not a version probe).
  const [settingsRefresh, setSettingsRefresh] = useState(0);
  // The Hooks off Settings → Agents can still undo. Held here, so it outlives closing Settings; it does not outlive the app.
  const [hooksUndo, setHooksUndo] = useState<HooksUndo | null>(null);
  const [companyRefresh, setCompanyRefresh] = useState<Record<CompanyAgent, number>>({ claude: 0, codex: 0, antigravity: 0 });
  // First run: shown once, when the saved settings say the onboarding was not seen. Nothing shows until that read has answered;
  // a failed read shows none.
  const [onboardingShown, setOnboardingShown] = useState<OnboardingShown>("unknown");
  // The folder question's state, told by the prompt once it is on screen: the auto-opened launcher waits for it (`launcherOpens`).
  const [folderPromptState, setFolderPromptState] = useState<FolderPromptState>("unknown");
  // Without an endpoint or the settings the question is never asked, so nothing is waited for.
  const folderPrompt: FolderPromptState = endpoint && sync ? folderPromptState : "done";
  const onboarding = onboardingShown === "showing";
  // Onboarding lies over the whole window, the bar and its buttons included, so whatever is drawn above the page steps aside.
  useCoverPage(onboarding && endpoint !== null);
  useEffect(() => {
    if (!endpoint || !sync) return;
    let live = true;
    sync.load().then(
      () => live && setOnboardingShown(sync.onboarded ? "done" : "showing"),
      () => live && setOnboardingShown("done"),
    );
    return () => {
      live = false;
    };
  }, [endpoint, sync]);
  // "Go to file…" opens the palette with files only; any other way of opening it lists everything.
  const [filesOnly, setFilesOnly] = useState(false);
  useEffect(() => {
    if (overlay !== "palette") setFilesOnly(false);
  }, [overlay]);
  // What the profiles page and the prompt jumps say aloud through the window's announcer. Negative ids never meet a toast's.
  const [notice, setNotice] = useState<Notice | null>(null);
  const noticeCount = useRef(0);
  const announce = useCallback((text: string, navigation?: boolean) => setNotice({ id: -++noticeCount.current, text, navigation }), []);
  // The one-time close dialog, opened by the shell's close-choice (see below).
  const [closeAsk, setCloseAsk] = useState<{ busy: boolean; error: string | null } | null>(null);
  // The quit question while pushes run, opened by the shell's quit-ask (see below).
  const [quitAsk, setQuitAsk] = useState<{ count: number; busy: boolean; error: string | null } | null>(null);
  // A prompt jump asked of one session's terminal; each token is one jump.
  const [promptJump, setPromptJump] = useState<{ token: number; by: -1 | 1; tabId: string } | null>(null);
  const jumpCount = useRef(0);
  // What each new tab says until its first output, by tab id.
  const [startingTexts, setStartingTexts] = useState<StartingTexts>({});
  // Every tab the core has listed, to tell a tab closed before it printed from one not listed yet.
  const listed = useRef(new Set<string>());
  const size = useRef(DEFAULT_SIZE);
  const onSize = useCallback((cols: number, lines: number) => {
    if (cols > 0 && lines > 0) size.current = { cols, rows: lines };
  }, []);

  useEffect(() => {
    const current = new Set(rows.map((r) => r.id));
    // Set only when a text goes (#558): the rows are new with every frame, a set that changes nothing still schedules a
    // render, and one left waiting on each frame of a burst ends in React's update-depth error.
    if (pruneClosed(startingTexts, current, listed.current) !== startingTexts) setStartingTexts((t) => pruneClosed(t, current, listed.current));
    current.forEach((id) => listed.current.add(id));
  }, [rows]);

  // Close, reopen, rename, reorder and go to: see sessionActions. The class reads the latest list through this ref.
  // Only the expanded sidebar has rows to rename (MainWindow shows the rail, or nothing in focus mode, instead).
  const sidebarPref = sidebarPrefOf(view);
  const sidebarExpanded = sidebarMode(width, sidebarPref) === "expanded";
  // The sidebar command says what it will do now: fold the expanded sidebar, or open it again.
  // The grouping command does the same: it names what it does next.
  const paletteLabels = useMemo(() => ({ sidebar: sidebarPref === "expanded" ? "Collapse sidebar to the rail" : "Expand the sidebar", "group-by-project": view.grouped ? "Stop grouping by project" : "Group terminals by project" }), [sidebarPref, view.grouped]);
  // Grouping shows in the expanded sidebar only; the rail and focus layouts keep the core's order, and so do their moves.
  const groupedRows = view.grouped && sidebarExpanded ? rows : undefined;
  const context = useRef({ endpoint, infos, closed, selectedId: focusedId, sidebarExpanded, groupedRows, detections, detectionFailed, profiles });
  context.current = { endpoint, infos, closed, selectedId: focusedId, sidebarExpanded, groupedRows, detections, detectionFailed, profiles };
  // What a start says its terminal will be drawn on (#344), read through a ref: `SessionActions` is built once.
  const drawnFrom = useRef({ appearance, profiles });
  drawnFrom.current = { appearance, profiles };
  const backgroundOf = useCallback((profileId: string | undefined) => terminalColors(drawnFrom.current.appearance, drawnFrom.current.profiles, profileId).terminal_background, []);
  // Set further down, once everything that can lie over the terminals is known.
  const terminalsHiddenRef = useRef(false);
  const pickRef = useRef(pick);
  pickRef.current = pick;
  // A clicked banner brings the window forward (the shell does that) and names the session; no tab means there is nothing to go to.
  useEffect(() => {
    let gone = false;
    let stop: (() => void) | undefined;
    listen<{ tab_id: string | null }>("focus-session", (e) => {
      // A closed session's entry shows the window (the shell did) and leaves the selection alone.
      const { infos, selectedId } = context.current;
      const tab = focusTarget(e.payload.tab_id, infos.map((i) => i.tab_id));
      if (tab !== null) {
        setOverlay((o) => (jumpCloses(o) ? null : o));
        pickRef.current(tab);
      }
      // Before the window takes the keyboard: typing meant for another window must not reach an agent's prompt.
      setLinkHeld(true);
      if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
      const to = linkFocusSelector(tab, selectedId ?? null, infos.map((i) => ({ id: i.tab_id })));
      (document.querySelector<HTMLElement>(to) ?? document.querySelector<HTMLElement>(".window__main"))?.focus();
    })
      .then((s) => (gone ? s() : (stop = s)))
      .catch(() => {}); // Outside Tauri (tests, a plain browser) there are no events.
    return () => {
      gone = true;
      stop?.();
    };
  }, []);
  // The sidebar command and the top bar's sidebar button: fold to the rail or open, or say why a narrow window cannot open it.
  const toggleSidebar = useCallback(
    (v: ViewState) => {
      const pref = sidebarPrefOf(v);
      const next = sidebarToggleFor(pref, context.current.sidebarExpanded ? "expanded" : pref === "expanded" ? "rail" : pref);
      if (next === null) announce(SIDEBAR_NEEDS_WIDTH);
      else dispatch({ type: "sidebar", pref: next });
    },
    [announce, dispatch],
  );
  // Everything that needs the person, oldest first: the held requests and the sessions waiting in their own terminal. This list is the
  // count (lane heading, taskbar badge, announcer). The cards add the receipts and exits that outlast an entry.
  const [sendingRequests, setSendingRequests] = useState<Map<string, string>>(() => new Map());
  const entries = useMemo(() => laneEntries(permissions, rows, Math.max(now, Date.now()), new Set(sendingRequests.values())), [permissions, rows, now, sendingRequests]);
  const cards = useCards(entries, announce);
  const requests = cards.requests;
  // One count for the taskbar badge, the window title and the tray.
  const needsYou = useMemo(() => needsYouCount(entries), [entries]);
  useAttention(needsYou);
  const [drawerId, setDrawerId] = useState<string | undefined>(undefined);
  const drawerRequest = requests.find((r) => r.id === drawerId && r.state.phase === "pending");
  // Both set further down, where the side pane's commands are.
  const revealRef = useRef<(id: string) => void>(() => {});
  const toTerminalFromPaneRef = useRef<() => void>(() => {});
  // The window's announcer fills it (`SessionAnnouncer`), for what is said past the toast and the notice.
  const sayRef = useRef<SayInTurn | null>(null);
  const actions = useMemo(() => new SessionActions({ api: sessions, context: () => ({ ...context.current, terminalsHidden: terminalsHiddenRef.current }), select: (id) => pickRef.current(id), reveal: (id) => revealRef.current(id), size: () => size.current, background: backgroundOf, settings: sync ?? undefined, checkAgainHasKeys: (id) => barButtonHasKeys("data-check-again", id), resumeHasKeys: (id) => barButtonHasKeys("data-resume", id), popupHoldsKeys, say: (key, text, turn, atOnce) => void (sayRef.current ? sayRef.current(key, text, turn, atOnce) : turn()) }), []);

  const answerRequest = useCallback(
    (r: ApprovalRequest, a: Answer) => {
      if (!endpoint) return;
      const verdict = a === "deny" ? "denied" : a === "terminal" ? "terminal" : "allowed";
      cards.answer(r.id, verdict, async () => {
        setSendingRequests((current) => new Map(current).set(r.id, r.tab));
        try {
          // An administrator row's answer goes through the window's own path; the token API refuses it.
          const elevated = stateRef.current.infos.some((i) => i.tab_id === r.tab && i.elevated);
          return await (a === "terminal" ? release(endpoint, r.id) : decideAs(endpoint, r.id, decisionFor(a), elevated));
        } finally {
          setSendingRequests((current) => {
            const next = new Map(current);
            next.delete(r.id);
            return next;
          });
        }
      });
    },
    [endpoint, cards.answer],
  );
  const jumpToRequest = useCallback(
    (r: ApprovalRequest) => {
      pick(r.tab);
      setTimeout(() => actions.focusTerminal(), 0);
    },
    [pick, actions],
  );
  const requestsRef = useRef(requests);
  requestsRef.current = requests;
  const restoreFocus = useCallback(() => void setTimeout(() => actions.focusTerminal(), 0), [actions]);
  const liveCard = (r: ApprovalRequest, inDrawer = false) => (
    <LiveCard key={r.id + (inDrawer ? "-drawer" : "")} request={r} inDrawer={inDrawer} onAnswer={answerRequest} onJump={jumpToRequest} onExpand={(x) => setDrawerId(x.id)} onRestoreFocus={restoreFocus} />
  );

  // A window with no session on screen takes the store's selection (a first start, or the only open session closed and another opened).
  useEffect(() => {
    if (settled && loaded && fillsEmptyPane(view.panes, selectedId)) dispatch({ type: "select", tabId: selectedId! });
  }, [settled, loaded, selectedId, view.panes, dispatch]);
  useEffect(() => () => actions.dispose(), [actions]);
  useEffect(() => actions.endPresses(), [actions, infos]);
  const { toast, closing, restarting, restartLoading, reopening, pauseBar, renaming, focusToken, resuming, resumed, startedProcess } = useSyncExternalStore(actions.subscribe, actions.getState);
  // Empty windows open the launcher after onboarding, except while Reopen needs the checkbox and the keyboard.
  useEffect(() => {
    if (reopening) setLauncherOpen(false);
    else if (launcherOpens(loaded, rows.length, onboardingShown, reopening !== null, folderPrompt)) setLauncherOpen(true);
  }, [loaded, rows.length, onboardingShown, reopening, folderPrompt]);
  // Asking for the terminal (a command) ends a link's hold.
  useEffect(() => setLinkHeld(false), [focusToken]);
  // The Ended or Exited row each tab had when Resume was pressed, and how many resumes of it had come back ok by then. The core says
  // Running before the session exists (and may say it after the answer), but the strip, and the button that has the focus, stay put
  // until a snapshot shows the tab has really moved on (holdsResume), so it is drawn from this. Presence of an entry means "held".
  const resumeRows = useRef(new Map<string, { row: RowModel; resumed: number }>());
  const startResume = useCallback(
    (row: RowModel, acknowledged = false, fromBar = false) => {
      // One press at a time: while a tab is held its request is out, or answered and not yet seen as Running.
      if (resumeRows.current.has(row.id)) return;
      if (actions.resumeNeedsAck(row.id) && !acknowledged) {
        // Menus and the palette bring the row's checkbox into view before any request or resume hold.
        void actions.resume(row.id);
        return;
      }
      void actions.resume(row.id, acknowledged, fromBar);
      // Held only once a request is out: a press that only brought the bar into view (#541) has nothing to wait for, and the
      // bar's own press must get through.
      if (row.status === "ended" && actions.getState().resuming.includes(row.id)) resumeRows.current.set(row.id, { row, resumed: actions.getState().resumed[row.id] ?? 0 });
    },
    [actions],
  );
  // The held row of a tab, or undefined once the hold is over.
  const heldRow = useCallback(
    (live: RowModel): RowModel | undefined => {
      const held = resumeRows.current.get(live.id);
      if (!held) return undefined;
      const response = resuming.includes(live.id) ? "pending" : (resumed[live.id] ?? 0) > held.resumed ? "ok" : "refused";
      return holdsResume(resumeStateOf(held.row), resumeStateOf(live), response) ? held.row : undefined;
    },
    [resuming, resumed],
  );
  // A hold that is over (refused, or the snapshot shows the new state) is forgotten, so the tab can be resumed again later.
  useEffect(() => {
    for (const id of [...resumeRows.current.keys()]) {
      const live = rows.find((r) => r.id === id);
      if (!live || !heldRow(live)) resumeRows.current.delete(id);
    }
  }, [rows, heldRow]);
  const focusedRow = rows.find((r) => r.id === focusedId);
  const focusedInfo = infos.find((i) => i.tab_id === focusedId);
  // The focused tab's file list (the palette's quick open) was read for the place it was in: when the core says the tab moved, it is read again.
  const placeSeen = useRef(new Map<string, string | null>());
  const focusedPlace = placeKeyOf(focusedInfo);
  useEffect(() => {
    if (focusedId !== undefined && placeMoved(placeSeen.current, focusedId, focusedPlace)) forgetFileList(focusedId);
  }, [focusedId, focusedPlace]);
  const resumable = focusedRow !== undefined && resumeBarFor(focusedRow, focusedInfo, undefined) !== undefined;

  // The core's tasks (worktrees). A session whose folder is a task's is a task: its row says so and offers its review. Asked on start
  // and again after every create, merge and remove; the core has no push for them. Null means it has not loaded (or never answered):
  // that is not "no tasks", so a review asked for then loads it again first (actOn) instead of saying "This session isn't a task."
  const [tasks, setTasks] = useState<Task[] | null>(null);
  const endpointRef = useRef(endpoint);
  endpointRef.current = endpoint;
  const refreshTasks = useMemo(() => taskRefresher(() => (endpointRef.current ? tasksApi.list(endpointRef.current) : Promise.resolve([])), setTasks), []);
  useEffect(() => {
    if (endpoint) void refreshTasks();
  }, [endpoint, refreshTasks]);
  // The footer shows the plan only when a status line has reported it.
  // A shown use goes when its 5-hour window resets, even if no session says anything new by then.
  const [planNow, setPlanNow] = useState(() => Date.now());
  const plan = useMemo(() => planRing(infos, Math.max(planNow, Date.now())), [infos, planNow]);
  useEffect(() => {
    if (plan?.until === undefined) return;
    const id = setTimeout(() => setPlanNow(Date.now()), Math.max(0, plan.until - Date.now()) + 1000);
    return () => clearTimeout(id);
  }, [plan?.until]);
  const footer = useMemo(() => (plan ? { planPct: plan.pct, fiveHourPct: plan.pct } : null), [plan]);
  const taskRows = useMemo(() => markTasks(nameAgents(rows, infos, catalog?.agents), infos, tasks), [rows, infos, tasks, catalog]);
  // While the list is unknown the palette keeps Review for the session in focus, so choosing it can load the list again.
  const focusedIsTask = reviewTarget(infos, focusedId, tasks).kind !== "none";
  // The selected session's repo scripts, read again whenever the selection changes or its tab moves (never on a timer).
  const [repoScripts, setRepoScripts] = useState<HeldScripts | null>(null);
  // Where the tab is now, so a cd into another repository reads that repository's scripts (`scriptsDirOf`).
  const scriptsCwd = scriptsDirOf(focusedInfo);
  useEffect(() => {
    if (!endpoint || focusedId === undefined || scriptsCwd === undefined) return;
    let current = true;
    getScripts(endpoint, scriptsCwd).then(
      (scripts) => current && setRepoScripts({ id: focusedId, dir: scriptsCwd, scripts }),
      () => current && setRepoScripts(null),
    );
    return () => {
      current = false;
    };
  }, [endpoint, focusedId, scriptsCwd]);
  const focusedScripts = heldFor(repoScripts, focusedId, scriptsCwd);
  const scriptControl = useMemo(() => runControl(focusedScripts, infos), [focusedScripts, infos]);
  // The trust card over the window, for a Run on a file not yet allowed.
  const [runAsk, setRunAsk] = useState<{ scripts: RepoScripts; busy: boolean; error: string | null } | null>(null);
  const scriptsError = (e: unknown) => (e instanceof ApiError ? e.message : String(e));
  /**
   * Starts the run script as its own tab and selects it. A 409 (the file changed since it was shown) or a 403 (trust for the repo
   * was replaced since) reads the file again and asks again; a retried call refused again announces the error and stops.
   */
  const startRun = async (scripts: RepoScripts, retried = false): Promise<void> => {
    if (!endpoint || scripts.hash === null) return;
    try {
      // The core starts a repo's script in the default profile.
      const created = await runScript(endpoint, { cwd: scripts.root, script: "run", hash: scripts.hash, ...size.current, terminal_background: backgroundOf(defaultProfileId) });
      setRunAsk(null);
      pick(created.tab_id);
    } catch (e) {
      if (!askOnRunFailure(e instanceof ApiError ? e.status : undefined, retried)) {
        setRunAsk((a) => (a === null ? a : { ...a, busy: false, error: scriptsError(e) }));
        announce(scriptsError(e));
        return;
      }
      await askAgain(scripts.root);
    }
  };
  /** The file changed or its trust was replaced: read it again, then show the card, start it if it is trusted now, or close. */
  const askAgain = async (root: string) => {
    if (!endpoint) return;
    const again = await getScripts(endpoint, root).catch(() => null);
    if (again !== null) setRepoScripts((held) => reread(held, again));
    const next = afterReread(again);
    if (next.kind === "start") {
      await startRun(next.scripts, true);
      return;
    }
    setRunAsk(next.kind === "ask" ? { scripts: next.scripts, busy: false, error: null } : null);
  };
  /** Run: a trusted file starts at once; any other asks first. */
  const runRepoScript = () => {
    const s = focusedScripts;
    if (!s || s.run === null || s.problem !== null || s.hash === null) return;
    if (s.trusted) void startRun(s);
    else setRunAsk({ scripts: s, busy: false, error: null });
  };
  /** Stop: closes the run tab the way a tab close does. */
  const stopRepoScript = () => {
    if (scriptControl?.kind === "stop") void actions.requestClose(scriptControl.tabId);
  };
  const allowRun = async () => {
    const ask = runAsk;
    if (!endpoint || ask === null || ask.busy || ask.scripts.problem !== null || ask.scripts.hash === null) return;
    setRunAsk({ ...ask, busy: true, error: null });
    try {
      const allowed = await allowScripts(endpoint, ask.scripts.root, ask.scripts.hash);
      setRepoScripts((held) => reread(held, allowed));
      await startRun(allowed);
    } catch (e) {
      if (e instanceof ApiError && e.status === 409) {
        await askAgain(ask.scripts.root);
      } else {
        setRunAsk({ ...ask, busy: false, error: scriptsError(e) });
        announce(scriptsError(e));
      }
    }
  };

  // Agents waiting for their task's setup tab to end, by the setup tab's id. A ref, so an entry is gone the moment it is taken: the
  // agent starts once however often the effect runs. `pendingTick` re-runs the effect when one is added.
  const pendingAgents = useRef(new Map<string, PendingSetup & { request: CreateSessionRequest; text: string }>());
  const [pendingTick, setPendingTick] = useState(0);
  useEffect(() => {
    const pending = pendingAgents.current;
    if (pending.size === 0 || !endpoint) return;
    const { seen, ready } = readyPending(pending, infos);
    for (const id of seen) {
      const entry = pending.get(id);
      if (entry) entry.seen = true;
    }
    for (const { tabId, outcome } of ready) {
      const entry = pending.get(tabId);
      if (!entry) continue;
      pending.delete(tabId);
      const after = withTerminalColors({ ...entry.request, setup: { tab_id: tabId, outcome } }, profiles, appearance);
      createSession(after, () => sessions.create(endpoint, after)).then(
        (created) => {
          setStartingTexts((t) => ({ ...t, [created.tab_id]: entry.text }));
          // The person may have moved on in the minutes setup took: the agent takes the selection only from the setup tab.
          if (stateRef.current.focusedId === tabId) pick(created.tab_id);
          void refreshTasks();
        },
        (e: unknown) => announce(`Couldn't start the agent after setup: ${scriptsError(e)}`),
      );
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- pick, announce and refreshTasks are stable; the entries are read from the ref.
  }, [infos, endpoint, pendingTick]);

  const baseHidden = paletteHidden({
    resumable,
    isTask: focusedIsTask,
    missing: missingTask(tasks) !== null,
    focused: focusedInfo !== undefined,
    agent: focusedInfo?.agent != null && (focusedRow === undefined || offersModeChange(focusedRow, focusedInfo)),
    pausable: focusedInfo?.state.kind === "running" && !focusedInfo.paused && focusedInfo.elevated !== true,
    paused: focusedInfo?.state.kind === "running" && focusedInfo.paused,
    // The palette lists the Mode commands the focused agent offers, the same as its row menu; the refusal in askRestart is the backstop.
    ...(focusedInfo?.agent ? { offered: modesOf(focusedInfo.agent) } : {}),
  });
  // Only the script command the header would show is listed.
  const os = endpoint ? osOfPlatform(endpoint.platform) : undefined;
  // The shell panel's state, read here because the pane's owner needs the panel's tab (the effects that ask for the shell stay below).
  // The shell panel's tab has no row to select, and focusTerminal would move the keys to the selected session, so the panel's own terminal is focused instead.
  const panelIdRef = useRef<string | undefined>(undefined);
  // The panel's shell and those the core has turned into tabs change together, so one reducer holds both (handOff.ts).
  const [shell, shellDispatch] = useReducer(shellPanelReducer, NO_SHELL);
  const { panel } = shell;
  // For what is read later than the render: whether a press's shell was opened after all.
  const shellRef = useRef(shell);
  shellRef.current = shell;
  // The endpoint whose shell could not be started: the panel says so, with a Try again button. `attempt` is that button.
  const [failedFor, setFailedFor] = useState<Endpoint | null>(null);
  const [attempt, setAttempt] = useState(0);
  const panelTab = panel && panel.endpoint === endpoint ? panel : null;
  panelIdRef.current = panelTab?.tabId;
  // The id the Sidebar Shell's tabs are under for their pages and tab maps. It is not always the panel's (see `shellPagesId`).
  const pagesId = shellPagesId(shell, endpoint) ?? undefined;
  const pagesIdRef = useRef(pagesId);
  pagesIdRef.current = pagesId;
  // The panel is on screen: the sidebar is expanded and the person has not hidden the panel. A panel folded only for lack of room is on
  // screen too, since its header is drawn (that fold is in the layout, not in `shell_hidden`).
  const shellShown = sidebarExpanded && !view.shell_hidden;
  // Whose tabs the pane shows: the shell panel's while focus last was in it (and it is on screen) or with no session open, else the focused
  // session's. Only focus in a session's terminal or the sidebar, or in the panel, changes the preference (see focusOwnerOf).
  const [ownerPref, setOwnerPref] = useState<OwnerPref>("session");
  const owner = paneOwner({ pref: ownerPref, focusedId, shellShown, panelTabId: panelTab?.tabId });
  const ownerRef = useRef(owner);
  ownerRef.current = owner;
  const shellShownRef = useRef(shellShown);
  shellShownRef.current = shellShown;
  // The pane fills the room right of the sidebar when no session is open.
  const alone = rows.length === 0;
  // The panels of the side pane on screen: those of the stack while the pane is open (History replaces it), else none.
  const stack = stackOf(view.pane, owner.key);
  const panelsOn = mainView === "sessions" ? onScreen(view.pane, owner.key) : [];
  // Where the keyboard is: the panel `document.activeElement` is inside, from focusin and focusout. A page that has the keyboard is in the
  // Browser panel, whatever `document.activeElement` still names (S12 finding 8).
  const [panelInDom, setPanelInDom] = useState<PanelId | null>(null);
  const pageHasKeys = useFocusedPage() !== null;
  const panelFocus: PanelId | null = pageHasKeys ? "browser" : panelInDom;
  const panelFocusRef = useRef(panelFocus);
  panelFocusRef.current = panelFocus;
  // The last panel that holds tabs (Browser or Files) to have the keyboard: the one a tab command acts on when none has it now, and when
  // the keyboard is in Changes, which holds none.
  const lastTabPanel = useRef<PanelId | null>(null);
  if (panelFocus !== null && panelFocus !== "changes") lastTabPanel.current = panelFocus;
  useEffect(() => {
    const inside = () => {
      setPanelInDom(panelOfElement(document.activeElement));
      const pref = focusOwnerOf(document.activeElement);
      if (pref !== null) setOwnerPref(pref);
    };
    document.addEventListener("focusin", inside);
    document.addEventListener("focusout", inside);
    return () => {
      document.removeEventListener("focusin", inside);
      document.removeEventListener("focusout", inside);
    };
  }, []);
  // What a tab command acts on, read when it runs: the commands are called through refs, long after the render that made them.
  const onNow = useRef({ session: owner.key, panelsOn });
  onNow.current = { session: owner.key, panelsOn };
  const currentPanel = (): PanelId | null => commandPanel(onNow.current.panelsOn, panelFocusRef.current, lastTabPanel.current, (p) => panelTabs(viewRef.current.pane, onNow.current.session, p).length > 0);
  // The side pane's preview tabs, by key: each hands over the commands the palette and the close question call on it, a text tab's
  // editor commands, and what saves the tab (a text tab's editor, or a PDF tab's notes).
  const textTabs = useRef(new Map<string, Pick<PreviewHandle, "text" | "saving" | "autoSave">>());
  // The selected tab of each panel on screen, in the order the commands look: the current panel's first, then the other. `get` is
  // asked with the tab's key; the first answer that is not null wins. Null when the pane is hidden or covered.
  const shownTabAnswer = <T,>(get: (key: string) => T | null): T | null =>
    firstWith(panelOrder(panelsOn, currentPanel()), (panel) => {
      const tab = activeTab(view.pane, owner.key, panel);
      return tab ? get(ownerPageKey(owner.key, tab.id, pagesId)) : null;
    });
  // The loaded text tab on screen, and what saves the tab on screen. Null when the tab is not an editor, or has nothing that saves, yet.
  const shownText = (): TextTabCommands | null => shownTabAnswer((key) => textTabs.current.get(key)?.text() ?? null);
  const shownSaving = (): SaveCommands | null => shownTabAnswer((key) => textTabs.current.get(key)?.saving() ?? null);
  const shownTextRef = useRef(shownText);
  shownTextRef.current = shownText;
  const shownSavingRef = useRef(shownSaving);
  shownSavingRef.current = shownSaving;
  const textNow = shownText();
  const savingNow = shownSaving();
  // The side pane's tabs that can mark a region, by key: a preview tab (which also hands over its PDF commands) or a browser tab (which has none).
  const regionTabs = useRef(new Map<string, { selectRegion(): boolean; pdf?(): PdfCommands | null }>());
  // The loaded PDF tab on screen, found like the text tab. Null when the pane is hidden or covered, or the tab is not a PDF that has loaded.
  const shownPdf = (): PdfCommands | null => shownTabAnswer((key) => regionTabs.current.get(key)?.pdf?.() ?? null);
  const shownPdfRef = useRef(shownPdf);
  shownPdfRef.current = shownPdf;
  // The Review sheet. It holds its own snapshot (the task, its changes, the session it was opened for), not a view of the lists above,
  // so a task list or a session list that changes under it, a merge removing the task included, never unmounts it while the core works.
  const [review, setReview] = useState<{ endpoint: Endpoint; tabId: string; task: Task; changes: TaskChanges } | null>(null);
  // The core decides what is unread, and whether a banner is worth showing, from what the window really draws: the main area's
  // terminal and the shell panel's, each at its last line with nothing over it (`onScreenReport`). Next unread skips only the selected
  // terminal the core counts seen (`selectedOnScreen`), so a terminal scrolled up or under Settings can still be picked.
  const selectedAtLastLine = useAtLastLine(focusedId || null);
  const panelAtLastLine = useAtLastLine(panelTab?.tabId ?? null);
  const layers: Layer[] = [...(overlay === null ? [] : [overlay]), ...(launcherOpen ? ["launcher" as const] : []), ...(review === null ? [] : ["review" as const]), ...(onboarding ? ["onboarding" as const] : [])];
  const viewFacts: Omit<OnScreenFacts, "windowFocused"> = { mainView, layers, paneMode, selected: focusedId || null, selectedAtLastLine, panel: panelTab?.tabId ?? null, panelAtLastLine };
  terminalsHiddenRef.current = mainAreaHidden(viewFacts);
  // The Done of a tab the person clicked stops calling, before the flash reads whether a row calls.
  // The window is drawn only once all of `endpoint`, `settled` and `loaded` are in: before that nothing was there to click.
  const heeding = useHeededDones(taskRows, endpoint && settled && loaded ? { ...viewFacts, pane: { owner: owner.key, open: view.pane.open, expanded: stack.expanded } } : null);
  heedRef.current = heeding.heed;
  const sidebarRows = useRowFlash(heeding.rows);
  const shownTerminal = selectedOnScreen({ ...viewFacts, windowFocused: true });
  const shownTerminalRef = useRef(shownTerminal);
  shownTerminalRef.current = shownTerminal;
  // A command that would do nothing now (Close with no session in focus, Reopen with nothing closed) is left out too.
  const idle = cannotRun({
    textTab: textNow !== null,
    pdfTab: shownPdf() !== null,
    saveTab: savingNow !== null,
    undoSave: savingNow?.canUndoSave() === true,
    focused: focusedInfo !== undefined,
    sessions: rows.length,
    waiting: nextWaiting(requests) !== null,
    // Next unread skips the selected terminal only while the core counts it seen, and the shell panel is never in `infos`.
    unread: nextUnread(infos, shownTerminal) !== null,
    anyUnread: anyUnread(infos, shellPanel),
    canMarkUnread: mainView !== "history" && canMarkUnread(focusedInfo, focusedRow),
    canMarkRead: mainView !== "history" && isUnread(focusedInfo),
    closed: (closed?.length ?? 0) > 0,
    shellPanel: sidebarExpanded,
    sidebarToggle: sidebarToggleFor(sidebarPref, sidebarMode(width, sidebarPref)) !== null,
  });
  const hiddenCommands = useMemo(() => [...baseHidden, ...idle, ...(adminCommandHidden(os) ? ["new-session-admin"] : []), ...(browserTabs(os) ? [] : ["new-browser-tab", "open-url", "clear-browser-data", "save-screenshot", "save-full-screenshot"]), ...(scriptControl?.kind === "run" ? [] : ["run-script"]), ...(scriptControl?.kind === "stop" ? [] : ["stop-script"])], [baseHidden, idle, scriptControl?.kind, os]);
  // An Ended administrator row's Resume reads "Reopen as administrator" in the palette too.
  const liveLabels = useMemo(() => (focusedRow?.elevated ? { ...paletteLabels, resume: REOPEN_AS_ADMIN } : paletteLabels), [paletteLabels, focusedRow?.elevated]);

  const reviewRef = useRef(review);
  reviewRef.current = review;
  const opening = useRef(false);
  const openReview = useCallback(
    async (tabId: string, task: Task) => {
      const ep = endpointRef.current;
      if (!ep || opening.current || reviewRef.current) return;
      opening.current = true;
      try {
        setReview({ endpoint: ep, tabId, task, changes: await changesFor(task, () => tasksApi.changes(ep, task.id)) });
      } catch (e) {
        announce(`Couldn't open the review: ${e instanceof ApiError ? e.message : String(e)}`);
      } finally {
        opening.current = false;
      }
    },
    [announce],
  );
  // Review the session in `tabId`, or say it isn't a task. What the state was when the key or button was pressed is read from refs.
  const stateRef = useRef({ infos, tasks, focusedId, launcherOpen, overlay, review, rows, closeAsk });
  stateRef.current = { infos, tasks, focusedId, launcherOpen, overlay, review, rows, closeAsk };
  // Does what a review request came to: opens the sheet, or says why not (it isn't a task, or the task list can't be loaded).
  const actOn = useCallback(
    async (target: ReviewTarget) => {
      const t = await resolveTarget(target, () => stateRef.current.infos, refreshTasks);
      if (t.kind === "open") void openReview(t.tabId, t.task);
      else announce(t.message);
    },
    [openReview, announce, refreshTasks],
  );
  const reviewSession = useCallback(
    (tabId: string | undefined) => {
      const s = stateRef.current;
      void actOn(reviewTarget(s.infos, tabId, s.tasks));
    },
    [actOn],
  );
  const reviewReason = (e: unknown) => (e instanceof Error ? e.message : String(e));
  // "Ask <agent> to fix them": the prompt is typed into the task's session, never sent (no Enter), and the terminal gets the focus.
  const askAgent = (text: string) => {
    const r = reviewRef.current;
    if (!r) return;
    const info = stateRef.current.infos.find((i) => i.tab_id === r.tabId);
    askAgentText(info, r.tabId, text, () => sessions.input(r.endpoint, r.tabId, text)).then(
      () => {
        pick(r.tabId);
        actions.focusTerminal();
      },
      (e: unknown) => announce(`Couldn't type that into the agent's terminal: ${reviewReason(e)}`),
    );
  };
  // "Add" on a marked region: saves the crop, then pastes its reference and comment into the session focused right now (an agent), or
  // puts them on the clipboard (a plain terminal). Never Enter. The terminal gets the focus once the popover has unmounted.
  const addRegion = async (r: { png: Blob; label: string; comment: string }): Promise<void> => {
    const ep = endpointRef.current;
    const { rows: current } = stateRef.current;
    const o = ownerRef.current;
    const id = o.tabId;
    const target = ep && id ? (o.shell ? SHELL_DELIVERY : deliveryFor(current.find((x) => x.id === id) ?? null, copiesOnlyOf(stateRef.current.infos.find((i) => i.tab_id === id)))) : null;
    if (!ep || !id || !target) throw new Error(o.shell ? SHELL_STARTING : "No terminal to add it to.");
    if ("refused" in target) throw new Error(target.refused);
    const text = regionText(r.label, r.comment);
    try {
      const saved = await saveAttachment(ep, id, r.png);
      if (target.via === "paste") await pasteAttachment(ep, id, { attachment: saved.name, text });
      else await navigator.clipboard.writeText(clipboardText(saved.reference, text));
    } catch (e) {
      const message = `Couldn't add the region: ${addFailure(e)}`;
      announce(message);
      throw new Error(message);
    }
    announce(noticeFor(target.via, target.name));
    setTimeout(toOwnerTerminal, 0);
  };
  // The side pane. Its state is `view.pane`, changed with `paneDispatch`; the tabs shown and changed are the focused session's, and an
  // ended session keeps its own. A session switch only swaps which tabs are drawn, so nothing here moves focus except the one that opens.
  const paneDispatch = useCallback((action: PaneAction) => dispatch({ type: "pane", action }), [dispatch]);
  // What the recent files are kept under: the shell panel's folder, or the project the focused session is in now.
  const paneProject = () => (ownerRef.current.shell ? panelTab?.cwd ?? "" : recentProjectOf(stateRef.current.infos, ownerRef.current.key));
  // The files with unsaved edits, by path: read from the core's drafts once the layout is known (a draft no tab shows, and over 30 days
  // old, is dropped first), then kept by each text tab's `onDirty`. A tab whose file is in it shows a dot. A tab that closes or goes to
  // another file leaves its path in, because its draft is kept; only a save or "Don't save" takes it out.
  const [unsaved, setUnsaved] = useState<ReadonlySet<string>>(() => new Set());
  const unsavedRef = useRef(unsaved);
  unsavedRef.current = unsaved;
  const osName = os ?? "windows";
  const noteDirty = useCallback((path: string, dirty: boolean) => setUnsaved((u) => withUnsaved(u, path, dirty, osName)), [osName]);
  const draftsRead = useRef(false);
  useEffect(() => {
    if (!settled || !loaded || !os || draftsRead.current) return;
    draftsRead.current = true;
    const paths = Object.values(viewRef.current.pane.sessions).flatMap((s) => s.tabs.filter((t) => !isBrowserTab(t)).map((t) => currentEntry(t).path));
    void listDrafts().then(async (found) => {
      const stale = staleDrafts(found, paths, Date.now(), os);
      await Promise.all(stale.map((p) => dropDraft(p)));
      const kept = found.filter((d) => !stale.includes(d.path)).map((d) => d.path);
      setUnsaved((u) => kept.reduce((acc, p) => withUnsaved(acc, p, true, os), u));
    });
  }, [settled, loaded, os]);
  // Closing one tab whose file is unsaved asks first (the x button, a middle click, Delete in the strip, "Close tab"). Quitting, closing a
  // session and hiding the pane never ask: the draft keeps the edits.
  const [saveAsk, setSaveAsk] = useState<{ session: string; paneTab: string; path: string; from: "strip" | "pane" | null } | null>(null);
  const askToClose = (session: string, tab: PaneTab): boolean => {
    const entry = currentEntry(tab);
    if (tabCloseAsk({ id: tab.id, path: entry.path, kind: tabKind(isBrowserTab(tab), entry.path) }, unsavedRef.current, osName) !== "ask") return false;
    const shown = tabsOf(viewRef.current.pane, session);
    if (activeIn(shown, panelOf(tab)) !== tab.id) paneDispatch({ type: "select", session, paneTab: tab.id });
    setSaveAsk({ session, paneTab: tab.id, path: entry.path, from: askedFrom(document.activeElement) });
    return true;
  };
  const closeAskedTab = (ask: { session: string; paneTab: string; from: "strip" | "pane" | null }) => {
    const shown = tabsOf(viewRef.current.pane, ask.session);
    const tab = shown.tabs.find((t) => t.id === ask.paneTab);
    if (!tab) return;
    paneDispatch({ type: "close", session: ask.session, paneTab: ask.paneTab });
    announce(closedText(paneTabName(tab, tabTitles(shown.tabs))));
    // The dialog gave focus back to the tab it was asked from, which is going. After a save the close is drawn later than the next
    // frame, so focus waits for it. A close asked from the strip leaves the keyboard on the strip.
    if (ask.from !== null) focusPane(panelOf(tab), ask.paneTab, ask.from);
  };
  // A tab that was not on screen mounts when it is selected, and its draft is read a moment later: wait for it, up to two seconds.
  const loadedText = async (key: string): Promise<SaveCommands | null> => {
    let text: SaveCommands | null = null;
    for (let i = 0; i < 40; i++) {
      text = textTabs.current.get(key)?.saving() ?? null;
      if (text?.dirty()) return text;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    return text;
  };
  const answerSaveAsk = (choice: SaveChoice) => {
    const ask = saveAsk;
    setSaveAsk(null);
    // Cancel: the dialog's own focus handling gives the keyboard back to where it was.
    if (ask === null || choice === "cancel") return;
    const key = ownerPageKey(ask.session, ask.paneTab, pagesIdRef.current);
    if (choice === "discard") {
      // Through the tab's own draft queue, so the flush when the tab goes cannot write the draft back.
      const text = textTabs.current.get(key)?.saving();
      if (text) text.discard();
      else void dropDraft(ask.path);
      setUnsaved((u) => withUnsaved(u, ask.path, false, osName));
      return closeAskedTab(ask);
    }
    void (async () => {
      const text = await loadedText(key);
      if (text !== null && (await text.save())) return closeAskedTab(ask);
      // Refused, conflicting or read-only: the tab stays open with its status line or bar, and the keyboard goes back to the editor.
      if (text === null) announce(`${lastSegment(ask.path)} couldn't be saved.`);
      text?.focus();
    })();
  };
  // `stade open`: every frame lists the requests still waiting. Each becomes a background tab and is answered; the pane is never shown
  // and focus never moves. `answered` keeps what was said to each request still in the list, so a frame delivered twice applies once and
  // a lost answer is sent again with the next frame (the core ignores an answer it already has).
  // The app's own origins, which a page may never open (`own_origins` in src-tauri/src/browser/mod.rs): the dev server under `tauri dev`
  // (an installed build is loaded from `http://tauri.localhost/`, which the shell refuses anyway, and names no other origin) and the
  // local API.
  const ownOrigins = (): [string, number][] => ownOriginsOf(window.location, endpointRef.current?.port ?? null, import.meta.env.DEV);
  const answered = useRef(new Map<number, PaneOpenDone>());
  // The sessions told that their tabs are full, so a hook's files meeting the limit are said once, not once per file.
  const limitTold = useRef<ReadonlySet<string>>(new Set());
  // The sessions with a tab `stade open` added that nobody has looked at yet: the title bar's pane button shows a dot for them.
  const [paneNews, newsDispatch] = useReducer(newsReducer, new Set<string>() as ReadonlySet<string>);
  // A session that has room is no longer told, on every pane change and not only on a frame that carries opens: a session told, then
  // given room, then refilled and refused within one frame must hear the line again.
  useEffect(() => {
    if (!settled || !loaded) return;
    limitTold.current = limitNews(limitTold.current, [], view.pane).told;
  }, [view.pane, settled, loaded]);
  useEffect(() => {
    const waiting = new Set(opens.map((o) => o.id));
    for (const id of answered.current.keys()) if (!waiting.has(id)) answered.current.delete(id);
    const ep = endpointRef.current;
    if (!settled || !loaded || !ep || opens.length === 0) return;
    const taken = takeOpens(viewRef.current.pane, opens, new Set(answered.current.keys()), {
      owner: (id) => {
        if (id === panelIdRef.current) return { key: SHELL_OWNER, project: panelTab?.cwd ?? "" };
        const r = rows.find((x) => x.id === id);
        return r ? { key: id, project: recentProjectOf(infos, id) } : null;
      },
      shown: owner.key,
      onScreen: panelsOn,
      refuses: (url) => shellRefuses(url, ownOrigins()),
    });
    const repeat = opens.flatMap((o) => answered.current.get(o.id) ?? []);
    for (const a of taken.actions) paneDispatch(a);
    if (taken.news.length > 0) newsDispatch({ type: "add", items: taken.news });
    for (const d of taken.done) answered.current.set(d.id, d);
    // The announcer holds one notice at a time, so a frame's tabs are said together.
    // The limit is said once per owner, and only for the owner on screen; another one isn't marked told, so it hears the line
    // when a later frame meets its limit while it is on screen. Each line is the one of the key told (the shell panel's or a session's).
    const limit = limitNews(limitTold.current, taken.full, taken.view, (s) => s === owner.key);
    limitTold.current = limit.told;
    const said = limit.say.length > 0 ? [...taken.said, ...limit.say.map(tabLimitText)] : taken.said;
    if (said.length > 0) announce(said.join(" "));
    const reply = [...taken.done, ...repeat];
    if (reply.length > 0) void opensApi.done(ep, reply).catch(() => {});
    // eslint-disable-next-line react-hooks/exhaustive-deps -- a frame is applied when it arrives; the rest is read as it stands.
  }, [opens, settled, loaded]);
  // A tab loses its "new" mark as soon as it is in front of the person: its panel on screen of the owner on screen. That clears
  // the panel's news and, when the panel's selected tab is marked, the tab's own mark. A panel that is hidden keeps both.
  const unseenOn = unseenPanels(view.pane, owner.key, panelsOn);
  const seenKey = `${panelsOn.join(",")}|${unseenOn.join(",")}`;
  useEffect(() => {
    for (const panel of panelsOn) newsDispatch({ type: "seen", session: owner.key, panel });
    for (const panel of unseenOn) paneDispatch({ type: "seen", session: owner.key, panel });
    // eslint-disable-next-line react-hooks/exhaustive-deps -- `seenKey` names the panels on screen and those with a marked selected tab.
  }, [seenKey, owner.key, paneNews, paneDispatch]);
  // A session that is gone from the list is forgotten (derived from `rows`; the core's closed list is a different thing).
  useEffect(() => {
    if (!loaded) return;
    const only = { type: "only", sessions: new Set([...rows.map((r) => r.id), SHELL_OWNER]) } as const;
    // Sent only when it forgets something (#558), as for the starting texts.
    if (newsReducer(paneNews, only) !== paneNews) newsDispatch(only);
  }, [rows, loaded, paneNews]);
  // A new tab, or the file's own tab; shows the pane and moves focus into it. False when it was refused (and said so).
  const openInPane = (target: OpenTarget): boolean => {
    const session = ownerRef.current.key;
    const check = openCheck(viewRef.current.pane, session, target.path);
    if (check !== "ok") {
      announce(check === "refused" ? tabLimitText(session) : NO_SESSION_TO_OPEN);
      return false;
    }
    const panel = panelOfPath(target.path);
    paneDispatch({ type: "open", session, project: paneProject(), target });
    announce(openedText(lastSegment(target.path), panel));
    // The keyboard may still be in the narrow tree (Browse…, the palette): the file takes the tree's place, as an open from the tree does.
    if (panel === "files") filesPanel.current?.showFile();
    focusPane(panel);
    return true;
  };
  // An open from the file tree or its search results: a preview tab (the panel's own, which the next preview replaces) unless the
  // person kept it (Enter, a double-click) or the setting is off. A preview tab holding unsaved edits is kept first, so nothing replaces it.
  const openFromTree = ({ path, line, keep }: { path: string; line?: number; keep: boolean }): void => {
    const session = ownerRef.current.key;
    const pane = viewRef.current.pane;
    const flag = treeOpen({ previewTabs: (filesSettings ?? FILES_DEFAULTS).preview_tabs, keep });
    const panel = panelOfPath(path);
    const current = !flag.preview ? undefined : previewTab(tabsOf(pane, session), panel);
    const kept = current !== undefined && keepFirst(current, (p) => isUnsaved(unsavedRef.current, p, osName));
    const check = openCheck(pane, session, path, flag.preview && current !== undefined && !kept);
    if (check !== "ok") return announce(check === "refused" ? tabLimitText(session) : NO_SESSION_TO_OPEN);
    if (current !== undefined && kept) paneDispatch({ type: "keep", session, paneTab: current.id });
    paneDispatch({ type: "open", session, project: paneProject(), target: line === undefined ? { path } : { path, line }, ...flag });
    announce(openedText(lastSegment(path), panel));
  };
  // The Files menu's choices. Every setting writes through `useFilesSettings`, as Settings → Files does.
  const runFilesMenu = (itemId: string): void => {
    const choice = filesMenuChoice(itemId);
    if (choice === null) return;
    if (choice.kind === "goToFile") return openFromPane();
    if (choice.kind === "collapse") return filesPanel.current?.collapseAll();
    if (choice.kind === "tree") return announce(filesSaid(choice, filesPanel.current?.toggleTree() ?? false));
    const settings = filesSettings ?? FILES_DEFAULTS;
    if (choice.kind === "position") {
      return void setFilesSetting({ tree_position: choice.position }).then(
        () => announce(filesSaid(choice)),
        () => announce("The setting wasn't saved."),
      );
    }
    if (choice.kind === "tabSize") {
      return void setFilesSetting({ tab_size: choice.size }).then(
        () => announce(filesSaid(choice)),
        () => announce("The setting wasn't saved."),
      );
    }
    const on = !settings[choice.key];
    void setFilesSetting({ [choice.key]: on }).then(
      () => announce(filesSaid(choice, on)),
      () => announce("The setting wasn't saved."),
    );
  };
  // What the terminal's Ctrl+click and the viewers get: one stable function that calls the latest `openInPane`.
  const openInPaneRef = useRef(openInPane);
  openInPaneRef.current = openInPane;
  const paneOpener = useCallback((target: OpenTarget) => void openInPaneRef.current(target), []);
  // A web address as a browser tab in the side pane, or the tab already showing it; a blank page always gets a new tab. Refused (and
  // said so) for an address a page may not hold and for the 33rd tab. The keyboard goes into the page,
  // or to the address box of a new blank tab.
  const addressBars = useRef(new Map<string, UrlBarHandle>());
  const focusAddressSoon = (key: string) => {
    let frames = 0;
    const attempt = () => {
      const bar = addressBars.current.get(key);
      if (bar) return void bar.focusAddress();
      // The new tab takes a frame to be drawn.
      if (++frames < 4) requestAnimationFrame(attempt);
    };
    requestAnimationFrame(attempt);
  };
  const openPageInPane: OpenPageInPane = (url, opts) => {
    const session = ownerRef.current.key;
    const pane = viewRef.current.pane;
    const check = pageOpenCheck(pane, session, url, ownOrigins());
    if (check !== "ok") {
      announce(check === "no-session" ? NO_SESSION_TO_OPEN : check === "limit" ? tabLimitText(session) : PAGE_REFUSED);
      return false;
    }
    const action: PaneAction = { type: "openPage", session, url };
    const opened = activeTab(paneReducer(pane, action), session, "browser");
    paneDispatch(action);
    announce(pageOpenedText(url));
    if (opts?.focus === "address" && opened) focusAddressSoon(ownerPageKey(session, opened.id, pagesIdRef.current));
    else focusPane("browser");
    return true;
  };
  const openPageRef = useRef(openPageInPane);
  openPageRef.current = openPageInPane;
  const pageOpener = useCallback<OpenPageInPane>((url, opts) => openPageRef.current(url, opts), []);
  // "Clear the browser's data…" asks first; "Clear data" clears the profile and says how it went.
  const [clearData, setClearData] = useState<"ask" | "busy" | null>(null);
  const clearBrowserData = async (): Promise<void> => {
    setClearData("busy");
    try {
      await browser.clearData();
      // Under "Never keep" the pages' cookies live in memory: the pages are made again, with no line of their own.
      reloadPrivate();
      announce("Cleared the browser's data.");
    } catch {
      announce("Couldn't clear the browser's data.");
    }
    setClearData(null);
  };
  // "Browse…": the system's file dialog, to pick any file for the side pane. The command, the + menu's row and the empty pane's
  // button all call it. The dialog starts where the session is and is modal to the window, so the session it was asked from is
  // the one the file opens in. A file the core refuses to read shows the viewer's own message in its tab.
  // Where the file dialogs and Instructions start (`startDirOf`). The shell panel's is the directory it started in: the core
  // sends nothing of where it is now.
  const dialogDir = (): StartDir => {
    const o = ownerRef.current;
    return o.shell ? panelTab?.cwd : startDirOf(stateRef.current.infos.find((i) => i.tab_id === o.key));
  };
  const browseFile = (): void => {
    pickFile(pickerStartOf(dialogDir())).then(
      (path) => {
        if (path !== null) openInPaneRef.current({ path });
      },
      () => announce("Couldn't open the file dialog."),
    );
  };
  // "Open HTML file…": the same dialog as Browse…, filtered to HTML files; the file opens in the Browser panel's viewer.
  const openHtmlFile = (): void => {
    pickFile(pickerStartOf(dialogDir()), "html").then(
      (path) => {
        if (path !== null) openInPaneRef.current({ path });
      },
      () => announce("Couldn't open the file dialog."),
    );
  };
  // A layout with no stack saved gets the one its tabs imply written down once a session is on screen with the pane open.
  useEffect(() => {
    if (shouldPin(view.pane, owner.key, settled && loaded)) paneDispatch({ type: "pin", session: owner.key });
    // eslint-disable-next-line react-hooks/exhaustive-deps -- `shouldPin` reads these and nothing else.
  }, [view.pane.open, view.pane.panels, owner.key, settled, loaded]);
  // An expanded panel covers its owner's terminal, and a covered terminal can't take the keyboard. However the owner got here (a
  // session's row, the cursor, the palette, the tray, a restart), a keyboard left on the covered terminal or on nothing goes into
  // the panel. One that is somewhere drawn stays: a sidebar row that was clicked, a sheet, the panel itself. `focusToken` is every
  // "back to the terminal" (`actions.focusTerminal`, after a launcher or a sheet closes): under an expanded panel that is the panel.
  // A terminal stays drawn, and takes the keyboard, until the layout's motion ends, so the window calls this again once the
  // terminals are hidden (`onTerminalsCovered`).
  const keyboardIntoExpanded = (): void => {
    const pane = viewRef.current.pane;
    const expanded = stackOf(pane, ownerRef.current.key).expanded;
    // History takes the pane's place: there is no panel to go into.
    if (expanded === null || !pane.open || mainViewRef.current !== "sessions") return;
    if (keyboardLost(document.activeElement, document.body)) focusPane(expanded);
  };
  // The session's terminal asked for (`focusToken`), or another session selected, under the shell panel's expanded panel: the pane
  // goes to the session, as it did when that terminal could take the keyboard and the focus moved the owner. The keyboard is let go
  // first, so the session's terminal, or its own expanded panel, takes it once the session's pane is drawn.
  const tokenSeen = useRef(focusToken);
  const sessionSeen = useRef(focusedId);
  useEffect(() => {
    const asked = tokenSeen.current !== focusToken || sessionSeen.current !== focusedId;
    tokenSeen.current = focusToken;
    sessionSeen.current = focusedId;
    if (asked && handsToSession({ shellOwner: ownerRef.current.shell, expanded: document.querySelector("[data-expanded]") !== null, hasSession: focusedId !== undefined })) {
      if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
      setOwnerPref("session");
      return;
    }
    keyboardIntoExpanded();
    // eslint-disable-next-line react-hooks/exhaustive-deps -- it runs when the owner or its expansion changes, not on every focus.
  }, [owner.key, stack.expanded, view.pane.open, focusToken, focusedId]);
  // Where the keyboard goes when the pane lets go of it: the owner's terminal. A session's terminal is the selected one; the shell
  // panel's is its own (or, with the panel not drawn, the main area, which holds no owner). Never `actions.focusTerminal()` on the
  // shell's path: that focus would flip the owner to the session.
  const toOwnerTerminal = (): void => {
    if (!ownerRef.current.shell) return actions.focusTerminal();
    if (shellShownRef.current) {
      // Folded for lack of room, the panel draws no terminal: open it first, as its command does.
      if (shellAutoFolded(document)) setShellForced(true);
      return focusShellTerminal(document);
    }
    document.querySelector<HTMLElement>(".window__main")?.focus();
  };
  const keysOf = (panel: PanelId) => shortcutLabel(commandById(PANEL_COMMAND[panel]).binding!, os ?? "windows");
  // A panel's key, its title-bar button, the cursor's release on it and its x: blocked as the pane's switch is; else the panel shows
  // (the keyboard goes into it) or hides (the keyboard goes where `hideFocus` says, never to the page body).
  const togglePanel = (panel: PanelId) => {
    const session = ownerRef.current.key;
    if (paneToggleOutcome(mainViewRef.current !== "sessions") === "blocked") return announce(PANE_NOT_WITH_HISTORY);
    const pane = viewRef.current.pane;
    const { shows } = panelToggleOutcome(pane, session, panel);
    // An expansion isn't a narrow window: a switch that hides the panel under the keyboard ends it, so only a narrow window covers after.
    const covers = document.querySelector('[data-pane="cover"]:not([data-expanded])') !== null;
    const action: PaneAction = { type: "panel", panel, session };
    const staying = onScreen(paneReducer(pane, action), session);
    paneDispatch(action);
    if (shows) return focusPane(panel);
    announce(panelHiddenText(panel));
    const to = hideFocus(panel, panelFocusRef.current, covers, staying);
    if (to.to === "terminal") setTimeout(toOwnerTerminal, 0);
    else if (to.to === "panel") focusPane(to.panel);
  };
  // The pane's four commands. Ctrl+Tab and the palette's next and previous tab leave focus where it is, except where that would
  // be on something no longer drawn (paneTabFocus).
  const paneRun = (shortcut: Extract<SessionShortcut, { kind: "preview" | "paneTab" | "closePaneTab" | "browse" }>) => {
    const pane = viewRef.current.pane;
    const session = ownerRef.current.key;
    switch (shortcut.kind) {
      case "preview": {
        const action: PaneAction = { type: "toggle", session };
        const next = paneReducer(pane, action);
        paneDispatch(action);
        // Shown: the keyboard goes to the panel a tab command would act on among those now on screen. Hidden: to the owner's terminal.
        const into = next.open ? commandPanel(onScreen(next, session), panelFocusRef.current, lastTabPanel.current, (p) => panelTabs(next, session, p).length > 0) : null;
        if (into !== null) focusPane(into);
        else setTimeout(toOwnerTerminal, 0);
        return;
      }
      case "paneTab": {
        const panel = currentPanel();
        const outcome = paneTabOutcome(pane, session, panel);
        if (outcome === "none") return announce(noTabText(panel, mainViewRef.current !== "sessions"));
        const from = document.activeElement?.closest('[data-nav-side] [role="tabpanel"]') != null ? "panel" : "elsewhere";
        // Where the keyboard goes: into the panel that stepped, or into the one a shown pane opens on (the one that has the keyboard, else the last that had it).
        let into: PanelId | null = panel;
        if (outcome === "show") {
          const action: PaneAction = { type: "show", session };
          const next = paneReducer(pane, action);
          into = commandPanel(onScreen(next, session), panelFocusRef.current, lastTabPanel.current, (p) => panelTabs(next, session, p).length > 0);
          paneDispatch(action);
        } else if (panel !== null) paneDispatch({ type: "step", session, panel, by: shortcut.by });
        // Asked once the change is drawn: whether the pane covers the terminal is the window's to say (`data-pane`).
        setTimeout(() => {
          const covers = document.querySelector('[data-pane="cover"]') !== null;
          if (into !== null && paneTabFocus({ outcome, from, covers })) focusPane(into);
        }, 0);
        return;
      }
      case "closePaneTab": {
        const panel = currentPanel();
        const closing = closeTabOutcome(pane, session, panel);
        if (!closing || panel === null) return announce(closeNothingText(pane, session, panel, mainViewRef.current !== "sessions", paneKeys()));
        const asked = tabsOf(pane, session).tabs.find((t) => t.id === closing.paneTab);
        if (asked && askToClose(session, asked)) return;
        const inside = panelFocusRef.current === panel;
        paneDispatch({ type: "close", session, paneTab: closing.paneTab });
        const closed = tabsOf(pane, session).tabs.find((t) => t.id === closing.paneTab);
        announce(closedText(closed ? paneTabName(closed, tabTitles(tabsOf(pane, session).tabs)) : lastSegment(closing.path)));
        // A closed tab's body takes focus with it; the panel keeps the keyboard if it had it (its next tab, or its empty state's button).
        if (inside) focusPane(panel);
        return;
      }
      case "browse":
        return browseFile();
    }
  };
  // Esc or Ctrl+Shift+Tab in a pane tab: to the terminal, and in a window where the pane covers the terminal the pane goes too.
  const paneKeys = () => shortcutLabel(commandById("preview").binding!, os ?? "windows");
  // Returns what it did: hid the pane, put the owner's expanded panel back beside the terminal, or only moved the keyboard. `say: false`
  // is for a caller with a line of its own to say with it (the cursor's receipt).
  const toTerminalFromPane = (say = true): "hide" | "restore" | "focus" => {
    const covers = document.querySelector('[data-pane="cover"]') !== null;
    const expanded = document.querySelector("[data-expanded]") !== null;
    const outcome = leavePaneOutcome({ covers, expanded, alone, shellShown: shellShownRef.current });
    const session = ownerRef.current.key;
    const panel = stackOf(viewRef.current.pane, session).expanded;
    if (outcome === "restore" && panel !== null) {
      paneDispatch({ type: "expand", panel, session });
      // The terminal is suspended until the change is drawn, so the keyboard goes to it after.
      setTimeout(toOwnerTerminal, 0);
      if (say) announce(besideAgainText(panel));
      return "restore";
    }
    if (outcome !== "hide" || !viewRef.current.pane.open) {
      toOwnerTerminal();
      return "focus";
    }
    paneRun({ kind: "preview" });
    if (say) announce(paneHiddenText(paneKeys()));
    return "hide";
  };
  // Resume needs a tab's bar seen (#541): the tab is chosen, and a pane that still covers the terminals goes, as Esc from it would.
  // Asked once the choice is drawn: the pane is the tab's own, and whether it covers is the window's to say (`data-pane`).
  toTerminalFromPaneRef.current = toTerminalFromPane;
  revealRef.current = (id: string) => {
    pickRef.current(id);
    setTimeout(() => {
      const covered = () => document.querySelector('[data-pane="cover"]') !== null;
      if (!covered()) return;
      // Leaving the Sidebar Shell's pane ends on the shell's terminal, so the next Enter would go to the shell: the pane is the
      // session's first. Its own pane may cover nothing, and then its terminal (or its bar) takes the keyboard.
      if (ownerRef.current.shell) {
        if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
        flushSync(() => setOwnerPref("session"));
        if (!covered()) return actions.focusTerminal();
      }
      toTerminalFromPaneRef.current();
    }, 0);
  };
  const paneRunRef = useRef(paneRun);
  paneRunRef.current = paneRun;
  const togglePanelRef = useRef(togglePanel);
  togglePanelRef.current = togglePanel;
  // The + menu: where it opened and the button that opened it.
  const [browserMenu, setBrowserMenu] = useState<{ anchor: { x: number; y: number }; opener: HTMLElement } | null>(null);
  const [plusMenu, setPlusMenu] = useState<{ anchor: { x: number; y: number }; opener: HTMLElement } | null>(null);
  // The empty Files panel and the + menu list the project's recent files, without those found to be gone.
  const paneProjectNow = owner.shell ? panelTab?.cwd ?? "" : recentProjectOf(infos, owner.key);
  const goneFiles = useGoneFiles(recentCandidates(view.pane, paneProjectNow, owner.key), `${owner.key}\n${paneProjectNow}`, {
    panel: panelsOn.includes("files") && panelTabs(view.pane, owner.key, "files").length === 0,
    menu: plusMenu !== null,
  });
  // The Files menu (the strip's ⋯ button), the Files panel's handle and the Files settings (Settings → Files writes the same values).
  const [filesMenu, setFilesMenu] = useState<{ anchor: { x: number; y: number }; opener: HTMLElement } | null>(null);
  const filesPanel = useRef<FilesPanelHandle | null>(null);
  // The Changes menu (its ⋯ button): the panel draws it, since it holds the settings, the files and the refresh. The strip's title is the panel's summary.
  const [changesMenu, setChangesMenu] = useState<{ anchor: { x: number; y: number }; opener: HTMLElement } | null>(null);
  const [changesSummary, setChangesSummary] = useState("Changes");
  const { settings: filesSettings, failed: filesSettingsFailed, set: setFilesSetting } = useFilesSettings();
  const filesPrefs = useMemo(() => editorPrefsOf(filesSettings), [filesSettings]);
  // The home folder, so the Files panel's path bar starts a file under it and outside the project at `~`; null until the system answers.
  const [home, setHome] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    homeDir().then(
      (h) => live && setHome(h),
      () => {},
    );
    return () => {
      live = false;
    };
  }, []);
  // Files dropped from the system: on a terminal each path is pasted into that session (never Enter); on the side pane every file opens
  // as a tab, in order. A paused or an ended session is refused before anything is pasted. A window covered by the launcher or a dialog
  // takes no drop at all.
  const dropPaths = async (target: DropTarget, paths: string[]): Promise<void> => {
    const s = stateRef.current;
    const cover = dropCover({ launcherOpen: s.launcherOpen, overlay: s.overlay, review: s.review !== null, closeAsk: s.closeAsk !== null, modal: modalOnScreen(document) });
    if (cover !== null) return announce(coverText(cover));
    if (target.kind === "pane") {
      const session = ownerRef.current.key;
      const project = paneProject();
      // Every file is checked first; the plan follows the reducer, so a drop of many files meets the 32-tab limit at the right file.
      const checked: { path: string; ok: boolean }[] = [];
      for (const path of paths) checked.push({ path, ok: (await statFile(path).catch(() => null))?.kind === "ok" });
      const plan = dropPlan(viewRef.current.pane, session, project, checked);
      for (const action of plan.actions) paneDispatch(action);
      const panel = plan.last === null ? null : panelOfPath(plan.last);
      if (plan.refused) announce(tabLimitText(session));
      else if (plan.last !== null && panel !== null) announce(openedText(lastSegment(plan.last), panel));
      else announce(FOLDER_REFUSED);
      if (panel === "files") filesPanel.current?.showFile();
      if (panel !== null) focusPane(panel);
      return;
    }
    return pasteInto(target.tabId, paths);
  };
  // Pastes the paths into that session (never Enter), says so and moves the keyboard to it: a drop on a terminal, and the tree's
  // "Paste path into <session>".
  const pasteInto = async (tabId: string, paths: string[]): Promise<void> => {
    const ep = endpointRef.current;
    const delivery = ep ? deliveryTo(tabId, stateRef.current.rows, panelIdRef.current) : null;
    if (!ep || !delivery) return announce("No terminal to add it to.");
    if (delivery.refused !== undefined) return announce(delivery.refused);
    let skipped: SkippedPath[] = [];
    try {
      // A WSL tab can't open some files; the core types the rest and answers which it left out and why.
      skipped = (await pastePaths(ep, tabId, paths))?.skipped ?? [];
    } catch (e) {
      return announce(`Couldn't paste the path: ${addFailure(e)}`);
    }
    announce(pasteNotice(paths, skipped, delivery.name));
    focusDelivered(tabId, delivery);
  };
  const focusDelivered = (tabId: string, delivery: { name: string; panel?: true }) => {
    if (delivery.panel) return focusShellTerminal(document);
    pick(tabId);
    setTimeout(() => actions.focusTerminal(), 0);
  };
  // The Changes panel's Send and Review: the comments' text goes into the session's prompt (or onto the clipboard), never Enter.
  const changesPanel = useRef<ChangesHandle | null>(null);
  const sendComments = async (session: string, delivery: Delivery | null, text: string, count: number, left = 0): Promise<SendResult> => {
    const result = await runSend({ delivery, count, message: text, post: (t) => postComments(session, t), write: (t) => navigator.clipboard.writeText(t) });
    // GitHub's picked comments that didn't fit the send stay picked, and the notice says so, sent or not.
    announce(sendNotice(result.notice, left));
    if (result.focus && delivery !== null) focusDelivered(session, session === panelIdRef.current ? { name: delivery.name, panel: true } : { name: delivery.name });
    return result;
  };
  const reviewChanges = async (session: string, agent: string | null, base: string | null): Promise<void> => {
    const delivery = deliveryFor(stateRef.current.rows.find((r) => r.id === session) ?? null, copiesOnlyOf(stateRef.current.infos.find((i) => i.tab_id === session)));
    if (delivery === null) return announce("No terminal to ask.");
    if ("refused" in delivery) return announce(`${delivery.refused.replace(/\.$/, "")}, so nothing was typed.`);
    const result = await runReview({ name: delivery.name, base, command: reviewCommandOf(agent), ask: (b) => askReview(session, b) });
    announce(result.notice);
    if (result.done) focusDelivered(session, { name: delivery.name });
  };
  // An image pasted into a terminal (Ctrl+V): saved, and its reference pasted into that session, agent or shell. Never Enter.
  const addImage = async (tabId: string, image: Blob): Promise<void> => {
    const ep = endpointRef.current;
    const delivery = ep ? deliveryTo(tabId, stateRef.current.rows, panelIdRef.current) : null;
    if (!ep || !delivery) return announce("No terminal to add it to.");
    if (delivery.refused !== undefined) return announce(delivery.refused);
    try {
      const saved = await saveAttachment(ep, tabId, await toPng(image));
      await pasteAttachment(ep, tabId, { attachment: saved.name, text: "" });
    } catch (e) {
      return announce(`Couldn't add the image: ${addFailure(e)}`);
    }
    announce(`Added the image to ${delivery.name}.`);
    focusDelivered(tabId, delivery);
  };
  // Capture screen region: the system's snipping tool, then the image it left on the clipboard goes to the focused session through
  // addImage. The focus watcher runs only while a capture does; a second press while one runs hears the core's "already running"
  // sentence and starts no second watcher. Every way out ends in a notice, and a text copy during the wait is never the capture (the core).
  const stopWatch = useRef<(() => void) | null>(null);
  const runCapture = async (): Promise<void> => {
    const tabId = stateRef.current.focusedId;
    const refused = captureRefusal(tabId, stateRef.current.rows);
    if (refused !== null || !tabId) return announce(refused ?? "No terminal to add it to.");
    const watching = stopWatch.current !== null;
    if (!watching) {
      announce(CAPTURE_WAIT_NOTICE);
      stopWatch.current = watchFocusCancel(() => void cancelCapture().catch(() => undefined));
    }
    let arrived: boolean;
    try {
      arrived = await captureScreenRegion();
    } catch (e) {
      return announce(captureFailure(e));
    } finally {
      if (!watching) {
        stopWatch.current?.();
        stopWatch.current = null;
      }
    }
    if (!arrived) return announce(CAPTURE_CANCELLED_NOTICE);
    let image: Blob | null;
    try {
      image = await readClipboardImage();
    } catch (e) {
      return announce(`Couldn't add the image: ${captureFailure(e)}`);
    }
    if (!image) return announce("Couldn't add the image: the clipboard has no image.");
    await addImage(tabId, image);
  };
  const runCaptureRef = useRef(runCapture);
  runCaptureRef.current = runCapture;
  useEffect(() => () => stopWatch.current?.(), []);
  // The terminal under a dragged file gets the dashed outline and its label (Drop.css).
  const dropOver = useRef<Element | null>(null);
  const dropHover = (target: DropTarget | null) => {
    let next: Element | null = null;
    let label = "";
    if (target?.kind === "terminal") {
      const host = Array.from(document.querySelectorAll("[data-drop-tab]")).find((h) => h.getAttribute("data-drop-tab") === target.tabId);
      const name = deliveryTo(target.tabId, stateRef.current.rows, panelIdRef.current)?.name;
      next = host ?? null;
      label = `Drop to paste the path into ${name ?? "the terminal"}`;
    } else if (target) {
      next = document.querySelector("[data-drop-pane]");
      label = "Drop to open in the side pane";
    }
    if (dropOver.current && dropOver.current !== next) {
      dropOver.current.removeAttribute("data-drop-over");
      dropOver.current.removeAttribute("data-drop-label");
    }
    next?.setAttribute("data-drop-over", "");
    next?.setAttribute("data-drop-label", label);
    dropOver.current = next;
  };
  useFileDrop({ onPaths: (t, p) => void dropPaths(t, p), onHover: dropHover });
  // A close question with nothing left to ask is taken down, as Cancel does; it never closes the tab (`closeBarStale`).
  useEffect(() => {
    if (closing !== null && closeBarStale({ id: closing, focusedId, infos })) actions.cancelClose();
  }, [closing, focusedId, infos, actions]);
  // The same for the restart bar and the Pause bar (they share the terminal's bar slot); a close question and either of them are never
  // up together. A session that askRestart or pauseSession is bringing on screen is not focused yet for a render or two
  // (the selection lands after the click's update); that is not a move away, as long as the focus has not moved since the question.
  const showingForRestart = useRef<{ id: string; from: string | undefined } | null>(null);
  const slotId = restarting?.id ?? restartLoading ?? pauseBar?.id ?? null;
  const slotSession = infos.find((i) => i.tab_id === slotId);
  useEffect(() => {
    const pending = showingForRestart.current;
    if (slotId === null || pending?.id !== slotId || focusedId === slotId) showingForRestart.current = null;
    if (slotId === null) return;
    const showing = pending?.id === slotId && focusedId === pending.from ? pending.id : null;
    const ids = infos.map((i) => i.tab_id);
    if (restarting !== null || restartLoading !== null) {
      if (restartBarStale({ id: slotId, closing, focusedId, ids, showing })) actions.cancelRestart();
    } else if (pauseBar !== null && pauseBarStale({ id: slotId, closing, focusedId, ids, showing, kind: pauseBar.kind, paused: slotSession?.paused === true })) {
      actions.cancelPause();
    }
  }, [slotId, restarting, restartLoading, pauseBar, slotSession?.paused, closing, focusedId, infos, actions]);
  useEffect(() => {
    // The session went away, or the window shrank to a layout without the sidebar's rows.
    if (renaming !== null && (!sidebarExpanded || !infos.some((i) => i.tab_id === renaming))) actions.cancelRename({ refocus: false });
  }, [renaming, infos, sidebarExpanded, actions]);
  // Escape cancels the bar from anywhere. Captured, so it never reaches the terminal: Escape would interrupt the agent the bar is about.
  const barOpen = closing !== null || restarting !== null || restartLoading !== null || pauseBar !== null;
  useEffect(() => {
    if (!barOpen || overlay === "departures" || overlay === "settings") return;
    const onEscape = (e: KeyboardEvent) => {
      // An open row menu has its own Escape, which closes it and nothing else.
      if (!cancelsCloseBar(e, true) || inMenu(e.target)) return;
      e.preventDefault();
      e.stopPropagation();
      actions.cancelClose();
      actions.cancelRestart();
      actions.cancelPause();
    };
    window.addEventListener("keydown", onEscape, true);
    return () => window.removeEventListener("keydown", onEscape, true);
  }, [barOpen, overlay, actions]);

  const selectedRef = useRef(focusedId);
  selectedRef.current = focusedId;
  const jumpPrompt = useCallback((by: -1 | 1) => {
    const tabId = selectedRef.current;
    if (tabId !== undefined) setPromptJump({ token: ++jumpCount.current, by, tabId });
  }, []);
  const onPromptJump = useCallback(
    (by: -1 | 1, result: { index: number; total: number; exit: number | null } | null) => {
      announce(jumpWords(by, result));
    },
    [announce],
  );

  // The shell panel in the sidebar. Its shell is a pty the core keeps out of the tab list. It is asked for as soon as the window is ready
  // (settled and loaded, shown or not), in the current directory of the tab in focus then, else that tab's folder (with no session open,
  // in the profile's folder or the default folder, which the core picks), and is never moved after that. It is asked for again when it
  // ends. Hiding and showing the panel is no longer a retry: the shell keeps running and the same terminal comes back. "Open as a session"
  // turns the shell into a tab; the panel then has no shell, and asks for a fresh one (for whatever tab is focused by then). `cwd` is the
  // full folder the core chose; `profileName` is the running shell's, for the panel's header.
  // What the panel asks for now: the focused tab's folder and id, the default folder (no session open), or nothing yet.
  const shellAsk = shellPanelAsk({ ready: settled && loaded, sessions: infos.length, focused: focusedInfo });
  const shellAskRef = useRef(shellAsk);
  shellAskRef.current = shellAsk;
  const shellAskKind: "wait" | "default" | "session" = shellAsk === null ? "wait" : shellAsk.cwd === null ? "default" : "session";
  const asking = useRef<Endpoint | null>(null);
  // When the panel's shell ended lately, so a shell that dies at once is not started again for ever (see shellRespawn).
  const exitsRef = useRef<number[]>([]);
  useEffect(() => {
    const ask = shellAskRef.current;
    // Not before the settings are read: the shell keeps the colour it starts with for as long as it lives (#344).
    if (!endpoint || !appearanceReady || ask === null || panel?.endpoint === endpoint || asking.current === endpoint || failedFor === endpoint) return;
    const ep = endpoint;
    asking.current = ep;
    setFailedFor(null);
    sessions
      .shellPanel(ep, ask.cwd, { ...size.current, terminal_background: backgroundOf(undefined) }, ask.tabId)
      .then((res) => shellDispatch({ type: "started", shell: { endpoint: ep, tabId: res.tabId, cwd: res.cwd, profileName: res.profileName, generation: res.generation } }))
      .catch((e: unknown) => {
        // Said once, here: the failure stands until the person asks again (Try again).
        console.warn("Could not start the shell panel", e);
        setFailedFor(ep);
        announce(SHELL_FAILED);
      })
      .finally(() => {
        if (asking.current === ep) asking.current = null;
      });
  }, [endpoint, shellAskKind, panel, attempt, failedFor, announce, appearanceReady]);
  const shellFailed = failedFor !== null && failedFor === endpoint && !panelTab;
  const retryShell = useCallback(() => {
    exitsRef.current = [];
    setFailedFor(null);
    setAttempt((n) => n + 1);
  }, []);
  // The user asked for the panel while it was folded for lack of room: it opens with less than its usual share (see `shellLayout`).
  const [shellForced, setShellForced] = useState(false);
  // The header button: show it (forcing it open if it had folded itself), or hide it.
  const toggleShell = useCallback(() => {
    const hidden = viewRef.current.shell_hidden;
    const folded = hidden || shellAutoFolded(document);
    // Only a panel folded for lack of room has nothing to toggle in the view: it just opens.
    if (hidden || !folded) dispatch({ type: "toggleShell" });
    setShellForced(folded);
  }, [dispatch]);

  // The shell a press is adopting. Kept by id: a request that is never answered holds back its own shell only, not the next one's.
  const adopting = useRef<string | null>(null);
  const openAsSession = useCallback(async () => {
    // Nothing to open while the shell is still starting or failed to start.
    if (!endpoint || !panelTab || adopting.current === panelTab.tabId) return;
    const pressed = panelTab.tabId;
    adopting.current = pressed;
    try {
      shellDispatch({ type: "adopted", endpoint, tabId: await sessions.adoptShellPanel(endpoint) });
    } catch (e) {
      console.warn("Could not open the shell as a session", e);
      // A 404 means the core has no panel shell: the panel asks for a new one, and still waits for this one's tab (handOff.ts).
      if (e instanceof ApiError && e.status === 404) shellDispatch({ type: "notFound", endpoint, tabId: pressed });
      sayUnlessOpened(() => shellOpened(shellRef.current, stateRef.current.infos, pressed), () => announce(OPEN_AS_SESSION_FAILED));
    } finally {
      if (adopting.current === pressed) adopting.current = null;
    }
  }, [endpoint, panelTab, announce]);
  // The panel's shell is handed over (`nextStep`, handOff.ts) once its tab is listed: in one update the panel lets go of its terminal and
  // the window takes the tab. Until then the window draws nothing for that tab (see renderTerminal), so the pty only ever has one terminal
  // attached. (Adopting earlier would let the view's own clean-up drop an id the list does not hold yet.)
  useEffect(() => {
    const step = nextStep(shell, endpoint, infos, shellPanel?.tab_id);
    if (step === null) return;
    if (step.type !== "handedOver") return void shellDispatch(step);
    const id = step.tabId;
    // The shell's tab set becomes the session's, under the same tab id, in this one update: the render that clears the panel also holds
    // `sessions[id]` and lists `id` in `rows`, so every page key stays and nothing unloads. Both the "Open as a session" button and the
    // core's own adopt (`handedOff`) come through here, so nothing else hands over.
    paneDispatch({ type: "handOver", from: SHELL_OWNER, to: id });
    newsDispatch({ type: "rename", from: SHELL_OWNER, to: id });
    limitTold.current = renamed(limitTold.current, SHELL_OWNER, id);
    setOwnerPref("session");
    shellDispatch(step);
    pick(id);
  }, [shell, endpoint, infos, shellPanel, pick, paneDispatch]);
  // The panel's shell ended: the core replaces it on the next ask, so drop it and the effect above asks again, unless it keeps ending at
  // once, which stops with the panel's "could not start" state. An exit from a terminal that is no longer the panel's is ignored.
  const shellExited = useCallback(
    (tabId: string) => {
      if (panelIdRef.current !== tabId || !endpoint) return;
      const next = shellRespawn(exitsRef.current, Date.now());
      exitsRef.current = next.exits;
      shellDispatch({ type: "dropped", tabId });
      if (!next.again) {
        setFailedFor(endpoint);
        announce(SHELL_FAILED);
      }
    },
    [endpoint, announce],
  );
  const shellTerminal = useMemo(
    () => (panelTab && endpoint ? <TerminalView key={panelTab.tabId} endpoint={endpoint} tabId={panelTab.tabId} generation={panelTab.generation} autoFocus={false} theme={themeFor(undefined)} font={terminalFont} onImagePaste={(image) => void addImage(panelTab.tabId, image)} onExited={() => shellExited(panelTab.tabId)} announce={announce} /> : null),
    [endpoint, panelTab, themeFor, terminalFont, shellExited, announce],
  );

  // The app's shortcuts work from anywhere, the terminal included; the terminal lets these keys through (TerminalView).
  // The row menu: which items a row shows, and what each one does. Every action takes the row's own id, so it never waits for a
  // selection update to land.
  const menuItems = useCallback(
    (id: string) =>
      sessionMenuItems(
        // Peek reads the screen through the endpoint, as the Sidebar's `readScreen` below is wired.
        menuFacts(id, { infos, profiles, rows: taskRows, offered: modesOf, peekable: !!endpoint }),
        os ?? "windows",
      ),
    [infos, profiles, taskRows, os, modesOf, endpoint],
  );
  // Where focus goes when the mode menu ends without a bar: back to the row or the chip it came from.
  const returnFromModeMenu = (m: { id: string; from: "row" | "chip" }) => {
    if (m.from === "chip") return void document.querySelector<HTMLElement>(".session-header__mode")?.focus();
    document.querySelector<HTMLElement>(`[data-nav-row="${m.id}"]`)?.focus();
  };
  // Mode ▸: the second menu (the row menu's item, the header chip), and the palette's Mode commands, all end in `askRestart`.
  const [modeMenu, setModeMenu] = useState<{ id: string; anchor: { x: number; y: number }; from: "row" | "chip" } | null>(null);
  useEffect(() => {
    if (!modeMenu) return;
    const info = infos.find((i) => i.tab_id === modeMenu.id);
    const row = rows.find((r) => r.id === modeMenu.id);
    if (!info) setModeMenu(null);
    else if (row && !offersModeChange(row, info)) {
      setModeMenu(null);
      actions.focusTerminal();
    }
  }, [modeMenu, infos, rows, actions]);
  // Asks "Restart … in <mode>?" for a session. The bar is on the focused session's terminal, so a session that is off screen or not
  // focused is shown first, as a plain click would. False (a plain shell, or the mode it is already in) changes nothing.
  const askRestart = useCallback(
    (id: string, mode: Mode): boolean => {
      const row = rows.find((r) => r.id === id);
      const info = infos.find((i) => i.tab_id === id);
      if (row && !offersModeChange(row, info)) return false;
      // A manifest agent switches only to a mode its manifest maps (the palette's Mode commands name any of the five).
      if (info?.agent && !modesOf(info.agent).includes(mode)) return false;
      if (!actions.askRestart(id, mode)) return false;
      actions.cancelClose();
      if (id !== focusedId) {
        showingForRestart.current = { id, from: focusedId };
        pick(id);
      }
      return true;
    },
    [actions, focusedId, pick, rows, infos, modesOf],
  );
  // Pause: the first one ever asks first, on the session's terminal like the restart question; after that it acts at once.
  const pauseSession = useCallback(
    (id: string): "asked" | "sent" | null => {
      const r = actions.pause(id);
      if (r === "asked" && id !== focusedId) {
        showingForRestart.current = { id, from: focusedId };
        pick(id);
      }
      return r;
    },
    [actions, focusedId, pick],
  );
  const onMenuRun = useCallback(
    (id: string, itemId: string, anchor: { x: number; y: number }) => {
      const info = infos.find((i) => i.tab_id === id);
      switch (itemId) {
        // The menu that ran this is gone and the mode menu takes its place at the same spot, with its own focus.
        case "mode":
          setModeMenu({ id, anchor, from: "row" });
          break;
        // No timeout: the rename box mounts in the same update that closes the menu, and the menu closes without handing focus back.
        case "rename":
          actions.startRename(id);
          break;
        case "resume": {
          const row = rows.find((r) => r.id === id);
          if (row) startResume(row);
          break;
        }
        case "pause":
          if (pauseSession(id) === "sent") actions.focusTerminal();
          break;
        case "continue":
          void actions.cont(id);
          break;
        case "copy-resume":
        case "open-outside":
          if (endpoint && info) void runResumeItem(itemId, { tabId: id, running: sessionRunning(info) }, { endpoint, announce, write: (t) => navigator.clipboard.writeText(t) });
          break;
        case "mute":
        case "unmute":
          if (endpoint) void sessions.setMuted(endpoint, id, itemId === "mute").catch(() => announce("Couldn't change the mute. Try again."));
          break;
        case "mark-read":
        case "mark-unread": {
          const name = rows.find((r) => r.id === id)?.name;
          if (endpoint && name !== undefined) void runMark(itemId === "mark-read" ? "read" : "unread", { endpoint, tab: id, name }, announce);
          break;
        }
        // Selects the setup tab; the row has no button for it, as the buttons covered the status.
        case "setup-output": {
          const tabId = rows.find((r) => r.id === id)?.setupNote?.tabId;
          if (tabId !== undefined) pick(tabId);
          break;
        }
        // After the menu has gone, so the sheet takes the focus and the menu does not give it back to the row.
        case "review-task":
          setTimeout(() => reviewSession(id), 0);
          break;
        case "close": {
          // The close bar belongs to the focused session (it goes away when focus moves off it), so a session that needs the bar is focused first.
          if (info && needsCloseConfirm(info)) pick(id);
          void actions.requestClose(id);
          break;
        }
      }
      // The menu item that had focus is gone with the menu: put focus somewhere real instead of the page.
      const to = focusAfterMenu(itemId, info !== undefined && needsCloseConfirm(info));
      if (to === "terminal") actions.focusTerminal();
      else if (to === "row") document.querySelector<HTMLElement>(`[data-nav-row="${id}"]`)?.focus();
    },
    [actions, rows, infos, pick, startResume, reviewSession, pauseSession, endpoint, announce],
  );

  // Keyboard navigation (hold Ctrl+Shift): the cursor reaches the terminal, the session rows and the top bar.
  const paneOf = (id: string | null | undefined) => (id && infos.some((i) => i.tab_id === id) ? id : null);
  const navPanes = [paneOf(focusedId)];
  const navNamed = useMemo(() => navNames(rows), [rows]);
  // Each panel of the side pane on screen is a stop of the Tab chord; which one has the keyboard is `panelFocus`, so the chord knows which
  // stop it is leaving.
  // A "select-pane" that hid the covering pane, or put an expanded panel back: the receipt that follows it says so too (the announcer holds one notice).
  const hidByNav = useRef<"hid" | { restored: PanelId } | null>(null);
  const applyNav = (effect: NavEffect) => {
    switch (effect.type) {
      case "select-pane": {
        // Released on the row of the tab on screen: the person's step to it (#801), though nothing is there to pick.
        if (effect.from === "row" && focusedId !== undefined) heedRef.current(focusedId);
        // The key was pressed inside the side pane: leaving it may hide it. An expanded panel covers the terminal, so a release on
        // the terminal puts it back wherever the keyboard was, and one on the session's own row keeps it and goes into it. A session
        // picked in the sidebar otherwise goes straight to its terminal.
        const inPane = document.activeElement?.closest("[data-nav-side]") != null;
        const expanded = document.querySelector("[data-expanded]") !== null;
        const panel = stackOf(viewRef.current.pane, ownerRef.current.key).expanded;
        switch (releaseOutcome({ row: effect.from === "row", inPane, expanded, shellOwner: ownerRef.current.shell })) {
          case "panel":
            if (panel !== null && document.activeElement?.closest(`[data-nav-side="${panel}"]`) == null) focusPane(panel);
            return;
          case "leave": {
            const did = toTerminalFromPane(false);
            hidByNav.current = did === "hide" ? "hid" : did === "restore" && panel !== null ? { restored: panel } : null;
            return;
          }
          default:
            actions.focusTerminal();
        }
        return;
      }
      case "select-side":
        if (isPanelId(effect.panel)) focusPane(effect.panel);
        return;
      case "bring-into-view": {
        if (!infos.some((i) => i.tab_id === effect.id)) return;
        pick(effect.id);
        actions.focusTerminal();
        return;
      }
      case "activate":
        switch (topAction(effect.id)) {
          case "palette":
            return void setOverlay("palette");
          case "launcher":
            return void setLauncherOpen(true);
          case "sidebar":
            // As the button's click: fold or open, or say why a narrow window cannot open it.
            return void toggleSidebar(view);
          case "panel-browser":
            return void togglePanel("browser");
          case "panel-files":
            return void togglePanel("files");
          case "panel-changes":
            return void togglePanel("changes");
        }
        return;
      case "deselect":
        // No terminal selected: the keys stop going to a program until a session is chosen again.
        if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
        document.querySelector<HTMLElement>(".window__main")?.focus();
        return;
      case "announce": {
        // The cursor's receipt speaks for a switch it causes, so the focus-moved line is not said as well.
        const said = hidByNav.current;
        hidByNav.current = null;
        announce(said === "hid" ? receiptWithPaneHidden(effect.text, paneKeys()) : said !== null ? `${effect.text}. ${besideAgainText(said.restored)}` : effect.text, true);
        return;
      }
    }
  };
  // A rolled Ctrl+Shift+Tab, Tab a few ms before Shift, must not run Ctrl+Tab: each real Ctrl+Tab waits for Tab's release or 50 ms
  // and is then sent on as Ctrl+Tab or Ctrl+Shift+Tab, ahead of every handler below (PLAN §9, "Slice 6q-3 decisions" 14 and 15).
  useEffect(() => installTabHold(window, sendHeldTab), []);
  const nav = useNavigation({
    os: os ?? "windows",
    enabled: os !== undefined && !launcherOpen && overlay === null && review === null,
    panes: navPanes,
    selectedPane: 0,
    names: navNamed.spoken,
    drawn: navNamed.drawn,
    side: panelsOn.map((id) => ({ id, name: PANEL_LABEL[id] })),
    sideFocused: panelFocus,
    root: ref,
    apply: applyNav,
  });
  const sendNav = nav.send;
  // The app's shortcuts from a page, and the keyboard between the two (S12; 6q-0 decision 9).
  useBrowserKeys({ os, focusTerminal: () => toTerminalFromPane() });
  // The pages themselves: which are loaded (the page on screen is the newest), their events, popups and theme.
  // The page on screen: Browser is on screen and its selected tab is a browser tab.
  const shownTab = panelsOn.includes("browser") ? activeTab(view.pane, owner.key, "browser") : undefined;
  const shownPage = browserTabs(os) && shownTab && isBrowserTab(shownTab) ? ownerPageKey(owner.key, shownTab.id, pagesId) : null;
  const { reloadPrivate } = useBrowserPages(view.pane, shownPage, { sessions: loaded ? rows.map((r) => r.id) : null, dispatch: paneDispatch, browserSession: () => (onNow.current.panelsOn.includes("browser") ? onNow.current.session : null), news: (session) => newsDispatch({ type: "add", items: [{ session, panel: "browser" }] }), own: ownOrigins, announce, shellTabId: pagesId ?? null });

  // The Browser menu's acts, one function each: the menu, the viewport chip's menu and the palette all run these on the Browser panel's
  // front tab of the session on screen.
  const { settings: browserSettings, failed: browserSettingsFailed, set: setBrowserSetting } = useBrowserSettings();
  const frontTab = activeTab(view.pane, owner.key, "browser");
  const frontKey = frontTab && isBrowserTab(frontTab) ? ownerPageKey(owner.key, frontTab.id, pagesId) : null;
  const frontLive = usePage(frontKey)?.live === true;
  const shotTarget = (): ShotTarget => {
    const target = menuTarget(frontTab);
    if (target.kind === "page" && frontKey !== null) return { kind: "page", key: frontKey, url: target.url, loaded: frontLive };
    // A blank tab has no page to take a picture of.
    return target.kind === "file" ? { kind: "file" } : { kind: "none" };
  };
  const shotWhy = (): string | null => shotReason(shotTarget(), browserTabs(os), panelsOn.includes("browser"));
  const takeShot = (full: boolean): void => {
    const target = shotTarget();
    const why = shotWhy();
    if (why !== null) return announce(why);
    const ep = endpointRef.current;
    if (target.kind !== "page" || !ep) return;
    void saveShot(
      { uncovered, paint: nextPaint, shoot: browser.screenshot, save: (host, at, png) => saveScreenshot(ep, host, at, png), now: () => new Date() },
      { key: target.key, url: target.url },
      full,
    ).then((line) => announce(line));
  };
  const setViewport = (viewport: ViewportId | null): void => {
    if (!frontTab) return announce("No tab is open in Browser.");
    paneDispatch({ type: "viewport", session: owner.key, paneTab: frontTab.id, viewport });
    announce(viewportSaid(viewport));
  };
  const toggleBrowserSetting = (key: "terminal_links" | "open_agent_html"): void => {
    if (browserSettings === null) return;
    const on = !browserSettings[key];
    const label = key === "terminal_links" ? "Open terminal links here" : "Open HTML files agents write";
    setBrowserSetting({ [key]: on }).then(
      () => announce(toggledText(label, on)),
      () => announce("The setting wasn't saved."),
    );
  };
  const setCookieRule = (rule: CookieRule): void => {
    if (browserSettings === null) return;
    const was = browserSettings.cookies;
    // A change to or from "Never" is announced by the pages' own reload (useBrowserPages), with the count.
    setBrowserSetting({ cookies: rule }).then(
      () => needsReload(was, rule) || announce(cookiesSaid(rule, 0)),
      () => announce("The setting wasn't saved."),
    );
  };
  const shotRef = useRef(takeShot);
  shotRef.current = takeShot;
  const viewportRef = useRef(setViewport);
  viewportRef.current = setViewport;
  // The viewport chip's own menu: where it opened and the chip that opened it.
  const [viewportMenu, setViewportMenu] = useState<{ anchor: { x: number; y: number }; opener: HTMLElement | null } | null>(null);
  const openViewportMenu = (anchor: { x: number; y: number }): void => setViewportMenu({ anchor, opener: document.activeElement instanceof HTMLElement ? document.activeElement : null });
  // The focus goes back after the pick is on screen: Responsive removes the chip, so it can't be focused before the commit. It
  // goes to the chip, or to the Browser menu's ⋯ button when none is left, and only the front tab's panel is searched (the tabs
  // behind it stay mounted but hidden).
  const viewportBack = useRef<{ picked: ViewportId | null | undefined; opener: HTMLElement | null } | null>(null);
  useEffect(() => {
    const back = viewportBack.current;
    if (back === null) return;
    viewportBack.current = null;
    const panel = frontTab ? document.getElementById(`pane-panel-${frontTab.id}`) : null;
    viewportReturn<HTMLElement>(back.picked, back.opener, {
      chip: () => panel?.querySelector<HTMLElement>(".viewport-chip") ?? null,
      menu: () => document.querySelector<HTMLElement>('button[aria-label="Browser menu"]'),
    })?.focus();
  });

  // "Show file tree" and "Collapse all folders": on the Files panel, which is shown first when it is hidden (the panel takes the keyboard;
  // a hidden panel shows its tree). The panel's own state answers when it is mounted; before it is, the saved state is changed.
  const filesCommand = (what: "tree" | "collapse"): void => {
    const session = ownerRef.current.key;
    const panel = filesPanel.current;
    const steps = filesCommandSteps(what, { mounted: panel !== null, shown: onNow.current.panelsOn.includes("files") });
    if (steps.via === "panel" && panel !== null) {
      if (what === "collapse") panel.collapseAll();
      else announce(filesSaid({ kind: "tree" }, panel.toggleTree()));
    } else if (what === "tree") paneDispatch({ type: "treeView", view: { hidden: false } });
    else {
      const saved = tabsOf(viewRef.current.pane, session).tree;
      if (saved) {
        paneDispatch({ type: "tree", session, tree: { root: saved.root, expanded: [] } });
        announce(COLLAPSED);
      }
    }
    if (steps.showPanel) togglePanelRef.current("files");
  };
  const filesCommandRef = useRef(filesCommand);
  filesCommandRef.current = filesCommand;
  // The window's shortcuts and commands (side pane, shell panel, history, menu, next waiting). True when it was one of them.
  const windowCommand = useCallback(
    (shortcut: SessionShortcut | null): boolean => {
      const v = viewRef.current;
      switch (shortcut?.kind) {
        // The side pane's switch and its tab commands; with no tab open the switch shows the empty pane.
        case "preview":
        case "paneTab":
        case "closePaneTab":
        case "browse":
          paneRunRef.current(shortcut);
          return true;
        case "panel":
          togglePanelRef.current(shortcut.panel);
          return true;
        case "openFile":
          setFilesOnly(true);
          setOverlay("palette");
          return true;
        // The Files panel's tree commands: they act on the panel and show it first when it is hidden.
        case "filesTree":
          filesCommandRef.current("tree");
          return true;
        case "filesCollapse":
          filesCommandRef.current("collapse");
          return true;
        // The Changes panel's commands act on the mounted panel of the focused session; when it isn't on screen they say so.
        case "changes":
          if (!onNow.current.panelsOn.includes("changes") || changesPanel.current === null) announce("The Changes panel isn't shown.");
          else changesPanel.current[shortcut.what]();
          return true;
        // The browser tab's commands: a blank tab with the keyboard in its address box, and the profile's data cleared after a question.
        case "newBrowserTab":
          openPageRef.current(BLANK, { focus: "address" });
          return true;
        case "clearBrowserData":
          setClearData("ask");
          return true;
        // The Browser panel's front tab: a picture of its page, and its viewport. The answer is announced.
        case "screenshot":
          shotRef.current(shortcut.full);
          return true;
        case "viewport":
          viewportRef.current(shortcut.viewport);
          return true;
        // A box on the shown tab's page, PDF or image; any other tab has nothing to mark.
        case "selectRegion": {
          // The current panel's selected tab first, then the other panel on screen: the first that can mark a region does.
          const { session, panelsOn: on } = onNow.current;
          const marked =
            session == null
              ? null
              : firstWith(panelOrder(on, currentPanel()), (panel) => {
                  const tab = activeTab(v.pane, session, panel);
                  return tab && regionTabs.current.get(ownerPageKey(session, tab.id, pagesIdRef.current))?.selectRegion() ? true : null;
                });
          if (marked === null) announce("This tab has nothing to select a region in.");
          return true;
        }
        // The text tab's commands run on the shown tab, and Save and Undo save on a PDF tab's notes too. The palette lists them only while
        // one is loaded; a key can't reach them (they have none).
        case "paneSave":
          void shownSavingRef.current()?.save();
          return true;
        case "paneUndoSave":
          shownSavingRef.current()?.undoSave();
          return true;
        case "paneFind":
          shownPdfRef.current()?.find();
          return true;
        case "paneOutline":
          shownPdfRef.current()?.outline();
          return true;
        case "panePages":
          shownPdfRef.current()?.pages();
          return true;
        case "paneNotes":
          shownPdfRef.current()?.notes();
          return true;
        case "paneGoToLine":
          shownTextRef.current()?.goToLine();
          return true;
        case "paneWordWrap":
          shownTextRef.current()?.toggleWrap();
          return true;
        case "paneNextConflict":
          shownTextRef.current()?.nextConflict();
          return true;
        case "panePreviousConflict":
          shownTextRef.current()?.previousConflict();
          return true;
        case "capture":
          void runCaptureRef.current();
          return true;
        case "menu": {
          const button = Array.from(document.querySelectorAll<HTMLElement>(MENU_BUTTONS)).find((b) => b.getClientRects().length > 0);
          const r = button?.getBoundingClientRect();
          setMenu((m) => toggleMenu(m, { anchor: r ? { left: r.left, top: r.top } : null, back: document.activeElement instanceof HTMLElement ? document.activeElement : null }));
          return true;
        }
        case "history":
          if (mainViewRef.current === "history") {
            setMainView("sessions");
            setTimeout(() => actions.focusTerminal(), 0);
          } else setMainView("history");
          return true;
        case "focusMode":
          dispatch({ type: "toggleFocus" });
          return true;
        case "sidebar":
          toggleSidebar(v);
          return true;
        case "shellPanel":
          if (!context.current.sidebarExpanded) announce(SHELL_PANEL_ELSEWHERE);
          // Hidden, or folded for lack of room: open it (the user asked, so it keeps one row of the list instead of two), and its
          // terminal takes the focus once it is drawn. Shown but elsewhere: focus it. Already in it: nothing to do.
          else {
            const folded = v.shell_hidden || shellAutoFolded(document);
            if (folded || !shellTerminalFocused(document)) {
              if (v.shell_hidden) dispatch({ type: "toggleShell" });
              if (folded) setShellForced(true);
              focusShellTerminal(document);
            }
          }
          return true;
        case "nonePane":
          sendNav([{ type: "select-none" }]);
          return true;
        // Focus only, never an answer: the lane's target card, or the same card in the drawer when the lane is not on screen (focus
        // mode, the rail). A session that asks in its own terminal is gone to instead, and its row is brought into view.
        case "nextWaiting": {
          goToNextWaiting(requestsRef.current, {
            announce,
            select: pick,
            settle: (then) => void setTimeout(then, 0),
            focus: () => actions.focusTerminal(),
            reveal: (tab) => revealRow(document, tab),
            card: (request) => {
              if (focusPendingCard(document, "lane")) return;
              setDrawerId(request.id);
              setTimeout(() => focusPendingCard(document, "drawer"), 0);
            },
          });
          return true;
        }
        // The oldest unread terminal of the list, never the one the core counts seen (drawn at its last line, nothing over it): selected, given the keyboard, then scrolled to its last line.
        // Every arrival says the terminal's name and its phrase, even the one already selected (from History), where no switch would. It goes out as a
        // navigation notice, which the window's announcer says again even if identical, and which stands in for the switch's own
        // announcement, so a different terminal is not said twice. With nowhere to go, "Nothing unread" is said.
        case "nextUnread": {
          const { infos: list, rows } = stateRef.current;
          goToNextUnread(list, shownTerminalRef.current, {
            select: pick,
            arrive: (tab) => {
              const row = rows.find((r) => r.id === tab);
              if (row) announce(arrivalAnnouncement(row), true);
            },
            settle: (then) => void setTimeout(then, 0),
            focus: () => actions.focusTerminal(),
            scrollToLastLine: (tab) => void scrollToLastLine(tab),
            announce,
          });
          return true;
        }
        // Mark unread and Mark read act on the terminal on screen; Mark all terminals read on every one, the shell panel's too.
        case "mark": {
          const ep = endpointRef.current;
          const s = stateRef.current;
          if (!ep) return true;
          if (shortcut.what === "all") void runMark("all", { endpoint: ep, tab: "", name: "" }, announce);
          else {
            const tab = mainViewRef.current === "history" ? "" : s.focusedId;
            const name = s.rows.find((r) => r.id === tab)?.name;
            if (tab && name !== undefined) void runMark(shortcut.what, { endpoint: ep, tab, name }, announce);
          }
          return true;
        }
        default:
          return false;
      }
    },
    [dispatch, announce, sendNav, toggleSidebar, pick, actions],
  );
  // Review (Ctrl+Shift+R) is read apart from the rest because the window owns the key everywhere, the launcher, the overlays and the
  // sheet included: it is always prevented (it is the webview's hard reload), and acted on only when nothing else holds the keys.
  useEffect(() => {
    if (!os) return;
    const onKey = (e: KeyboardEvent) => {
      const s = stateRef.current;
      const result = reviewKeyDown(e, os, { infos: s.infos, focusedId: s.focusedId, tasks: s.tasks, blocked: keyBlocked({ launcherOpen: s.launcherOpen, overlay: s.overlay, review: s.review !== null, inTextBox: keepsOwnKeys(e.target as HTMLElement | null, e.getModifierState("AltGraph")) }) });
      if (result === null || result.kind === "ignored") return;
      void actOn(result);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [os, actOn]);

  useEffect(() => {
    // While the sheet is up it has the keys: Esc, Tab and the lists are its own.
    if (!os || overlay !== null || review !== null || closeAsk !== null || quitAsk !== null) return;
    if (launcherOpen) {
      // The launcher keeps its keys, except Reopen closed session: on an empty window the launcher is up by itself. The key types
      // no text, so it passes even from the launcher's search box.
      const onLauncherKey = (e: KeyboardEvent) => {
        const shortcut = sessionShortcut(e, os);
        if (!shortcut || !passesLauncher(shortcut.kind, (context.current.closed?.length ?? 0) > 0, e.getModifierState("AltGraph"))) return;
        e.preventDefault();
        if (e.repeat) return;
        setLauncherOpen(false);
        actions.handle(shortcut);
      };
      window.addEventListener("keydown", onLauncherKey);
      return () => window.removeEventListener("keydown", onLauncherKey);
    }
    const onKey = (e: KeyboardEvent) => {
      const shortcut = sessionShortcut(e, os);
      // Review is read above.
      if (!shortcut || shortcut.kind === "review") return;
      // A text box (the rename box, the launcher's fields) keeps its own keys; xterm's own hidden textarea is the terminal, not a box,
      // and the browser tab's Address box gives them up as a page does, unless AltGr is typing a character there.
      // The History view's search box is a text box, and Ctrl+Shift+Y is the key that leaves it and comes back to it.
      if (keepsOwnKeys(e.target as HTMLElement | null, e.getModifierState("AltGraph")) && shortcut.kind !== "history") return;
      e.preventDefault();
      // Holding the key repeats it; only moving a session along the list, or from prompt to prompt, should.
      if (e.repeat && shortcut.kind !== "move" && shortcut.kind !== "prompt") return;
      if (shortcut.kind === "launcher") setLauncherOpen(true);
      else if (shortcut.kind === "palette") setOverlay("palette");
      else if (shortcut.kind === "cheatsheet") setOverlay("shortcuts");
      else if (shortcut.kind === "prompt") jumpPrompt(shortcut.by);
      else if (!windowCommand(shortcut)) actions.handle(shortcut);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [os, launcherOpen, overlay, review, closeAsk, quitAsk, actions, jumpPrompt, windowCommand]);

  // The other shortcuts are off under the Settings page, but a jump to a session still works: it closes the page and goes there.
  // A field that takes text keeps its own keys; a radio or a switch does not.
  useEffect(() => {
    if (!os || overlay !== "settings") return;
    const onKey = (e: KeyboardEvent) => {
      const id = findCommand(e, os)?.id;
      const shortcut = id !== undefined && closesSettings(id) ? sessionShortcut(e, os) : null;
      if (!shortcut || isTextEntry(e.target as HTMLElement | null)) return;
      e.preventDefault();
      if (e.repeat) return;
      setOverlay(null);
      if (!windowCommand(shortcut)) actions.handle(shortcut);
      if (shortcut.kind === "goto") setTimeout(() => actions.focusTerminal(), 0);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [os, overlay, actions, windowCommand]);

  // A palette row: a session to go to, the profiles page, or a command the window runs (LivePalette lists only those).
  const runFromPalette = (id: string) => {
    if (recordsRecent(id)) dispatch({ type: "ranCommand", id });
    setSettingsCwd(id === "edit-references" ? startDirOf(focusedInfo) : undefined);
    const section = paletteSection(id);
    if (section) return openSettings(section);
    setOverlay(id === "departures" || id === "instructions" ? id : id === "cheatsheet" ? "shortcuts" : null);
    // Its terminal takes the keyboard, also when the session is already on screen and the palette gave focus back to its opener.
    const session = sessionRowTarget(id);
    if (session !== null) {
      pick(session);
      return void setTimeout(() => actions.focusTerminal(), 0);
    }
    // Palette-only commands. The menu opens after the palette has given the focus back, so it keeps the focus it takes.
    if (id === "pause-notifications") return void togglePause();
    // The same event the chord sends (useNavigation), so the palette's row and the keys behave the same.
    if (id === "nav-next-pane") return void sendNav([{ type: "tab" }]);
    if (id === "group-by-project") return dispatch({ type: "toggleGrouped" });
    if (launcherFromPalette(id)?.elevated === true) return void (setLauncherElevated(true), setLauncherOpen(true));
    if (id === "resume") return void (focusedRow && startResume(focusedRow));
    // After the palette has given focus back, so the confirm bar's Cancel keeps the focus it takes.
    if (id === "pause") return void (focusedId && setTimeout(() => pauseSession(focusedId) === "sent" && actions.focusTerminal(), 0));
    if (id === "continue") return void (focusedId && (void actions.cont(focusedId), actions.focusTerminal()));
    // After the palette has given focus back, so the bar's Cancel keeps the focus it takes. A plain shell has no mode: nothing happens.
    const mode = modeOfItem(id);
    if (mode) return void (focusedId && setTimeout(() => askRestart(focusedId, mode), 0));
    // After the palette has given focus back, so the trust card returns it to where it was.
    if (id === "run-script") return void setTimeout(runRepoScript, 0);
    if (id === "stop-script") return void stopRepoScript();
    // After the palette has given focus back, so the sheet takes it from the right place and returns it there.
    if (id === "review-task") return void setTimeout(() => reviewSession(focusedId), 0);
    // A task whose folder is gone has no session: its sheet (only the remove step) opens for no tab.
    if (id === "clean-up-task") {
      const gone = missingTask(stateRef.current.tasks);
      return void (gone && setTimeout(() => void openReview("", gone), 0));
    }
    const shortcut = commandShortcut(id);
    // These move the focus (or open a panel that takes it), so they wait for the palette to hand it back first.
    if (waitsForPalette(shortcut)) return void setTimeout(() => windowCommand(shortcut), 0);
    if (windowCommand(shortcut)) return;
    if (shortcut?.kind === "launcher") setLauncherOpen(true);
    else if (shortcut?.kind === "prompt") jumpPrompt(shortcut.by);
    // After the palette has given focus back, so a rename box or the terminal keeps the focus it is given.
    else if (shortcut && shortcut.kind !== "palette") setTimeout(() => actions.handle(shortcut), 0);
  };

  // Pause notifications: the core owns the flag (it outlives a core restart, so a new endpoint reads it again). The tray, the palette and
  // the Notifications dialog all go through this one toggle. The count is never paused.
  const [paused, setPaused] = useState(false);
  const pausedRef = useRef(paused);
  pausedRef.current = paused;
  useEffect(() => {
    if (!endpoint) return;
    let live = true;
    notify.paused(endpoint).then(
      (p) => live && setPaused(p),
      () => {},
    );
    return () => {
      live = false;
    };
  }, [endpoint]);
  const togglePause = useCallback(async () => {
    const ep = endpointRef.current;
    if (!ep) return;
    const next = !pausedRef.current;
    try {
      await notify.setPaused(ep, next);
      setPaused(next);
      announce(next ? "Notifications paused" : "Notifications resumed");
    } catch {
      announce("Couldn't change the pause. Try again.");
    }
  }, [announce]);
  const trayState = useMemo(() => (os ? { os, sessions: traySessions(entries, rows), paused, departures: true } : null), [os, entries, rows, paused]);
  useTray(trayState);
  // A tray menu choice. The shell has already brought the window forward for the ones that need it.
  useTrayActions((action: TrayAction) => {
    if (trayClosesOverlay(action, overlay)) setOverlay(null);
    if (action.kind === "goto") actions.handle({ kind: "goto", tab: action.tab });
    else if (action.kind === "nextWaiting") windowCommand({ kind: "nextWaiting" });
    else if (action.kind === "overlay") action.overlay === "settings" ? openSettings(null) : setOverlay(action.overlay);
    else void togglePause();
  });
  // The close button with no choice saved: the shell keeps the window open and asks for the one-time dialog.
  const closeAskOpen = useRef(false);
  const quitAskOpen = useRef(false);
  // True only while the pushes are being stopped; a quit-ask that comes after that is a new question.
  const quitStopping = useRef(false);
  useEffect(() => {
    let gone = false;
    let stop: (() => void) | undefined;
    listen("close-choice", () => {
      // The quit question is the bigger one: while it is up, the close question stays closed.
      if (quitAskOpen.current) return;
      closeAskOpen.current = true;
      setCloseAsk({ busy: false, error: null });
    })
      .then((s) => (gone ? s() : (stop = s)))
      .catch(() => {}); // Outside Tauri (tests, a plain browser) there are no events.
    return () => {
      gone = true;
      stop?.();
    };
  }, []);
  // A quit while a push runs: the shell keeps the window open and sends the number of pushes. Another one only updates the number.
  useEffect(() => {
    let gone = false;
    let stop: (() => void) | undefined;
    listen<number>("quit-ask", (event) => {
      const count = typeof event.payload === "number" && event.payload > 0 ? event.payload : 1;
      quitAskOpen.current = true;
      // The close question gives way, and a close choice still being saved finds it closed.
      closeAskOpen.current = false;
      setCloseAsk(null);
      setQuitAsk((q) => ({ count, busy: quitStopping.current, error: q?.error ?? null }));
    })
      .then((s) => (gone ? s() : (stop = s)))
      .catch(() => {}); // Outside Tauri (tests, a plain browser) there are no events.
    return () => {
      gone = true;
      stop?.();
    };
  }, []);
  const cancelQuitAsk = () => {
    quitAskOpen.current = false;
    setQuitAsk(null);
  };
  // Stop the pushes first, then quit as the close dialog does: with none running the shell goes through without asking again.
  const confirmQuit = async () => {
    if (quitAsk === null || quitAsk.busy) return;
    const count = quitAsk.count;
    quitStopping.current = true;
    setQuitAsk({ count, busy: true, error: null });
    try {
      await stopPushes();
    } catch {
      quitStopping.current = false;
      const text = quitStopFailed(count);
      setQuitAsk((q) => q && { ...q, busy: false, error: text });
      announce(text);
      return;
    }
    quitStopping.current = false;
    try {
      await invoke<void>("close_once", { keepInTray: false });
    } catch {
      const text = "Couldn't quit. Try again.";
      setQuitAsk((q) => q && { ...q, busy: false, error: text });
      announce(text);
    }
  };
  const cancelCloseAsk = () => {
    closeAskOpen.current = false;
    setCloseAsk(null);
  };
  // Save for future closes if possible; otherwise carry out this choice once in the shell.
  const chooseClose = async (keepInTray: boolean) => {
    setCloseAsk({ busy: true, error: null });
    try {
      const result = await applyCloseChoice(keepInTray, {
        save: sync ? (keep) => sync.setCloseToTray(keep) : undefined,
        isOpen: () => closeAskOpen.current,
        closeWindow,
        closeOnce: (keep) => invoke<void>("close_once", { keepInTray: keep }),
      });
      if (result !== "cancelled") cancelCloseAsk();
    } catch {
      if (closeAskOpen.current) setCloseAsk({ busy: false, error: "Couldn't close the window. Try again." });
    }
  };

  const restartInfo = restarting === null ? undefined : infos.find((i) => i.tab_id === restarting.id);
  const pauseInfo = pauseBar === null || restartInfo ? undefined : infos.find((i) => i.tab_id === pauseBar.id);
  const closingInfo = closing === null ? undefined : infos.find((i) => i.tab_id === closing);

  const started = (created: CreateSessionResponse, text: string) => {
    setStartingTexts((t) => ({ ...t, [created.tab_id]: text }));
    pick(created.tab_id);
    setLauncherOpen(false);
    // A task may have been made with it.
    void refreshTasks();
  };

  // Settings -> Accounts "Sign in to ..." and a company section's "Update ...": the core builds the command, the tab only starts it (nothing is
  // pressed). The page closes and the new tab is selected. The version an update starts from is the one the section last showed, which is
  // the core's cached read.
  const openCliTask = async (agent: CompanyAgent, kind: CliTaskKind) => {
    if (!endpoint || openingTask.current) return;
    openingTask.current = true;
    try {
      const before = kind === "update" ? await getInstall(endpoint, agent, false).then((i) => i.version, () => null) : null;
      const created = await sessions.create(endpoint, { ...cliTaskRequest(agent, kind, size.current), terminal_background: backgroundOf(undefined) });
      pendingTasks.current.set(created.tab_id, { tabId: created.tab_id, agent, kind });
      if (kind === "update") versionBefore.current.set(created.tab_id, before);
      started(created, kind === "sign_in" ? `Starting sign-in to ${COMPANY_NAMES[agent]}…` : `Starting the update of ${COMPANY_NAMES[agent]}…`);
      setOverlay(null);
      setTimeout(() => actions.focusTerminal(), 0);
    } catch (e) {
      announce(cliTaskOpenFailure(e instanceof ApiError ? e.message : String(e)));
    } finally {
      openingTask.current = false;
    }
  };
  const finishTask = async (ep: Endpoint, task: PendingTask, before: string | null) => {
    const name = COMPANY_NAMES[task.agent];
    if (task.kind === "sign_in") {
      try {
        announce(signInResult(await getAccount(ep, task.agent), name, Date.now()));
      } catch {
        announce(`${name}: ${UNREACHABLE}`);
      }
      setAccountsRefresh((n) => n + 1);
      return;
    }
    try {
      announce(updateResult(name, before, await getInstall(ep, task.agent, true)));
    } catch {
      announce(`Couldn't read ${name}'s version.`);
    }
    setCompanyRefresh((r) => ({ ...r, [task.agent]: r[task.agent] + 1 }));
  };
  useEffect(() => {
    const pending = pendingTasks.current;
    if (!endpoint || pending.size === 0) return;
    for (const i of infos) if (pending.has(i.tab_id)) seenTasks.current.add(i.tab_id);
    const listedTasks = new Map([...pending].filter(([id]) => seenTasks.current.has(id)));
    for (const task of exitedTasks(listedTasks, infos).done) {
      pending.delete(task.tabId);
      seenTasks.current.delete(task.tabId);
      const before = versionBefore.current.get(task.tabId) ?? null;
      versionBefore.current.delete(task.tabId);
      void finishTask(endpoint, task, before);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- finishTask only reads stable setters and announce.
  }, [infos, endpoint]);
  // The tabs of each CLI that are running, not counting the sign-in and update tabs Settings opened (an update would warn about itself).
  const runningTabs = useMemo(() => {
    const others = infos.filter((i) => !pendingTasks.current.has(i.tab_id));
    return { claude: runningCount(others, "claude"), codex: runningCount(others, "codex"), antigravity: runningCount(others, "antigravity") };

    // eslint-disable-next-line react-hooks/exhaustive-deps -- the pending map is a ref; it changes together with the overlay.
  }, [infos, overlay]);

  // One tab's content, in the window: its terminal, and under it the Resume strip while it is Ended or
  // Exited. An Ended tab has no terminal at all. The wrapper is the same for every state, so a session that exits keeps its
  // terminal (and its scrollback) mounted when the strip appears.
  const renderTerminal = useCallback(
    (row: RowModel, shown = true) => {
      if (!endpoint) return null;
      // The shell panel's terminal still holds this tab's pty (it was just adopted): the window draws the tab once the panel lets go.
      if (panelTab?.tabId === row.id) return null;
      const info = infos.find((i) => i.tab_id === row.id);
      // While Resume is out the core already says Running, but the strip stays and the terminal waits (see `resuming` in sessionActions).
      const held = heldRow(row);
      const bar = resumeBarFor(row, info, held);
      const hasTerminal = bar === undefined || bar.phrase !== ENDED_PHRASE;
      const profileGone = info && resumeBlockedReason(info.profile_id, profiles);
      const focus = terminalFocusProps({ selected: row.id === focusedId, linkHeld, overlayUp: launcherOpen || reopening !== null || overlay !== null || review !== null });
      return (
        <div className="resume-pane">
          {hasTerminal && (
            <div className="resume-pane__terminal">
              <TerminalView
                // A resumed tab gets a new terminal, attached after the response (the key moves then, not at Running).
                key={`${row.id}:${resumed[row.id] ?? 0}`}
                endpoint={endpoint}
                tabId={row.id}
                // After a Restart or Resume the row may still be behind the answer, and a later start puts it ahead. The core counts
                // up, so the larger number is the later process (#754). The terminal reads this once, when it is made.
                generation={Math.max(info?.generation ?? 0, startedProcess[row.id] ?? 0) || undefined}
                elevated={info?.elevated === true}
                placeholder={startingTexts[row.id]}
                onOtherProcess={(generation) => actions.reachedProcess(row.id, generation)}
                onOutput={() => setStartingTexts((t) => without(t, row.id))}
                onSize={onSize}
                {...focus}
                visible={shown}
                paused={info?.paused === true}
                onBlockedInput={() => actions.showPausedBar(row.id)}
                focusToken={focusToken}
                promptJump={promptJump?.tabId === row.id ? promptJump : undefined}
                onPromptJump={(result) => promptJump && onPromptJump(promptJump.by, result)}
                onImagePaste={(image) => void addImage(row.id, image)}
                theme={themeFor(overrideOf(row.id))}
                font={terminalFont}
                announce={announce}
              />
            </div>
          )}
          {bar && info && (
            <SessionResumeBar
              key={`${bar.id}:${info.agent}:${info.mode}:${info.elevated}:${info.profile_id}:${info.preset}:${info.cwd}`}
              actions={actions}
              row={bar}
              endpoint={endpoint}
              info={info}
              held={held !== undefined}
              onScreen={resumeBarOnScreen({ shown, tabId: row.id, focusedId, terminalsHidden: terminalsHiddenRef.current })}
              disabledReason={profileGone}
              keyboard={hasTerminal ? undefined : { selected: focus.autoFocus, blocked: focus.focusBlocked, visible: shown, token: focusToken }}
              onResume={(acknowledged) => startResume(bar, acknowledged, true)}
            />
          )}
        </div>
      );
    },
    [endpoint, panelTab?.tabId, heldRow, resumed, startedProcess, infos, profiles, detections, detectionFailed, startResume, startingTexts, onSize, launcherOpen, reopening, overlay, review, focusedId, focusToken, linkHeld, promptJump, onPromptJump, themeFor, overrideOf, terminalFont],
  );

  if (error) {
    return (
      <p className="startup-error" role="alert">
        {error}
      </p>
    );
  }
  // The side pane, drawn in the focused session's window: its tab strip, then the kept tabs or the empty state. Each tab's viewer follows
  // the theme of the terminal beside it. A link inside a tab moves that tab; everything else that opens a file goes through `openInPane`.
  const paneTabs = tabsOf(view.pane, owner.key);
  // Where a region marked in the pane goes: the shell panel (through the clipboard) or the focused session.
  const regionTarget = owner.shell ? SHELL_DELIVERY : deliveryFor(focusedRow ?? null, copiesOnlyOf(focusedInfo));
  // What the side pane reads again on: where the core says the pane's tab is now. The shell panel's terminal is not in the list, so it has none.
  const ownerInfo = infos.find((i) => i.tab_id === owner.tabId);
  const ownerPlace = placeKeyOf(ownerInfo);
  // The harness the core would type a request into: the one running in the focused tab now, never the one the tab was launched as.
  const typedAgent = owner.shell ? null : typedAgentOf(focusedInfo);
  // The side pane draws whether or not the session has a tab: a session with the file tree and no tab still draws the Files panel.
  const paneRecent = recentFor(view.pane, paneProjectNow, owner.key, goneFiles);
  const openFromPane = () => {
    setFilesOnly(true);
    setOverlay("palette");
  };
  // Back and Forward in a file tab. An entry of the other panel moves the tab there, so the keyboard, when it was in this tab, follows it.
  const stepHistory = (tab: PaneTab, panel: PanelId, by: -1 | 1) => {
    const lands = landingPanel(tab, by);
    paneDispatch({ type: by < 0 ? "back" : "forward", session: owner.key, paneTab: tab.id });
    if (lands !== null && lands !== panel && panelFocusRef.current === panel) focusPane(lands);
  };
  // One panel's frame: its own tabs, its own kept tabs, or its empty state. A panel that is leaving is still drawn until its motion ends.
  const renderPanel = (panel: PanelId) => {
    if (os === undefined) return null;
    // Changes holds no tabs: its strip shows the summary, and its body is the diff list.
    if (panel === "changes") {
      return (
        <SidePane
          panel={panel}
          title={stripTitle(owner.tabId ?? undefined, changesSummary)}
          menu={{ label: "Changes menu" }}
          onMenu={(anchor, opener) => setChangesMenu({ anchor, opener })}
          tabs={[]}
          activeId={null}
          expand={{ on: stack.expanded === panel, others: stack.shown.length >= 2 }}
          hideKeys={keysOf(panel)}
          onExpand={() => paneDispatch({ type: "expand", panel, session: owner.key })}
          onSelect={() => {}}
          onClose={() => {}}
          onMove={() => {}}
          onHide={() => togglePanel(panel)}
        >
          {owner.tabId !== null ? (
            <ChangesPanel
              key={owner.tabId}
              session={owner.tabId}
              place={ownerPlace}
              agent={typedAgent}
              agentName={typedAgent !== null ? agentLabel(typedAgent) : "the shell"}
              shown={panelsOn.includes("changes")}
              drafts={paneTabs.changes}
              onDrafts={(drafts) => paneDispatch({ type: "drafts", session: owner.key, drafts })}
              onOpen={openFromTree}
              onEscape={() => void toTerminalFromPane()}
              ref={changesPanel}
              via={regionTarget !== null && "via" in regionTarget ? regionTarget.via : "paste"}
              note={owner.shell ? SHELL_CHANGES_NOTE : undefined}
              onSend={(text, count, left) => sendComments(owner.tabId!, regionTarget, text, count, left)}
              onReview={(base) => void reviewChanges(owner.tabId!, typedAgent, base)}
              sessionName={owner.shell ? SHELL_DELIVERY.name : focusedRow?.name}
              onTyped={() => (owner.shell ? toOwnerTerminal() : focusDelivered(owner.tabId!, { name: focusedRow?.name ?? "" }))}
              announce={announce}
              onSummary={setChangesSummary}
              menu={changesMenu}
              onMenuClose={() => setChangesMenu(null)}
            />
          ) : (
            <EmptyPanel icon={ChangesIcon} title={changesCopy.emptyFailed("").title} line={shellFailed ? SHELL_FAILED : SHELL_STARTING} actions={[]} />
          )}
        </SidePane>
      );
    }
    const tabsHere = panelTabs(view.pane, owner.key, panel);
    const paneActive = activeIn(paneTabs, panel);
    const paneTitles = tabTitles(tabsHere);
    const newBrowserTab = () => void openPageInPane(BLANK, { focus: "address" });
    const extras = previewExtras(panel, { prefs: filesPrefs, autoSave: filesSettings?.auto_save ?? false, onReveal: (path) => void revealFile(path, announce) });
    const activeTabHere = paneActive === null ? undefined : tabsHere.find((t) => t.id === paneActive);
    const tabsBody =
      paneActive !== null ? (
        <KeptTabs
          key={`${owner.key}:${panel}`}
          tabs={tabsHere}
          activeId={paneActive}
          render={(tab, active) =>
            isBrowserTab(tab) ? (
              <BrowserTab
                pageKey={ownerPageKey(owner.key, tab.id, pagesId)}
                url={currentEntry(tab).path}
                active={active}
                available={browserTabs(os)}
                onPage={(url, title) => paneDispatch({ type: "page", session: owner.key, paneTab: tab.id, url, title: title === "" ? null : title })}
                onOpenOutside={(url) => {
                  if (isPageUrl(url) && url !== BLANK) void openUrl(url).catch(() => {});
                }}
                onEscape={toTerminalFromPane}
                announce={announce}
                regionTarget={regionTarget}
                onRegion={addRegion}
                viewport={viewportOf(tab)}
                onViewport={openViewportMenu}
                ref={(bar) => {
                  // The address box of a new blank tab takes the keyboard through this (openPageInPane); the palette's "Select region" the region.
                  const key = ownerPageKey(owner.key, tab.id, pagesId);
                  if (bar) {
                    addressBars.current.set(key, bar);
                    regionTabs.current.set(key, bar);
                  }
                  return () => {
                    addressBars.current.delete(key);
                    regionTabs.current.delete(key);
                  };
                }}
              />
            ) : (
              <Preview
                entry={currentEntry(tab)}
                os={os}
                canBack={tab.index > 0}
                canForward={tab.index < tab.history.length - 1}
                onBack={() => stepHistory(tab, panel, -1)}
                onForward={() => stepHistory(tab, panel, 1)}
                onOpen={(target) => {
                  // A link to a file of the other panel is an open there, which says the tab limit and where it opened.
                  if (panelOfPath(target.path) !== panel) void openInPane(target);
                  else paneDispatch({ type: "navigate", session: owner.key, paneTab: tab.id, project: paneProjectNow, target });
                }}
                onView={(v) => paneDispatch({ type: "setView", session: owner.key, paneTab: tab.id, view: v })}
                onPlace={(place) => paneDispatch({ type: "place", session: owner.key, paneTab: tab.id, place })}
                onDirty={(path, dirty) => {
                  noteDirty(path, dirty);
                  // An edit keeps a preview tab before anything can replace it.
                  if (dirty && tab.preview === true) paneDispatch({ type: "keep", session: owner.key, paneTab: tab.id });
                }}
                {...extras}
                active={active}
                onEscape={toTerminalFromPane}
                announce={announce}
                regionTarget={regionTarget}
                onRegion={addRegion}
                viewport={panel === "browser" ? viewportOf(tab) : null}
                onViewport={panel === "browser" ? openViewportMenu : undefined}
                ref={(preview) => {
                  const key = ownerPageKey(owner.key, tab.id, pagesId);
                  if (preview) {
                    regionTabs.current.set(key, preview);
                    textTabs.current.set(key, preview);
                  }
                  return () => {
                    regionTabs.current.delete(key);
                    textTabs.current.delete(key);
                  };
                }}
              />
            )
          }
        />
      ) : null;
    return (
      <SidePane
        panel={panel}
        plus={panel === "browser" ? { label: "New tab", menu: false, disabled: browserTabs(os) ? undefined : PAGES_UNAVAILABLE } : { label: "Open a file", menu: true }}
        menu={{ label: panel === "browser" ? "Browser menu" : "Files menu" }}
        expand={{ on: stack.expanded === panel, others: stack.shown.length >= 2 }}
        hideKeys={keysOf(panel)}
        onExpand={() => paneDispatch({ type: "expand", panel, session: owner.key })}
        onMenu={(anchor, opener) => (panel === "browser" ? setBrowserMenu : setFilesMenu)({ anchor, opener })}
        onKeep={(id) => paneDispatch({ type: "keep", session: owner.key, paneTab: id })}
        tabs={tabsHere.map((t) => ({ id: t.id, title: paneTitles.get(t.id) ?? "", path: currentEntry(t).path, kind: tabKind(isBrowserTab(t), currentEntry(t).path), openedBy: t.opened_by, unseen: t.unseen, unsaved: !isBrowserTab(t) && isUnsaved(unsaved, currentEntry(t).path, osName), preview: t.preview === true }))}
        activeId={paneActive}
        onSelect={(id) => paneDispatch({ type: "select", session: owner.key, paneTab: id })}
        onClose={(id) => {
          const tab = tabsHere.find((t) => t.id === id);
          if (!tab) return;
          if (askToClose(owner.key, tab)) return;
          paneDispatch({ type: "close", session: owner.key, paneTab: id });
          announce(closedText(paneTabName(tab, paneTitles)));
        }}
        onMove={(id, to) => {
          const tab = tabsHere.find((t) => t.id === id);
          if (!tab) return;
          // The strip holds only this panel's tabs, so `to` is already the index among them.
          paneDispatch({ type: "move", session: owner.key, paneTab: id, to });
          announce(movedText(paneTabName(tab, paneTitles), to, tabsHere.length));
        }}
        onHide={() => togglePanel(panel)}
        onPlus={panel === "browser" ? newBrowserTab : (anchor, opener) => setPlusMenu({ anchor, opener })}
      >
        {panel === "files" && owner.tabId !== null ? (
          <FilesPanel
            key={owner.tabId}
            ref={filesPanel}
            session={owner.tabId}
            place={ownerPlace}
            saved={paneTabs.tree}
            treeView={view.pane.tree ?? { hidden: false, width: null }}
            position={filesSettings?.tree_position ?? FILES_DEFAULTS.tree_position}
            os={os}
            home={home}
            activePath={activeTabHere && !isBrowserTab(activeTabHere) ? currentEntry(activeTabHere).path : null}
            pasteTo={(() => {
              const to = deliveryTo(owner.tabId!, rows, panelIdRef.current);
              return to ? { name: to.name, ...(to.refused === undefined ? {} : { refused: to.refused }) } : null;
            })()}
            file={tabsBody ?? <EmptyFiles recent={paneRecent} onOpenFile={openFromPane} onBrowse={browseFile} onRecent={(path) => void openInPane({ path })} />}
            onSaved={(tabId, tree) => {
              // A late save for a shell that has just become a session lands under the session's key, which the list holds by then.
              const session = ownerKeyOf(tabId, panelIdRef.current);
              if (session === SHELL_OWNER || stateRef.current.infos.some((i) => i.tab_id === session)) paneDispatch({ type: "tree", session, tree });
            }}
            onTreeView={(v) => paneDispatch({ type: "treeView", view: v })}
            onOpen={openFromTree}
            onPaste={(path) => void pasteInto(owner.tabId!, [path])}
            onEscape={() => void toTerminalFromPane()}
            announce={announce}
          />
        ) : panel === "browser" && tabsBody === null ? (
          <EmptyBrowser available={browserTabs(os)} ports={owner.shell ? [] : focusedRow?.ports ?? []} onNewTab={newBrowserTab} onPort={(url) => void openPageInPane(url)} onOpenHtml={openHtmlFile} />
        ) : tabsBody !== null ? (
          tabsBody
        ) : (
          <EmptyFiles recent={paneRecent} onOpenFile={openFromPane} onBrowse={browseFile} onRecent={(path) => void openInPane({ path })} />
        )}
      </SidePane>
    );
  };
  // The stack is the window's: its panels whether or not the pane is open, so nothing inside changes while the pane holds and folds.
  const paneNode =
    os ? (
      <PanelStack panels={stackPanels(stack)} weights={stack.weights} render={renderPanel} onWeights={(weights) => paneDispatch({ type: "weights", session: owner.key, weights })} onDividerGone={() => focusPane(currentPanel() ?? "files")} />
    ) : undefined;
  // The sidebar marks the selected row as on screen, except under the History view, where the terminals stay mounted but none is drawn.
  const onScreenIds = mainView === "history" || !focusedId ? [] : [focusedId];
  useViewReport(endpoint, viewFacts);
  return (
    <PaneContext.Provider value={paneOpener}>
    <PagePaneContext.Provider value={browserTabs(os) ? pageOpener : null}>
    <div ref={ref} className="live-app">
      {endpoint && settled && loaded && (
        <MainWindow
          needsYou={needsYou}
          width={width}
          height={height}
          sidebarPref={sidebarPref}
          sidebarWidth={view.sidebar_width}
          onSidebarWidth={(w) => dispatch({ type: "sidebarWidth", width: w })}
          onSidebarReset={() => dispatch({ type: "resetSidebarWidth" })}
          rows={sidebarRows}
          selectedId={focusedId}
          visibleIds={onScreenIds}
          pane={paneNode}
          paneShown={view.pane.open}
          paneAlone
          paneExpanded={stack.expanded !== null}
          onTerminalsCovered={keyboardIntoExpanded}
          onPaneMode={setPaneMode}
          paneWidth={view.pane.width}
          onPaneWidth={(w) => paneDispatch({ type: "width", width: w })}
          onDividerGone={() => focusPane(currentPanel() ?? "files")}
          terminalMinWidth={terminalMinWidth}
          mainView={
            mainView === "history" && endpoint && os ? (
              <LiveHistory
                endpoint={endpoint}
                rows={rows}
                conversations={conversations}
                size={() => size.current}
                background={() => historyBackground(appearance, profiles, defaultProfileId)}
                announce={announce}
                onGoTo={(tabId) => {
                  setOverlay((o) => (jumpCloses(o) ? null : o));
                  pick(tabId);
                  setTimeout(() => actions.focusTerminal(), 0);
                }}
                onResumed={pick}
                onNote={(text) => actions.notify(text)}
                agents={catalog?.agents}
                onSettings={() => openSettings("history")}
                onOpenFile={(link) => {
                  setMainView("sessions");
                  openInPane(link);
                }}
                onClose={() => {
                  setMainView("sessions");
                  setTimeout(() => actions.focusTerminal(), 0);
                }}
              />
            ) : undefined
          }
          os={os}
          windowControls={{ maximized, onMinimize: () => void minimizeWindow(), onToggleMaximize: () => void toggleMaximize(), onClose: () => void closeWindow() }}
          requests={requests}
          renderCard={(r) => liveCard(r)}
          onJumpRequest={jumpToRequest}
          readScreen={endpoint ? (id) => peekScreen(endpoint, id) : undefined}
          canPeek={(id) => canPeek(infos.find((i) => i.tab_id === id), !!endpoint)}
          peekFont={fontStack(terminalFont.family, terminalFont.wtFamily)}
          onPeekClose={() => actions.focusTerminal()}
          drawer={drawerRequest !== undefined}
          drawerCard={drawerRequest && liveCard(drawerRequest, true)}
          onDrawerClose={() => setDrawerId(undefined)}
          footer={footer}
          onOpenMenu={(button) => {
            const r = button.getBoundingClientRect();
            const next = pressMenuButton(menu, { anchor: menuAnchor(r, button.closest(".window__brand") !== null), back: button });
            setMenu(next.menu);
            next.focus?.focus();
          }}
          menuOpen={menu !== null}
          shell={{ terminal: shellTerminal, headerName: panelTab?.profileName, hidden: view.shell_hidden, failed: shellFailed, onRetry: retryShell, openDisabled: !panelTab, forceOpen: shellForced, onToggle: toggleShell, onOpenAsSession: () => void openAsSession() }}
          composer={false}
          statusBar={false}
          renderTerminal={renderTerminal}
          paneBar={
            restartInfo
              ? { id: restartInfo.tab_id, node: <RestartBar key={`${restartInfo.tab_id}-${restarting!.mode}`} needsAck={actions.restartNeedsAck()} text={restartBarText(restartInfo, restarting!.mode, rows.find((r) => r.id === restartInfo.tab_id)?.status === "working", actions.sessionSkipsAll(restartInfo), restarting!.command)} onCancel={actions.cancelRestart.bind(actions)} onRestart={(acknowledged) => void actions.confirmRestart(acknowledged)} /> }
              : pauseInfo && pauseBar
                ? {
                    id: pauseInfo.tab_id,
                    node:
                      pauseBar.kind === "confirm" ? (
                        <PauseBar text={pauseBarText(pauseInfo)} action="Pause" onCancel={actions.cancelPause.bind(actions)} onAction={() => void actions.confirmPause()} />
                      ) : (
                        <PauseBar text={PAUSED_TYPING_TEXT} action="Continue" cancel="Dismiss" onCancel={actions.cancelPause.bind(actions)} onAction={() => void actions.continueFromBar()} />
                      ),
                  }
                : undefined
          }
          onModeMenu={(id, anchor) => setModeMenu({ id, anchor, from: "chip" })}
          canChangeMode={(row) => offersModeChange(row, infos.find((i) => i.tab_id === row.id))}
          headerBar={reopening
            ? <RestartBar key={`reopen-${reopening.tabId ?? "last"}`} text={reopenBarText(reopening.tabId === undefined ? closed[0] : closed.find((info) => info.tab_id === reopening.tabId), detections.find((d) => d.cli === "antigravity"), detectionFailed.has("antigravity"))} actionLabel="Reopen as administrator" needsAck onCancel={actions.cancelReopen.bind(actions)} onRestart={(acknowledged) => void actions.confirmReopen(acknowledged)} />
            : closingInfo && <CloseBar text={closeBarText(closingInfo)} onCancel={actions.cancelClose.bind(actions)} onCloseNow={() => void actions.confirmClose()} />}
          toast={toast && <Toast text={toast.text} actionLabel={toast.reopenId ? "Reopen" : undefined} onAction={() => void actions.reopenFromToast()} />}
          notice={toast ? { id: toast.id, text: toast.text } : notice}
          sayRef={sayRef}
          renamingId={renaming}
          onRename={(id, name) => void actions.commitRename(id, name)}
          onRenameCancel={(opts) => actions.cancelRename(opts)}
          onReorder={(ids) => actions.reorder(ids)}
          grouped={view.grouped}
          onSelect={pick}
          onReview={reviewSession}
          scriptControl={scriptControl}
          onRunScript={runRepoScript}
          onStopScript={stopRepoScript}
          onSetup={(id) => {
            setAgentsFrom(rowSetupStart(sidebarRows.find((r) => r.id === id)?.agent ?? "claude"));
            openSettings("agents");
          }}
          menuItems={os ? menuItems : undefined}
          onMenuRun={onMenuRun}
          onPalette={() => setOverlay("palette")}
          onToggleSidebar={() => toggleSidebar(view)}
          panelButtons={panelButtonsFor(panelsOn, paneNews, keysOf)}
          onTogglePanel={(id) => isPanelId(id) && togglePanel(id)}
          noneSelected={nav.noneSelected}
          navCursor={nav.cursor}
        />
      )}
      {modeMenu && (
        <ContextMenu
          label={`Mode for ${infos.find((i) => i.tab_id === modeMenu.id)?.name ?? "the terminal"}`}
          items={(() => {
            const info = infos.find((i) => i.tab_id === modeMenu.id);
            return modeMenuItems(info?.mode ?? undefined, info?.agent ? modesOf(info.agent) : undefined);
          })()}
          anchor={modeMenu.anchor}
          onRun={(itemId) => {
            setModeMenu(null);
            const mode = modeOfItem(itemId);
            // The current mode, or a session that can't change: nothing opens, so the focus goes back where it was.
            if (!mode || !askRestart(modeMenu.id, mode)) returnFromModeMenu(modeMenu);
          }}
          onClose={({ refocus }) => {
            setModeMenu(null);
            if (refocus) returnFromModeMenu(modeMenu);
          }}
        />
      )}
      {browserMenu && (
        <ContextMenu
          label="Browser menu"
          items={browserMenuItems(menuTarget(frontTab), { pages: browserTabs(os), settings: browserSettings, failed: browserSettingsFailed, viewport: viewportOf(frontTab), shot: shotWhy(), autoNote: autoOpenNoteOf(focusedInfo, hooks) })}
          anchor={browserMenu.anchor}
          onRun={(itemId) => {
            const { opener } = browserMenu;
            const choice = browserMenuChoice(itemId);
            const target = menuTarget(frontTab);
            setBrowserMenu(null);
            // Focus goes back to the ⋯ button first, so a dialog that closes without a pick returns it there.
            opener.focus();
            if (choice === null) return;
            if (choice.kind === "copy" && target.kind === "page") {
              navigator.clipboard.writeText(target.url).then(
                () => announce("Copied the link."),
                () => announce("Couldn't copy the link."),
              );
            } else if (choice.kind === "outside" && target.kind === "page") {
              if (isPageUrl(target.url) && target.url !== BLANK) void openUrl(target.url).catch(() => {});
            } else if (choice.kind === "html") openHtmlFile();
            else if (choice.kind === "clear") setClearData("ask");
            else if (choice.kind === "shot") takeShot(choice.full);
            else if (choice.kind === "viewport") setViewport(choice.viewport);
            else if (choice.kind === "links") toggleBrowserSetting("terminal_links");
            else if (choice.kind === "auto") toggleBrowserSetting("open_agent_html");
            else if (choice.kind === "cookies") setCookieRule(choice.rule);
          }}
          onClose={({ refocus }) => {
            const { opener } = browserMenu;
            setBrowserMenu(null);
            if (refocus) opener.focus();
          }}
        />
      )}
      {filesMenu && os && (
        <ContextMenu
          label="Files menu"
          items={filesMenuItems({ settings: filesSettings, failed: filesSettingsFailed, treeShown: !view.pane.tree?.hidden, os })}
          anchor={filesMenu.anchor}
          onRun={(itemId) => {
            const { opener } = filesMenu;
            setFilesMenu(null);
            // Focus goes back to the ⋯ button first, so a palette that closes without a pick returns it there.
            opener.focus();
            runFilesMenu(itemId);
          }}
          onClose={({ refocus }) => {
            const { opener } = filesMenu;
            setFilesMenu(null);
            if (refocus) opener.focus();
          }}
        />
      )}
      {viewportMenu && (
        <ContextMenu
          label="Viewport"
          items={viewportRows(viewportOf(frontTab))}
          anchor={viewportMenu.anchor}
          onRun={(itemId) => {
            const { opener } = viewportMenu;
            const viewport = viewportChoice(itemId);
            viewportBack.current = { picked: viewport, opener };
            setViewportMenu(null);
            if (viewport !== undefined) setViewport(viewport);
          }}
          onClose={({ refocus }) => {
            const { opener } = viewportMenu;
            setViewportMenu(null);
            if (refocus) viewportBack.current = { picked: undefined, opener };
          }}
        />
      )}
      {plusMenu && (
        <ContextMenu
          label="Open a file"
          items={plusMenuItems(paneRecent)}
          anchor={plusMenu.anchor}
          onRun={(itemId) => {
            const { opener } = plusMenu;
            const choice = plusChoice(itemId, paneRecent);
            setPlusMenu(null);
            if (choice === null) return void opener.focus();
            if (choice.kind === "recent") return void openInPane({ path: choice.path });
            // Focus goes back to the + button first, so a palette or a dialog that closes without a pick returns it there.
            opener.focus();
            if (choice.kind === "openFile") openFromPane();
            else browseFile();
          }}
          onClose={({ refocus }) => {
            const { opener } = plusMenu;
            setPlusMenu(null);
            if (refocus) opener.focus();
          }}
        />
      )}
      {/* Window-wide layers share z 20, so this order is their stacking: onboarding, then the launcher over it, then every dialog over
          both (overlayStacking.test.ts). */}
      {onboarding && endpoint && (
        <div className="live-app__onboarding">
          <LiveOnboarding
            endpoint={endpoint}
            onDone={() => {
              setOnboardingShown("done");
              refreshSetup();
              void sync?.markOnboarded().catch(() => {});
            }}
          />
        </div>
      )}
      {launcherOpen && !reopening && (
        <LiveLauncher
          detections={detections}
          detectionFailed={detectionFailed}
          endpoint={endpoint}
          initialElevated={launcherElevated}
          os={os}
          size={() => size.current}
          onStarted={started}
          onSetupStarted={({ tabId, request, text }) => {
            pendingAgents.current.set(tabId, { seen: false, request, text });
            setPendingTick((n) => n + 1);
          }}
          announce={announce}
          onClose={() => setLauncherOpen(false)}
        />
      )}
      {menu && os && (
        <AppMenu
          os={os}
          anchor={menu.anchor}
          isTrigger={isMenuTrigger}
          onRun={(item: AppMenuRun) => {
            const { back } = menu;
            setMenu(null);
            if (item === "history") {
              // Already open: the menu closes and focus goes back. Otherwise the view takes the focus when it mounts.
              if (mainViewRef.current === "history") return void (back?.isConnected ? back.focus() : actions.focusTerminal());
              return void setMainView("history");
            }
            if (item === "instructions" || item === "departures") return void setOverlay(item);
            openSettings(item.slice("settings:".length) as SettingsSection);
          }}
          onClose={({ refocus }) => {
            const { back } = menu;
            setMenu(null);
            if (refocus) back?.isConnected ? back.focus() : actions.focusTerminal();
          }}
        />
      )}
      {overlay === "palette" && os && <LivePalette recent={view.recent_commands} moved={MOVED_COMMANDS} sessions={paletteSessions(rows)} os={os} labels={liveLabels} hidden={hiddenCommands} tab={owner.tabId} filesOnly={filesOnly} onOpenFile={(path) => { setOverlay(null); openInPane({ path }); }} onRun={runFromPalette} onClose={() => setOverlay(null)} />}
      {overlay === "departures" && (
        <LiveDepartures
          rows={taskRows}
          requests={requests}
          reduced={window.matchMedia("(prefers-reduced-motion: reduce)").matches || document.documentElement.dataset.motion === "reduce"}
          onJump={(id) => {
            setOverlay(null);
            pick(id);
            setTimeout(() => actions.focusTerminal(), 0);
          }}
          onAllSessions={() => { actions.focusTerminal(); setOverlay("palette"); }}
          // The board restores a usable opener, or asks for terminal focus after closing.
          onClose={(focusTerminal) => {
            setOverlay(null);
            if (focusTerminal) setTimeout(() => actions.focusTerminal(), 0);
          }}
          renderCard={(r, initialFocus, restore) => (
            <LiveCard
              key={r.id}
              request={r}
              initialFocus={initialFocus}
              onRestoreFocus={restore}
              onJump={(request) => { setOverlay(null); jumpToRequest(request); }}
              onExpand={(request) => {
                setOverlay(null);
                setDrawerId(request.id);
                setTimeout(() => focusPendingCard(document, "drawer"), 0);
              }}
              onAnswer={answerRequest}
            />
          )}
        />
      )}
      {review && (
        <ReviewSheet
          task={review.task}
          tabId={review.tabId}
          changes={review.changes}
          agentName={reviewAgentName(infos.find((i) => i.tab_id === review.tabId))}
          api={reviewApi(review.endpoint, review.task.id)}
          onClose={() => setReview(null)}
          onDone={(message) => {
            actions.notify(message);
            void refreshTasks();
          }}
          onAskAgent={askAgent}
        />
      )}
      {overlay === "instructions" && (
        <LiveInstructions
          endpoint={endpoint}
          folder={dialogDir()}
          prefs={filesPrefs}
          announce={announce}
          onClose={() => {
            setOverlay(null);
            setTimeout(() => actions.focusTerminal(), 0);
          }}
        />
      )}
      {overlay === "settings" && (
        <LiveSettings
          endpoint={endpoint ?? undefined}
          sync={sync ?? undefined}
          section={settingsSection}
          onSection={showSettingsSection}
          agentsStart={agentsFrom ?? undefined}
          initialCwd={settingsCwd}
          announce={announce}
          onProfilesSaved={reloadProfiles}
          onAgentsChanged={() => {
            refreshSetup();
            setSettingsRefresh((n) => n + 1);
          }}
          hooksUndo={hooksUndo}
          onHooksUndo={setHooksUndo}
          found={found}
          accountsRefresh={accountsRefresh}
          companyRefresh={companyRefresh}
          settingsRefresh={settingsRefresh}
          running={runningTabs}
          hooks={hooks}
          onSignIn={(agent) => void openCliTask(agent, "sign_in")}
          onUpdate={(agent) => void openCliTask(agent, "update")}
          onNotifications={() => {
            setAgentsFrom(null);
            showSettingsSection("notifications");
          }}
          onClose={(focusTerminal) => {
            setOverlay(null);
            if (focusTerminal) setTimeout(() => actions.focusTerminal(), 0);
          }}
        />
      )}
      {overlay === "shortcuts" && os && <LiveShortcuts os={os} onClose={() => setOverlay(null)} />}
      {runAsk && <ScriptsTrustDialog scripts={runAsk.scripts} busy={runAsk.busy} error={runAsk.error} allowLabel="Allow and run" cancelLabel="Cancel" onAllow={() => void allowRun()} onCancel={() => setRunAsk(null)} />}
      {quitAsk && <QuitDialog count={quitAsk.count} busy={quitAsk.busy} error={quitAsk.error} onQuit={() => void confirmQuit()} onCancel={cancelQuitAsk} />}
      {closeAsk && <CloseDialog busy={closeAsk.busy} error={closeAsk.error} onChoose={(keep) => void chooseClose(keep)} onCancel={cancelCloseAsk} />}
      {/* Asked once, after the first-run onboarding, when StackADE's own default folder couldn't be made. */}
      {endpoint && sync && onboardingShown === "done" && <LiveDefaultFolderPrompt endpoint={endpoint} sync={sync} announce={announce} onState={setFolderPromptState} />}
      {saveAsk && <SaveDialog name={lastSegment(saveAsk.path)} onChoose={answerSaveAsk} />}
      {clearData !== null && <ClearDataDialog busy={clearData === "busy"} onClear={() => void clearBrowserData()} onCancel={() => setClearData(null)} />}
    </div>
    </PagePaneContext.Provider>
    </PaneContext.Provider>
  );
}

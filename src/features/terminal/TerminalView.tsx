import "@xterm/xterm/css/xterm.css";
import { FitAddon } from "@xterm/addon-fit";
import { Terminal, type ITerminalOptions } from "@xterm/xterm";
import { useContext, useEffect, useEffectEvent, useLayoutEffect, useMemo, useRef, useState } from "react";
import { focusOnChange, focusOnShow, focusOnUnblock, type FocusRun } from "./terminalFocus";
import { shellTerminalFocused } from "../sessions/shellPanelFocus";
import type { Endpoint } from "../../generated/Endpoint";
import type { Platform } from "../../generated/Platform";
import type { Resize } from "../../generated/Resize";
import { osOfPlatform } from "../../lib/keymap";
import { copyKey, shortcutOwner, takePasteKey } from "./terminalKeys";
import { trackLastLine } from "./lastLine";
import { onCoreEvent } from "../../lib/api/coreEvents";
import { claimsKey } from "../sessions/useNavigation";
import { imageOnlyPaste } from "../regions/imagePaste";
import { type Entered, PtySocket } from "../../lib/api/ptySocket";
import { trustedSink } from "../../lib/api/elevated";
import { LatencyMeter } from "../perf/latency";
import { openUrl } from "@tauri-apps/plugin-opener";
import { useOpenInPane, useOpenPageInPane } from "../pane/PaneContext";
import { PerfOverlay } from "../perf/PerfOverlay";
import { isPerfToggle } from "../perf/perfToggle";
import { ENDED_LINE, FAILED_LINE } from "./coreRestart";
import { processExited } from "./processExit";
import { jumpFrom, promptTarget, trackPrompts, type Prompt } from "./promptMarks";
import "./PromptMarks.css";
import { pathLinkProvider } from "./pathLinks";
import { linkTarget, urlLinkProvider, webLinkHandler } from "./urlLinks";
import { holdLinkClicks } from "./linkClick";
import { trackHighlight } from "./highlight";
import { holdLeftDrag } from "./leftDrag";
import { holdRightButton } from "./rightButton";
import { takeRightClick } from "./rightClickPaste";
import { useRightClickPastes } from "./rightClickSetting";
import { useBrowserSettings } from "../browser/browserSettings";
import { isQueryReply, ReplayGate } from "./replayGate";
import { takeHeldPaste, trackHeldLines } from "./heldPaste";
import { sendsFirstSize, shouldFit } from "./fitGate";
import { FitHoldContext, fitHold } from "./fitHold";
import { registerTerminal } from "./terminals";
import { loadRenderer, type RendererKind } from "./renderer";
import { privateRedraw, reportMissingRedraw, syncRedraw } from "./syncRedraw";
import { SizedReplay } from "./sizedReplay";
import { topAnchoredFit } from "./topAnchor";
import { trackColorSchemeMode } from "./colorSchemeMode";
import { BUNDLED_FONT, fontStack } from "./terminalFont";
import { appHighContrast, appScheme, resolveTerminalTheme, type TerminalThemeInput } from "./terminalTheme";
import { useScreenScale } from "./useScreenScale";
import { windowsPty } from "./windowsPty";

/** The terminal theme settings, without the app's scheme, which the terminal reads itself. */
export type TerminalThemeProp = Omit<TerminalThemeInput, "app">;
const FOLLOW_APP: TerminalThemeProp = { setting: "follow-app", imported: [] };

/** Whether a key press is turned into the "Paused. Continue to type." bar instead of being sent: a live session that is frozen. */
export const blockedInput = (core: "live" | "ended" | "failed", paused: boolean): boolean => core === "live" && paused;

/** Focus reports (`CSI I`/`CSI O`) and mouse reports (SGR, or X10's `CSI M` plus three bytes): the terminal sends these itself, so they are not typing. */
export const isTerminalReport = (data: string): boolean => /^\x1b\[(?:[IO]|<\d+;\d+;\d+[Mm]|M[\s\S]{3})$/.test(data);

/**
 * What becomes of `data` while the tab is paused; `typed` when a key press sent it. Keys and pastes are not sent, and the pane
 * says why. The terminal's answer to the question where the cursor is goes on: whoever asked did so before the pause, and the core
 * leaves the answer to this window (`Session::takes_input`). F3 with a modifier reads like one, so only the key press tells them apart.
 */
export function whilePaused(data: string, typed: boolean): "send" | "drop" | "say" {
  if (!typed && /^\x1b\[\d+;\d+R$/.test(data)) return "send";
  return isTerminalReport(data) ? "drop" : "say";
}

/**
 * What becomes of `data` while the terminal isn't connected (`PtySocket`): "kept" for a key, a paste or an input method's text;
 * "leftOut" for a paste with a line break, since nobody pressed Enter for its lines (U+FDD0 is the line break of heldPaste.ts); "mouse"
 * for a report, and for the arrows xterm makes of the wheel and of Alt+click; "own" for what xterm says by itself all the time, its
 * answers and focus reports. F3 with a modifier reads like an answer and a pressed arrow like the wheel's: `typed`, true when a key
 * press sent it, tells them apart.
 */
export function inputKind(data: string, typed: boolean): Entered | "own" {
  if (typed) return "kept";
  if (isQueryReply(data) || /^\x1b\[[IO]$/.test(data)) return "own";
  if (isTerminalReport(data) || /^(?:\x1b[[O][ABCD])+$/.test(data)) return "mouse";
  return /[\r\n\ufdd0]/.test(data) ? "leftOut" : "kept";
}

type Props = {
  endpoint: Endpoint;
  tabId: string;
  /**
   * The number of the process this terminal is made for (`SessionInfo.generation`), read once: a later change names the process of
   * a Restart, which this terminal's keys must never reach. Left out where nobody knows it.
   */
  generation?: number;
  /** True for a session running as administrator: its keystrokes and size go through the window's own path, never the pty socket. */
  elevated?: boolean;
  /** A line shown over the terminal until the first output arrives ("Starting Claude Code in my-app…"). */
  placeholder?: string;
  /** Hears the first output. The owner of `placeholder` drops it then, so it stays gone when this terminal is mounted again. */
  onOutput?: () => void;
  /** Hears the terminal's size once it is measured and whenever it changes. */
  onSize?: (cols: number, rows: number) => void;
  /** This is the selected session's terminal: it takes focus when it appears, is selected or shown again, or `focusToken` changes. Default true. */
  autoFocus?: boolean;
  /** An overlay, the launcher or a held link has the keyboard; the terminal doesn't take focus meanwhile. */
  focusBlocked?: boolean;
  /** Bumping this takes focus back to the terminal (a closed question or a finished rename hands the keys back). */
  focusToken?: number;
  /** False while the terminal is kept mounted but hidden behind another session's. It fits and takes focus when this turns true. Default true. */
  visible?: boolean;
  /** True while the session is paused: typing sends nothing and calls `onBlockedInput`. */
  paused?: boolean;
  /** Hears a key press that was not sent because the session is paused. */
  onBlockedInput?: () => void;
  /** Each new token scrolls once to the previous (-1) or next (1) shell prompt. */
  promptJump?: { token: number; by: -1 | 1 };
  /** Hears where a prompt jump landed (1-based index, count, the exit code of that prompt's command), or null when there was no prompt that way. */
  onPromptJump?: (result: { index: number; total: number; exit: number | null } | null) => void;
  /** The Appearance terminal theme and this profile's override. A change applies at once. Default: follow the app. */
  theme?: TerminalThemeProp;
  /** The resolved terminal font (terminalFont.ts). A change applies at once. Default: the bundled font at 13 px. */
  font?: { family: string; size: number; wtFamily?: string };
  /** Hears an image-only paste (Ctrl+V, or ⌘V on macOS, with an image on the clipboard). Any other paste goes to the terminal as before. */
  onImagePaste?: (image: Blob) => void;
  /** The process behind this terminal ended (the core's exit frame), after the line saying so is written. Read through a ref. */
  onExited?: (code: number) => void;
  /**
   * The tab runs a later process than the one this terminal is made for (a Restart or Resume while the connection was down), by its
   * number. This terminal takes no more input and hears no more output: it has to be made anew. Read through a ref.
   */
  onOtherProcess?: (generation: number) => void;
  /** Says through the window's announcer why a copy, or a right-click's paste, failed. */
  announce?: (text: string) => void;
  /** False where file paths in the output aren't links. Default true. Read at each hover. */
  pathLinks?: boolean;
};

const BUNDLED = { family: BUNDLED_FONT, size: 13 };

/** The options every session's terminal starts with. The exit-code marks (promptMarks.ts) draw with registerDecoration, a proposed API. */
export function terminalOptions({ platform, ...o }: Pick<ITerminalOptions, "fontFamily" | "fontSize" | "theme" | "minimumContrastRatio" | "linkHandler"> & { platform: Platform }): ITerminalOptions {
  const pty = windowsPty(platform);
  return { ...o, cursorBlink: true, scrollback: 10_000, allowProposedApi: true, ...(pty && { windowsPty: pty }) };
}

/** Waits for a font so xterm measures its cells with the right glyphs. Gives up after a second; a missing font is not an error. */
function loadFont(family: string, size: number, wtFamily?: string): Promise<void> {
  const stack = fontStack(family, wtFamily);
  // The bold face too, so a bundled font's bold isn't drawn from the fallback.
  const load = Promise.all([document.fonts.load(`${size}px ${stack}`), document.fonts.load(`bold ${size}px ${stack}`)]).then(() => {});
  const timeout = new Promise<void>((done) => setTimeout(done, 1000));
  return Promise.race([load, timeout]).catch(() => {});
}

/** One session's terminal. */
export function TerminalView({ endpoint, tabId, generation, elevated = false, placeholder, onOutput, onSize, autoFocus = true, focusBlocked = false, focusToken = 0, visible = true, paused = false, onBlockedInput, promptJump, onPromptJump, theme = FOLLOW_APP, font = BUNDLED, onImagePaste, onExited, onOtherProcess, announce, pathLinks = true }: Props) {
  const host = useRef<HTMLDivElement>(null);
  const meter = useMemo(() => new LatencyMeter(), []);
  const [renderer, setRenderer] = useState<RendererKind>("dom");
  const [perfOpen, setPerfOpen] = useState(false);
  const [gotOutput, setGotOutput] = useState(false);
  // The effect below must not restart when the parent passes a new callback.
  const sizeRef = useRef(onSize);
  sizeRef.current = onSize;
  const outputRef = useRef(onOutput);
  outputRef.current = onOutput;
  // The row's info can arrive after the terminal mounts, so a change re-routes the running socket instead of restarting the terminal.
  const elevatedRef = useRef(elevated);
  elevatedRef.current = elevated;
  const socketRef = useRef<PtySocket | null>(null);
  // Guard: the first render's, never a later one. A Restart changes the tab's number at once, while this terminal, which shows the
  // old shell, stays until the answer comes: by the new number it would hand the new shell keys typed into the old one (#754).
  const madeFor = useRef(generation);
  const pausedRef = useRef(paused);
  pausedRef.current = paused;
  const imagePasteRef = useRef(onImagePaste);
  imagePasteRef.current = onImagePaste;
  const exitedRef = useRef(onExited);
  exitedRef.current = onExited;
  const otherRef = useRef(onOtherProcess);
  otherRef.current = onOtherProcess;
  const blockedRef = useRef(onBlockedInput);
  blockedRef.current = onBlockedInput;
  const termRef = useRef<Terminal | null>(null);
  // The fit addon's fit behind the top anchor (topAnchor.ts), or that fit when it also draws in the same frame
  // (syncRedraw.ts): every fit goes through it, whoever asks.
  const fitRef = useRef<{ fit(): void } | null>(null);
  const visibleRef = useRef(visible);
  visibleRef.current = visible;
  // A hidden host measures near empty, and fitting to it would resize the program to 10x4 (#65); showing the tab refits.
  // Nothing fits either while saved output is drawn at the sizes it was written for (sizedReplay.ts); that fits when it is over.
  const replayRef = useRef<SizedReplay | null>(null);
  const fitIfShown = () => {
    const el = host.current;
    if (el && shouldFit(visibleRef.current, el.clientWidth, el.clientHeight, replayRef.current?.active === true)) fitRef.current?.fit();
  };
  // The size this terminal has told the core, its own; null for a terminal made hidden, which waits until it is shown.
  const sentSizeRef = useRef<Resize | null>(null);
  const reportSize = (cols: number, rows: number) => {
    sentSizeRef.current = { cols, rows };
    socketRef.current?.resize(cols, rows);
    sizeRef.current?.(cols, rows);
  };
  const sendFirstSize = () => {
    const term = termRef.current;
    if (!term || !sendsFirstSize(visibleRef.current, sentSizeRef.current !== null, replayRef.current?.active === true)) return;
    reportSize(term.cols, term.rows);
  };
  // While the window runs a layout motion (FitHoldContext) the terminal keeps its grid and the host clips it; the fit waits and runs
  // once when the last hold ends. A release because this terminal is going away must not fit: `alive` is cleared first, because
  // layout-effect cleanups run in order on unmount.
  const layoutMoving = useContext(FitHoldContext);
  const aliveRef = useRef(true);
  const hold = useMemo(
    () =>
      fitHold(() => {
        if (!aliveRef.current || !termRef.current) return;
        fitIfShown();
        sendFirstSize();
      }),
    // Everything the release reads is a ref, so the first render's functions stay right.
    [],
  );
  useLayoutEffect(() => {
    aliveRef.current = true;
    return () => {
      aliveRef.current = false;
    };
  }, []);
  // A layout effect, so the hold is taken before the resize observer hears the first frame of the motion.
  useLayoutEffect(() => {
    if (!layoutMoving) return;
    return hold.hold();
  }, [layoutMoving, hold]);
  const promptsRef = useRef<Prompt[]>([]);
  const jumpRef = useRef(onPromptJump);
  jumpRef.current = onPromptJump;
  const lastJump = useRef<number | null>(null);
  const landedRef = useRef<number | null>(null);
  // Ctrl+click on a path in the output opens it in the side pane; the terminal keeps the latest opener without restarting.
  const openInPane = useOpenInPane();
  const paneRef = useRef(openInPane);
  paneRef.current = openInPane;
  const pathLinksRef = useRef(pathLinks);
  pathLinksRef.current = pathLinks;
  // Where the window has browser tabs a web address opens one in the side pane; elsewhere (null) it opens the system browser.
  const openPage = useOpenPageInPane();
  const pageRef = useRef(openPage);
  pageRef.current = openPage;
  // "Open terminal links here": on until the settings are read.
  const hereRef = useRef(true);
  hereRef.current = useBrowserSettings().settings?.terminal_links ?? true;
  // "Mouse copies and pastes", which also copies a highlight when the button is let go, and leaves the left drag to a program that reads the
  // mouse: off until the settings are read. Read at each click, so a change reaches the open terminals at once.
  const pastesRef = useRef(false);
  pastesRef.current = useRightClickPastes().on === true;
  const announceRef = useRef(announce);
  announceRef.current = announce;
  const themeRef = useRef(theme);
  themeRef.current = theme;
  // Re-applies the theme to the live terminal; set while a terminal exists.
  const restyleRef = useRef<(() => void) | null>(null);
  const fontRef = useRef(font);
  fontRef.current = font;
  // The first terminal waits for its font once; later font changes apply to the running terminal.
  const [fontReady, setFontReady] = useState(false);
  useEffect(() => {
    let live = true;
    void loadFont(fontRef.current.family, fontRef.current.size, fontRef.current.wtFamily).then(() => live && setFontReady(true));
    return () => {
      live = false;
    };
  }, []);

  useEffect(() => {
    const el = host.current;
    if (!el || !fontReady) return;
    const fontFamily = fontStack(fontRef.current.family, fontRef.current.wtFamily);
    const fontSize = fontRef.current.size;
    const resolve = () => resolveTerminalTheme({ ...themeRef.current, app: appScheme(), highContrast: appHighContrast() });
    const first = resolve();
    // The gutter around the cells (app.css) matches the theme's background.
    const paintGutter = (background: string | undefined) => el.style.setProperty("--terminal-bg", background ?? null);
    paintGutter(first.theme.background);
    let current = first.scheme;
    // OSC 8 hyperlinks follow the same rule as a plain web address: the modifier, and only http and https, in the system browser.
    // The "Open terminal links here" setting decides, read when a link is hovered or clicked.
    const inPane = () => linkTarget(pageRef.current, hereRef.current) === "pane";
    const openWeb = (url: string): Promise<void> => {
      const page = pageRef.current;
      if (!page || !inPane()) return openUrl(url);
      page(url);
      return Promise.resolve();
    };
    // A Ctrl+click on a link is StackADE's alone: a program that reads the mouse would open it a second time (linkClick.ts).
    const linkClicks = holdLinkClicks(endpoint.platform);
    const linkHandler = linkClicks.handler(webLinkHandler(endpoint.platform, () => termRef.current?.element, openWeb, inPane));
    const term = new Terminal(terminalOptions({ platform: endpoint.platform, fontFamily, fontSize, theme: first.theme, minimumContrastRatio: first.minimumContrastRatio, linkHandler }));
    const fit = new FitAddon();
    term.loadAddon(fit);
    // Every fit keeps a full-screen program's text in place when rows go (topAnchor.ts).
    const fitAnchored = topAnchoredFit(term, fit);
    fitRef.current = { fit: fitAnchored };
    term.open(el);
    termRef.current = term;
    loadRenderer(term, endpoint.platform, setRenderer);
    // The providers are disposed with the terminal. The web address goes first, so xterm gives it a stretch both would claim.
    term.registerLinkProvider(linkClicks.provider(urlLinkProvider(term, endpoint.platform, openWeb, inPane)));
    term.registerLinkProvider(linkClicks.provider(pathLinkProvider(term, tabId, endpoint.platform, (entry) => paneRef.current(entry), undefined, undefined, () => pathLinksRef.current)));
    const screen = el.querySelector<HTMLElement>(".xterm-screen");
    if (screen) linkClicks.attach(term, screen);
    // The right button is StackADE's, for the menu or its own paste: a program that reads the mouse would paste on it as well (rightButton.ts).
    if (screen && term.element) holdRightButton(term, endpoint.platform, term.element, screen);
    // What is highlighted, and every copy of it (highlight.ts).
    const highlight = trackHighlight(term, endpoint.platform, term.element ?? el, () => pastesRef.current, (text) => announceRef.current?.(text));
    // With the setting off a left drag is StackADE's too, in a program that reads the mouse, and the program gets the clicks (leftDrag.ts).
    const stopLeftDrag = screen && term.element && holdLeftDrag(term, endpoint.platform, term.element, screen, () => pastesRef.current, linkClicks.opens);
    const takeCopyKey = copyKey(osOfPlatform(endpoint.platform), highlight.copy);
    // Whether the terminal shows its last line, for the on-screen report, and the scroll there, for Next unread's arrival.
    const lastLine = trackLastLine(term, () => registration.changed());
    const registration = registerTerminal(tabId, {
      buffer: () => term.buffer.active,
      atLastLine: () => lastLine.current(),
      scrollToLastLine: () => term.scrollToBottom(),
    });
    term.attachCustomKeyEventHandler((e) => {
      if (isPerfToggle(e)) {
        setPerfOpen((open) => !open);
        return false;
      }
      // The app's session shortcuts (launcher, close, reopen, rename, go to, move) belong to the app: the terminal must not type
      // them (Ctrl+T and Ctrl+W are control codes). The app hears the same key on the window.
      const owner = shortcutOwner(e, osOfPlatform(endpoint.platform));
      if (owner === "app") return false;
      // Pressed with AltGr, it types a character on some layouts: the terminal keeps it, and the window's listener, which would run
      // the shortcut and cancel the character, never hears it (terminalKeys.ts).
      if (owner === "terminal") {
        e.stopPropagation();
        return true;
      }
      // Ctrl+V runs the browser's own paste, which arrives as the paste event below; Ctrl+Shift+V does nothing (terminalKeys.ts).
      if (takePasteKey(e, osOfPlatform(endpoint.platform))) return false;
      // Ctrl+C (⌘C on macOS) copies what is highlighted; with no highlight it is the program's.
      if (takeCopyKey(e)) return false;
      // So do the navigation chords once navigation has started (Ctrl+Shift+arrow selects a word until then).
      if (e.type === "keydown" && claimsKey(e, osOfPlatform(endpoint.platform), "terminal")) return false;
      return true;
    });

    // Replies xterm generates while it parses output from before this terminal attached answer nobody (#60).
    const gate = new ReplayGate();
    // Shell integration marks (OSC 133): remember each prompt's line, and mark a finished command's exit code beside it.
    const tracker = trackPrompts(term, () => gate.replaying);
    promptsRef.current = tracker.prompts;
    // Whether PowerShell's own prompt holds pasted lines until Enter (heldPaste.ts).
    const heldLines = trackHeldLines(term);
    // Mode 2031: tell a program that asked when the terminal switches between dark and light. The answer to a 996 query
    // does not pass through term.onData, so it asks the gate itself; a notice is never held back.
    const schemeMode = trackColorSchemeMode(
      term,
      (d) => core === "live" && socket.sendInput(d),
      () => current,
      (d) => core === "live" && gate.allows(d) && socket.sendInput(d),
    );
    // Saved output is drawn at the sizes it was written for, then the terminal takes the size it had, the one the core was told
    // (one that was never shown keeps the program's until it is), and fits again in case its host changed meanwhile.
    const replay = new SizedReplay(term, gate, () => sentSizeRef.current, () => {
      tracker.replayed();
      if (hold.held()) return;
      fitIfShown();
      sendFirstSize();
    }, (covered) => {
      el.toggleAttribute("data-replaying", covered);
      if (!covered) sync?.appears();
    });
    replayRef.current = replay;
    let lastInputError = "";
    const socket = new PtySocket(endpoint, tabId, {
      onOutput: (seq, bytes) => {
        if (bytes.length > 0) {
          setGotOutput(true);
          outputRef.current?.();
        }
        term.write(bytes, () => {
          replay.parsed(seq + bytes.length);
          socket.processed(seq + bytes.length);
        });
      },
      onLive: (seq, sizes) => replay.live(seq, ...sizes),
      onReplaySizes: (sizes) => replay.size(...sizes),
      onDropped: () => replay.dropped(),
      onOtherProcess: (process) => otherRef.current?.(process),
      onReset: (seq, screen) => {
        if (screen.length > 0) {
          setGotOutput(true);
          outputRef.current?.();
        }
        term.reset();
        tracker.reset();
        heldLines.reset();
        landedRef.current = null;
        term.write(screen, () => {
          replay.parsed(seq);
          socket.processed(seq);
        });
      },
      onExit: (code) => processExited((text, done) => term.write(text, done), code, exitedRef.current),
      // The core's own sentence for a refused keystroke or size, written once per distinct message.
      onInputError: (message) => {
        if (message === lastInputError) return;
        lastInputError = message;
        term.write(`\r\n\x1b[2m${message}\x1b[0m\r\n`);
      },
    }, elevatedRef.current ? trustedSink(tabId) : null, madeFor.current ?? null);
    socketRef.current = socket;

    // After a core restart ("ended") or failure ("failed") the session is gone, so no input goes anywhere.
    let core: "live" | "ended" | "failed" = "live";
    const stopCoreEvents = onCoreEvent((e) => {
      if (core !== "live") return;
      core = e.kind === "restarted" ? "ended" : "failed";
      socket.close();
      // The rest of a replay never comes now, and the terminal would keep the replay's size.
      replay.stop();
      term.write(e.kind === "restarted" ? ENDED_LINE : FAILED_LINE);
    }).catch(() => () => {}); // Outside Tauri (tests, a plain browser) there are no core events.

    // xterm tells of a key press just before it sends the key.
    let pressed: string | null = null;
    const subs = [
      term.onKey(({ key }) => (pressed = key)),
      term.onData((d) => {
        const typed = pressed === d;
        pressed = null;
        if (core !== "live") return;
        // A pressed key is never an answer, though F3 with a modifier reads like one.
        if (!typed && !gate.allows(d)) return;
        if (blockedInput(core, pausedRef.current)) {
          const then = whilePaused(d, typed);
          if (then === "send") socket.sendInput(d);
          else if (then === "say") blockedRef.current?.();
          return;
        }
        meter.markInput();
        // Told apart here, as it comes: after a drop xterm may still be drawing old output, and answers the questions in it.
        const kind = inputKind(d, typed);
        if (kind === "own") socket.sendInput(d);
        else socket.enter(d, kind);
      }),
      term.onBinary((d) => core === "live" && !pausedRef.current && socket.sendBytes(d)),
      term.onResize(({ cols, rows }) => {
        if (replay.active) return sync?.resizedElsewhere();
        reportSize(cols, rows);
        replay.fitted();
      }),
      term.onWriteParsed(() => meter.markOutput()),
      tracker,
      heldLines,
      schemeMode,
      lastLine,
    ];

    // While the host resizes, the fit and the draw share the observer's frame, so the canvas xterm clears on a grid change is
    // never shown empty (syncRedraw.ts). Without xterm's private redraw, the fit waits a frame as it did before.
    const redraw = privateRedraw(term);
    if (!redraw) reportMissingRedraw();
    // The WebGL renderer's canvas; the DOM renderer has none.
    const canvas = () => el.querySelector<HTMLCanvasElement>(".xterm-screen canvas:not(.xterm-link-layer)");
    const sync = redraw && syncRedraw(term, fitAnchored, redraw, canvas);
    if (sync) fitRef.current = sync;
    let frame = 0;
    const observer = new ResizeObserver(() => {
      // A layout motion is running: the grid stays as it is, and the release of the hold fits once.
      if (hold.held()) return;
      if (sync) return fitIfShown();
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(fitIfShown);
    });
    observer.observe(el);
    // Made after the WebGL addon's own device-pixel observer (loadRenderer, above), so it hears the same size change just
    // after that one has set the canvas's size, and cleared it, a second time.
    const deviceObserver = new ResizeObserver(() => sync?.deviceResized());
    const drawn = sync && canvas();
    try {
      if (drawn) deviceObserver.observe(drawn, { box: "device-pixel-content-box" });
    } catch {
      // No device-pixel box in this webview (WebKit): xterm's own observer isn't running there either.
    }
    // A terminal made behind another tab keeps xterm's default grid, and sends no size, until it is shown.
    sentSizeRef.current = null;
    fitIfShown();
    sendFirstSize();

    // Capture phase, so an image-only paste, and several lines PowerShell's prompt holds, are taken before xterm sees them; every
    // other paste reaches xterm unchanged. Ctrl+V, the right-click menu's Paste and a dictation tool all come here.
    const onPaste = (e: ClipboardEvent) => {
      const data = e.clipboardData;
      if (!data) return;
      const handler = imagePasteRef.current;
      const index = handler ? imageOnlyPaste(data) : null;
      const file = index === null ? null : data.files[index];
      if (!handler || !file) {
        takeHeldPaste(e, term, heldLines);
        return;
      }
      e.preventDefault();
      e.stopPropagation();
      handler(file);
    };
    el.addEventListener("paste", onPaste, true);
    const stopRightClick = takeRightClick(el, term, heldLines, () => pastesRef.current, (text) => announceRef.current?.(text));

    const scheme = matchMedia("(prefers-color-scheme: dark)");
    const onScheme = () => {
      const o = resolve();
      term.options.theme = o.theme;
      paintGutter(o.theme.background);
      term.options.minimumContrastRatio = o.minimumContrastRatio;
      current = o.scheme;
      schemeMode.notify(o.scheme);
    };
    restyleRef.current = onScheme;
    scheme.addEventListener("change", onScheme);
    const themeWatch = new MutationObserver(onScheme);
    themeWatch.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme", "data-contrast"] });

    return () => {
      void stopCoreEvents.then((stop) => stop());
      restyleRef.current = null;
      el.removeEventListener("paste", onPaste, true);
      stopRightClick();
      highlight.stop();
      stopLeftDrag?.();
      themeWatch.disconnect();
      scheme.removeEventListener("change", onScheme);
      observer.disconnect();
      deviceObserver.disconnect();
      cancelAnimationFrame(frame);
      subs.forEach((s) => s.dispose());
      socket.close();
      socketRef.current = null;
      registration.unregister();
      replay.dispose();
      replayRef.current = null;
      term.dispose();
      termRef.current = null;
      fitRef.current = null;
    };
  }, [endpoint, tabId, meter, fontReady]);

  // A changed display scale (the window moved to another screen, or the system's scale changed) changes how tall a row is and
  // leaves the host's size alone, so no resize says so. Fit again a frame later, once xterm has measured its new cell.
  const scale = useScreenScale();
  const fittedScale = useRef(scale);
  useEffect(() => {
    if (fittedScale.current === scale) return;
    fittedScale.current = scale;
    const frame = requestAnimationFrame(() => {
      if (!hold.held()) fitIfShown();
    });
    return () => cancelAnimationFrame(frame);
  }, [scale]);

  // A changed font applies to the running terminal once it has loaded, then the grid is re-fitted to the new cell size.
  useEffect(() => {
    let live = true;
    void loadFont(font.family, font.size, font.wtFamily).then(() => {
      const term = termRef.current;
      if (!live || !term) return;
      term.options.fontFamily = fontStack(font.family, font.wtFamily);
      term.options.fontSize = font.size;
      fitIfShown();
    });
    return () => {
      live = false;
    };
  }, [font.family, font.size, font.wtFamily]);

  // A row that turns out to be elevated (or stops being) switches the running socket's route.
  useEffect(() => {
    socketRef.current?.setTrusted(elevated ? trustedSink(tabId) : null);
  }, [elevated, tabId, endpoint, fontReady]);

  // A paused tab's keys are left out. Told as the pause begins, for what already waits, and as it ends, since the connection can have
  // dropped in between: what is typed next would go on from keys that were not sent.
  useEffect(() => {
    if (!paused) return;
    const leaveOut = () => socketRef.current?.leaveOut();
    leaveOut();
    return leaveOut;
  }, [paused]);

  // A changed setting or override restyles the running terminal; no restart.
  useEffect(() => {
    restyleRef.current?.();
  }, [theme]);

  const blockedNow = useEffectEvent(() => focusBlocked);

  // Declared after the effect above so a new terminal exists by the time this runs. The terminal is made only once its font has
  // loaded, after the first render, so `fontReady` runs this again then: without it a new session's terminal never took focus.
  const lastRunRef = useRef<FocusRun | null>(null);
  useEffect(() => {
    const before = lastRunRef.current;
    const run = { visible, asks: [autoFocus, endpoint, tabId, focusToken, fontReady] };
    lastRunRef.current = run;
    if (!visible) return;
    // Shown again after being hidden: the window may have changed size meanwhile, and a hidden host measures as zero.
    // Shown in the middle of a layout motion, the host measures a size on its way somewhere: the hold's release fits instead.
    if (!hold.held()) {
      fitIfShown();
      // The fit sent the size if it changed the grid; a grid that already matched is sent here, once.
      sendFirstSize();
    }
    if (focusOnShow(before, run, shellTerminalFocused(document)) && focusOnChange({ selected: autoFocus, blocked: blockedNow() })) termRef.current?.focus();
  }, [autoFocus, visible, endpoint, tabId, focusToken, fontReady]);

  // A block that lifts doesn't run the effect above: the overlay's cleanup has just put focus back on what opened it, and the
  // terminal takes it only when that left the keyboard on nothing.
  const wasBlocked = useRef(focusBlocked);
  useEffect(() => {
    const lifted = wasBlocked.current && !focusBlocked;
    wasBlocked.current = focusBlocked;
    if (!lifted || !visible) return;
    const active = document.activeElement;
    if (focusOnUnblock({ selected: autoFocus, onNothing: active === null || active === document.body })) termRef.current?.focus();
  }, [focusBlocked]);

  useEffect(() => {
    if (!promptJump || promptJump.token === lastJump.current) return;
    lastJump.current = promptJump.token;
    const term = termRef.current;
    if (!term) return;
    const live = promptsRef.current.filter((p) => p.marker.line >= 0);
    const buffer = term.buffer.active;
    const from = jumpFrom(landedRef.current, buffer.baseY, buffer.viewportY);
    const target = promptTarget(
      live.map((p) => p.marker.line),
      from,
      promptJump.by,
    );
    if (target === null) return jumpRef.current?.(null);
    landedRef.current = target;
    term.scrollToLine(target);
    const index = live.findIndex((p) => p.marker.line === target);
    jumpRef.current?.({ index: index + 1, total: live.length, exit: live[index]?.exit ?? null });
  }, [promptJump]);

  return (
    <>
      <div ref={host} className="terminal-host" data-drop-tab={tabId} />
      {placeholder && !gotOutput && (
        <p className="terminal-placeholder">{placeholder}</p>
      )}
      {perfOpen && <PerfOverlay meter={meter} renderer={renderer} endpoint={endpoint} tabId={tabId} visible={visible} />}
    </>
  );
}

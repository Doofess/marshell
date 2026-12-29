import type { IMarker, Terminal } from "@xterm/xterm";

/** One OSC 133 shell-integration mark: A prompt start, B command start, C command executed, D command finished. */
export type Osc133 = { kind: "A" | "B" | "C" | "D"; exit: number | null };

/** Reads the text after "133;" ("A", "D;1", "D;0;aid=2"). Null for a mark we don't know. Only D carries an exit code. */
export function parseOsc133(data: string): Osc133 | null {
  const [kind, code] = data.split(";");
  if (kind !== "A" && kind !== "B" && kind !== "C" && kind !== "D") return null;
  const exit = kind === "D" && code !== undefined && /^-?\d+$/.test(code) ? Number(code) : null;
  return { kind, exit };
}

/** A shell prompt the output marked (OSC 133;A), and the exit code of the command typed at it once it finished. */
export type Prompt = { marker: IMarker; exit: number | null };

/** The part of xterm's Terminal the prompt tracker uses. */
export type PromptTerm = Pick<Terminal, "parser" | "registerMarker" | "registerDecoration" | "buffer">;

export type PromptTracker = {
  prompts: Prompt[];
  /** The replay is over: the prompts it set aside are back, each at its line. */
  replayed: () => void;
  reset: () => void;
  dispose: () => void;
};

/**
 * How many lines above the cursor a prompt is out of reach: more than any screen has rows, so no resize brings it back onto the
 * screen, where a program could clear or move it.
 */
const OUT_OF_REACH = 500;
/** So many new prompts before the oldest are looked at again. */
const BATCH = 64;

/**
 * Remembers each prompt's line from the OSC 133 marks, and marks a finished command's exit code beside its prompt.
 *
 * xterm tells every marker about every row it drops from a full history, and about every line a resize joins or cuts. The 8 MB
 * the core saves drop some 230,000 rows, which took 3 s with 1,800 prompts (#745). So while `replaying`, only the last prompts
 * have a marker. The ones above are set aside as the number of lines down to the next prompt, wrapped rows not counted, which
 * neither changes: rows go from the top, and a resize only moves the wraps.
 */
export function trackPrompts(term: PromptTerm, replaying: () => boolean = () => false): PromptTracker {
  const prompts: Prompt[] = [];
  let current: Prompt | null = null;
  let ran = false;
  /** Top to bottom, each with the lines down to the next one; the last one's next is `below`, which still has its marker. */
  let aside: { prompt: Prompt; lines: number }[] = [];
  let below: Prompt | null = null;
  let lookAt = BATCH;

  const wrapped = (row: number) => term.buffer.normal.getLine(row)?.isWrapped === true;

  const follow = (prompt: Prompt) => {
    // A marker trimmed off the top of the scrollback is gone; so is its prompt.
    prompt.marker.onDispose(() => {
      const i = prompts.indexOf(prompt);
      if (i >= 0) prompts.splice(i, 1);
    });
  };
  const showExit = ({ marker }: Prompt, code: number) => {
    const decoration = term.registerDecoration({ marker, x: 0, width: 1 });
    decoration?.onRender((el) => {
      // Add to xterm's own classes: its xterm-decoration class is what places the element at the prompt.
      el.classList.add("prompt-mark");
      el.classList.toggle("prompt-mark--failed", code !== 0);
      el.setAttribute("role", "img");
      el.setAttribute("aria-label", `Exit code ${code}`);
      el.title = `Exit code ${code}`;
    });
  };

  const setAside = () => {
    const buffer = term.buffer.normal;
    if (term.buffer.active.type !== "normal") return;
    lookAt = prompts.length + BATCH;
    // The one below was dropped from the top, so everything above it was too.
    if (below?.marker.isDisposed) aside = [];
    const byLine = prompts.filter((p) => p.marker.line >= 0).sort((a, b) => a.marker.line - b.marker.line);
    let reach = buffer.baseY + buffer.cursorY;
    for (let lines = 0; reach >= 0 && lines < OUT_OF_REACH; reach--) if (!wrapped(reach)) lines++;
    // The next one down keeps its marker, and so does the command that runs: its exit code is still to come.
    let last = byLine.length - 1;
    while (last >= 0 && byLine[last]!.marker.line > reach) last--;
    const running = current ? byLine.indexOf(current) : -1;
    if (running >= 0) last = Math.min(last, running);
    // Nor one in the middle of a wrapped line, whose marker goes when a wider size joins its row to the one above.
    while (last > 0 && wrapped(byLine[last]!.marker.line)) last--;
    if (last < 1 || (aside.length > 0 && byLine[0] !== below)) return;
    const going = byLine.slice(0, last);
    going.forEach((prompt, i) => {
      let lines = 0;
      for (let row = byLine[i + 1]!.marker.line; row > prompt.marker.line; row--) if (!wrapped(row)) lines++;
      aside.push({ prompt, lines });
    });
    below = byLine[last]!;
    for (const { marker } of going) marker.dispose();
    lookAt = prompts.length + BATCH;
  };

  const putBack = () => {
    // Markers go to the buffer that is shown: with a full-screen program on it, this waits until the program is left.
    if (aside.length === 0 || term.buffer.active.type !== "normal") return;
    const back: Prompt[] = [];
    const { baseY, cursorY } = term.buffer.normal;
    let row = below && !below.marker.isDisposed ? below.marker.line : -1;
    for (const { prompt, lines } of aside.reverse()) {
      for (let left = lines; left > 0 && row >= 0; row--) if (!wrapped(row)) left--;
      while (row > 0 && wrapped(row)) row--;
      // Its line was dropped from the top, at least its first row.
      if (row < 0 || wrapped(row)) break;
      const marker = term.registerMarker(row - baseY - cursorY);
      if (!marker) break;
      prompt.marker = marker;
      follow(prompt);
      if (prompt.exit !== null) showExit(prompt, prompt.exit);
      back.push(prompt);
    }
    prompts.unshift(...back.reverse());
    aside = [];
    below = null;
    lookAt = BATCH;
  };

  const osc = term.parser.registerOscHandler(133, (data) => {
    const mark = parseOsc133(data);
    if (mark?.kind === "A") {
      const marker = term.registerMarker(0);
      // A user prompt with its own shell integration (oh-my-posh, WezTerm) sends a second A on the same line: one prompt.
      if (marker && current && current.marker.line === marker.line) marker.dispose();
      else if (marker) {
        const prompt: Prompt = { marker, exit: null };
        prompts.push(prompt);
        follow(prompt);
        current = prompt;
        if (prompts.length >= lookAt && replaying()) setAside();
      }
      ran = false;
    } else if (mark?.kind === "C") {
      ran = true;
    } else if (mark?.kind === "D" && mark.exit !== null && ran && current) {
      current.exit = mark.exit;
      showExit(current, mark.exit);
      ran = false;
    }
    // Other handlers still see the sequence.
    return false;
  });
  const reset = () => {
    prompts.length = 0;
    current = null;
    ran = false;
    aside = [];
    below = null;
    lookAt = BATCH;
  };
  // A full reset in the output (ESC c, as `reset` sends) empties the terminal. xterm begins new buffers for it and leaves the old
  // ones' markers as they are, so without this they would be set aside, and put back, by lines that are gone.
  const ris = term.parser.registerEscHandler({ final: "c" }, () => {
    reset();
    // xterm's own handler does the resetting.
    return false;
  });
  let shown: { dispose(): void } | null = null;
  return {
    prompts,
    replayed: () => {
      shown ??= term.buffer.onBufferChange(() => !replaying() && putBack());
      putBack();
    },
    reset,
    dispose: () => {
      osc.dispose();
      ris.dispose();
      shown?.dispose();
    },
  };
}

/** The buffer line to scroll to, or null when there is no prompt in that direction. */
export function promptTarget(promptLines: number[], viewportTop: number, by: -1 | 1): number | null {
  if (by === -1) {
    const above = promptLines.filter((line) => line < viewportTop);
    return above.length === 0 ? null : Math.max(...above);
  }
  const below = promptLines.filter((line) => line > viewportTop);
  return below.length === 0 ? null : Math.min(...below);
}

/** Where a jump counts from. A prompt on the last screen cannot scroll to the top, so the view stops short of it
    (at baseY): while the view is still there, count from the prompt itself, or "next" would land on it again. */
export function jumpFrom(landed: number | null, baseY: number, viewportY: number): number {
  return landed !== null && Math.min(landed, baseY) === viewportY ? landed : viewportY;
}

/** What a prompt jump announces. A zero exit is not news, so only a failing one is said. */
export function jumpWords(by: -1 | 1, result: { index: number; total: number; exit: number | null } | null): string {
  if (!result) return by < 0 ? "No earlier prompt" : "No later prompt";
  return `Prompt ${result.index} of ${result.total}${result.exit !== null && result.exit !== 0 ? `, exit ${result.exit}` : ""}`;
}

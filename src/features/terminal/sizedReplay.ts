/**
 * Draws the core's saved output at the sizes it was written for (#745).
 *
 * A terminal made anew (the Sidebar Shell opened again, or opened as a tab) gets the saved output from the start. ConPTY places
 * text by row and column for the size the terminal had then, so output of a small terminal lands on older lines in a larger one.
 * The core therefore tells each size at its place in the stream, and this terminal takes them as the one that lived through it did.
 * They stay in here: the core and the program hear nothing of them, no fit comes between them, and once the replay is over the
 * terminal takes its own size again.
 *
 * xterm parses later than `write` returns. An empty write's callback runs after everything written before it and before anything
 * written after it, so each size waits in xterm's own queue; sizedReplay.test.ts checks that with the installed xterm.
 */
import type { Resize } from "../../generated/Resize";
import type { ReplayGate } from "./replayGate";
import { topAnchoredResize } from "./topAnchor";

/**
 * The most rows a replay may keep: 25 times the window's scrollback, so a line cut to 20 columns joins again up to 500 wide.
 * Measured with a full 8 MB of output, 250,000 rows of 20 columns take 130 MB until the replay is over.
 */
const MOST_ROWS = 250_000;
/**
 * The most cells one resize may make. xterm gives every row the new width before it joins the wrapped ones, 12 bytes a cell, so
 * widening 140,000 rows of 36 columns to 500 at once took 840 MB; in doublings it took 220 MB. A 183-column tab stays below this.
 */
const MOST_CELLS = 20_000_000;

type SizedTerm = {
  readonly cols: number;
  readonly rows: number;
  readonly options: { scrollback?: number };
  readonly buffer: { readonly normal: { readonly length: number } };
  write(data: string, done: () => void): void;
  resize(cols: number, rows: number): void;
};

export class SizedReplay {
  /** The terminal has a size of the core's, not its own. */
  private told = false;
  private gone = false;
  /**
   * The size and the scrollback the terminal had before the replay's first size. xterm counts its history in rows, and a line
   * takes several at a narrower width, so the scrollback grows by as much meanwhile: a terminal made anew keeps what it would
   * have kept at its own width.
   */
  private before: (Resize & { scrollback: number }) | null = null;
  /** Where live output starts, and the size it starts with. */
  private liveAt: { seq: number; size: Resize } | null = null;

  constructor(
    private readonly term: SizedTerm,
    private readonly gate: ReplayGate,
    /** The terminal's own size, or null when it was never shown and has none. */
    private readonly own: () => Resize | null,
    /** The replay is over and the terminal has its own size: it may be fitted again. Runs before any live output is parsed. */
    private readonly settle: () => void,
  ) {}

  /** While true the grid belongs to the replay: nothing fits it, and its size goes nowhere. */
  get active(): boolean {
    return this.told || this.gate.replaying;
  }

  /** Output before `seq` was written before this terminal attached; what comes from there on starts out at `size`. */
  live(seq: number, size: Resize): void {
    this.gate.live(seq);
    this.liveAt = { seq, size };
  }

  /** The output from here on was written for `size`. */
  size(size: Resize): void {
    this.term.write("", () => {
      if (this.gone) return;
      this.told = true;
      const { cols, rows, options } = this.term;
      this.before ??= { cols, rows, scrollback: options.scrollback ?? 0 };
      const { before } = this;
      const needed = Math.min((before.scrollback + before.rows) * Math.ceil(before.cols / size.cols), MOST_ROWS);
      // Raised before the rows multiply, lowered after they joined.
      if (needed > (options.scrollback ?? 0)) options.scrollback = needed;
      this.resize(size);
      options.scrollback = needed;
    });
  }

  private resize(next: Resize): void {
    const { term } = this;
    // Only for a history that would need it: with the cursor inside a wrapped line, steps can leave that line cut otherwise.
    const steps = this.before !== null && term.buffer.normal.length * next.cols > MOST_CELLS;
    for (let cols = term.cols * 2; steps && cols < next.cols; cols *= 2) topAnchoredResize(term, { cols, rows: next.rows });
    topAnchoredResize(term, next);
  }

  private restoreScrollback(): void {
    if (this.before) this.term.options.scrollback = this.before.scrollback;
    this.before = null;
  }

  /** The terminal has parsed all output before this byte offset. */
  parsed(upTo: number): void {
    const was = this.active;
    this.gate.parsed(upTo);
    // A terminal with no size of its own goes on at the program's: past `seq` that is the size a reset came with.
    if (was && !this.gate.replaying) this.end(upTo === this.liveAt?.seq ? this.liveAt.size : null);
  }

  /** No more output comes (the core ended or failed): what is here is parsed, then the replay is over. */
  stop(): void {
    this.term.write("", () => {
      const was = this.active;
      this.gate.live(0);
      if (was) this.end(null);
    });
  }

  private end(program: Resize | null): void {
    if (this.gone) return;
    const next = this.own() ?? program;
    if (this.told && next) this.resize(next);
    this.restoreScrollback();
    this.told = false;
    this.settle();
  }

  /** The terminal is going away; xterm may still run the callbacks that wait. */
  dispose(): void {
    this.gone = true;
    this.restoreScrollback();
  }
}

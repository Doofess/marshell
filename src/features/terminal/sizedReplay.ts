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

/** So much of the latest output keeps every line that a terminal of its own width would, whatever that takes. */
const KEEPS_ALL = 1024 * 1024;
/**
 * The most rows a replay may keep: more than `KEEPS_ALL` fills together with the terminal's own ten thousand, down to ten columns.
 * It bounds the widening at the end, the one long step: measured to 300 columns, 60,000 rows of 36 take 0.29 s and 120,000 rows
 * of 20 take 0.32 s.
 */
const MOST_ROWS = 120_000;
/**
 * A changed width costs xterm about 0.2 ms for each thousand rows of history. A panel that was dragged often left hundreds of
 * widths in the saved output, which took 10 s with 60,000 rows. So once a replay's widths have gone through `MOST_WORK` rows in
 * all (0.3 s), each further one cuts the history to `AFTER_WORK` rows, until the output that `KEEPS_ALL` covers. As many as the
 * terminal's own scrollback, though 2,000 would take half the time: a longer wait passes, a dropped line never comes back.
 */
const MOST_WORK = 1_500_000;
const AFTER_WORK = 10_000;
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

const same = (a: Resize, b: Resize) => a.cols === b.cols && a.rows === b.rows;

export class SizedReplay {
  /** The terminal has a size of the core's, not its own. */
  private told = false;
  private gone = false;
  private covered = false;
  /**
   * The size and the scrollback the terminal had before the replay's first size. xterm counts its history in rows, and a line
   * takes several at a narrower width, so the scrollback grows by as much meanwhile: a terminal made anew keeps what it would
   * have kept at its own width.
   */
  private before: (Resize & { scrollback: number }) | null = null;
  /** The rows this replay's widths have gone through so far. */
  private work = 0;
  /** Where live output starts, and the sizes between it and the output before it. */
  private liveAt: { seq: number; sizes: Resize[] } | null = null;

  constructor(
    private readonly term: SizedTerm,
    private readonly gate: ReplayGate,
    /** The terminal's own size, or null when it was never shown and has none. */
    private readonly own: () => Resize | null,
    /** The replay is over and the terminal has its own size: it may be fitted again. Runs before any live output is parsed. */
    private readonly settle: () => void,
    /**
     * True before the terminal is drawn at a size that isn't its own, which would show old output scroll by in a corner; false
     * once it is whole again, after `settle`, or when the rest doesn't come for now. Each only when it changes.
     */
    private readonly cover: (covered: boolean) => void = () => {},
  ) {}

  private setCovered(covered: boolean): void {
    if (this.covered === covered) return;
    this.covered = covered;
    this.cover(covered);
  }

  /** While true the grid belongs to the replay: nothing fits it, and its size goes nowhere. */
  get active(): boolean {
    return this.told || this.gate.replaying;
  }

  /**
   * Output before `seq` was written before this terminal attached. `sizes` came after that output, as in `size`. They are told here,
   * ahead of the output, and not in a message of their own at its end: whoever waits for one stays covered when it never comes.
   */
  live(seq: number, ...sizes: Resize[]): void {
    this.gate.live(seq);
    this.liveAt = { seq, sizes };
  }

  /**
   * The output from here on was written for the last of `sizes`. One before it is a size with fewer rows that the terminal had just
   * before, without any output (#751). It leaves the prompt higher up, so this terminal takes it as well, in the same step.
   */
  size(...sizes: Resize[]): void {
    this.term.write("", () => {
      if (this.gone) return;
      this.told = true;
      const { cols, rows, options } = this.term;
      this.before ??= { cols, rows, scrollback: options.scrollback ?? 0 };
      const own = this.own() ?? { cols, rows };
      const shown = !this.covered;
      if (sizes.some((size) => !same(size, own))) this.setCovered(true);
      for (const size of sizes) {
        const { cols: was } = this.term;
        this.resize(size);
        if (size.cols !== was) this.limitWork();
      }
      // At its own size again before anything is painted, so it needn't stay covered.
      if (shown && same(this.term, own)) this.setCovered(false);
    });
  }

  /** Called right after a resize, the only place where the scrollback may change (`resize`). */
  private limitWork(): void {
    const { options, buffer } = this.term;
    this.work += buffer.normal.length;
    if (this.work <= MOST_WORK || this.gate.left <= KEEPS_ALL || buffer.normal.length <= AFTER_WORK) return;
    // Lowered to drop the rows, and raised again at once: what comes next has the whole scrollback to fill.
    const { scrollback = 0 } = options;
    this.keep(Math.min(scrollback, AFTER_WORK));
    this.keep(scrollback);
  }

  /** The scrollback that keeps, at `cols`, what the terminal's own keeps at its own width. */
  private scrollbackAt(cols: number): number {
    const { scrollback = 0 } = this.term.options;
    if (!this.before) return scrollback;
    const { before } = this;
    const ratio = Math.ceil(before.cols / cols);
    return ratio <= 1 ? before.scrollback : Math.min((before.scrollback + before.rows) * ratio, MOST_ROWS);
  }

  /**
   * Gives the terminal a size, and the scrollback that goes with its width.
   *
   * To xterm a changed scrollback is a resize to the size it has: it drops the program's scroll region, and a cursor waiting past
   * the last column goes back onto it. So it changes only where a real resize does the same: raised before a narrower one, while
   * the rows can still multiply, and lowered after a wider one, when they have joined. A size that stays changes nothing.
   */
  private resize(next: Resize): void {
    const { term } = this;
    if (same(next, term)) return;
    const scrollback = this.scrollbackAt(next.cols);
    try {
      if (next.cols < term.cols) this.keep(scrollback);
      // Only for a history that would need it: with the cursor inside a wrapped line, steps can leave that line cut otherwise.
      const steps = term.buffer.normal.length * next.cols > MOST_CELLS;
      for (let cols = term.cols * 2; steps && cols < next.cols; cols *= 2) topAnchoredResize(term, { cols, rows: next.rows });
      topAnchoredResize(term, next);
      this.keep(scrollback);
    } catch (e) {
      // This runs in xterm's write queue, which stops for good when a callback throws: the terminal would stay covered and still.
      console.error("StackADE: xterm failed to take a size of the saved output; the replay goes on.", e);
    }
  }

  /** Only next to a real resize, as `resize` says. */
  private keep(scrollback: number): void {
    // xterm answers every change of the option, so one that changes nothing isn't made.
    if (this.term.options.scrollback !== scrollback) this.term.options.scrollback = scrollback;
  }

  private restoreScrollback(): void {
    if (this.before) this.keep(this.before.scrollback);
    this.before = null;
  }

  /**
   * The terminal was just resized to its own size, outside a replay. One that was never shown kept the replay's scrollback until
   * now, or its lines would have been cut at the program's width, before the wider one joined their rows.
   */
  fitted(): void {
    this.restoreScrollback();
  }

  /** The terminal has parsed all output before this byte offset. */
  parsed(upTo: number): void {
    const was = this.active;
    this.gate.parsed(upTo);
    // Past `seq` it is a reset, whose screen has the program's size already.
    if (was && !this.gate.replaying) this.end(upTo === this.liveAt?.seq ? this.liveAt.sizes : []);
  }

  /** No more output comes (the core ended or failed): what is here is parsed, then the replay is over. */
  stop(): void {
    this.term.write("", () => {
      const was = this.active;
      this.gate.live(0);
      if (was) this.end([]);
    });
  }

  /** The connection was lost, and nobody knows for how long: what came before it is parsed, then shown as it is. */
  dropped(): void {
    this.term.write("", () => this.setCovered(false));
  }

  /** `after`: the sizes the program got after the last output. A terminal with no size of its own goes on at the last of them. */
  private end(after: Resize[]): void {
    if (this.gone) return;
    const own = this.own();
    // Shown for the first time while the replay ran: its own width is the one to go by, not the one xterm made it with.
    if (own && this.before) this.before.cols = own.cols;
    // The program's even when the terminal has its own: from 30 rows to 9 and then to 30 of its own isn't 30 all along (#751).
    const next = this.told ? [...after, ...(own ? [own] : [])] : [];
    // Never painted, since it is shown again below; but the window draws it then, as after every other change of size.
    if (next.some((size) => !same(size, this.term))) this.setCovered(true);
    for (const size of next) this.resize(size);
    this.work = 0;
    // Still raised when no resize to the terminal's own width took it back: the first fit that makes one does (`fitted`).
    if (this.term.options.scrollback === this.before?.scrollback) this.before = null;
    this.told = false;
    try {
      this.settle();
    } catch (e) {
      // In xterm's write queue as well, as in `resize`: thrown on, no output would come after it.
      console.error("StackADE: the terminal failed to settle after its saved output; it is shown as it is.", e);
    }
    this.setCovered(false);
  }

  /** The terminal is going away; xterm may still run the callbacks that wait. Its place in the window may get another one. */
  dispose(): void {
    this.gone = true;
    this.restoreScrollback();
    this.setCovered(false);
  }
}

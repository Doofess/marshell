/**
 * Draws the core's saved output at the sizes it was written for (#745).
 *
 * A terminal made anew (the Sidebar Shell opened again, or opened as a tab) gets the saved output from the start. ConPTY places
 * text by row and column for the size the terminal had then, so output of a small terminal lands on older lines in a larger one.
 * The core therefore tells each size at its place in the stream, and this terminal takes them as the one that lived through it did.
 * They stay in here: the core and the program hear nothing of them, no fit comes between them, and once the replay is over the
 * terminal takes its own size (`settle`).
 *
 * xterm parses later than `write` returns. An empty write's callback runs after everything written before it and before anything
 * written after it, so each size waits in xterm's own queue; sizedReplay.test.ts checks that with the installed xterm.
 */
import type { Resize } from "../../generated/Resize";
import type { ReplayGate } from "./replayGate";
import { topAnchoredResize } from "./topAnchor";

type SizedTerm = { write(data: string, done: () => void): void; resize(cols: number, rows: number): void };

export class SizedReplay {
  /** The terminal has a size of the core's, not its own. */
  private told = false;
  private gone = false;

  constructor(
    private readonly term: SizedTerm,
    private readonly gate: ReplayGate,
    /** The replay is over: give the terminal its own size. Runs before any live output is parsed. */
    private readonly settle: () => void,
  ) {}

  /** While true the grid belongs to the replay: nothing fits it, and its size goes nowhere. */
  get active(): boolean {
    return this.told || this.gate.replaying;
  }

  /** The output from here on was written for `size`. */
  size(size: Resize): void {
    this.term.write("", () => {
      if (this.gone) return;
      this.told = true;
      topAnchoredResize(this.term, size);
    });
  }

  /** The terminal has parsed all output before this byte offset. */
  parsed(upTo: number): void {
    const was = this.active;
    this.gate.parsed(upTo);
    if (was && !this.gate.replaying) this.end();
  }

  /** No more output comes (the core ended or failed): what is here is parsed, then the replay is over. */
  stop(): void {
    this.term.write("", () => {
      const was = this.active;
      this.gate.live(0);
      if (was) this.end();
    });
  }

  private end(): void {
    this.told = false;
    if (!this.gone) this.settle();
  }

  /** The terminal is going away; xterm may still run the callbacks that wait. */
  dispose(): void {
    this.gone = true;
  }
}

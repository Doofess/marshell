import { TOKEN_SUBPROTOCOL_PREFIX, WS_SUBPROTOCOL } from "../../generated/constants";
import type { Endpoint } from "../../generated/Endpoint";
import type { Resize } from "../../generated/Resize";
import type { TrustedSink } from "./elevated";
import { beingFilled, onFill } from "./fills";
import { decodeServerFrame, encodeAck, encodeBinaryString, encodeInput, encodeResize, encodeResume } from "./frames";

export interface PtyHandlers {
  onOutput(seq: number, bytes: Uint8Array): void;
  onReset(seq: number, screen: Uint8Array): void;
  /**
   * Output before `seq` was written before this renderer attached; sent after every resume. `sizes` came after that output, one or
   * two as in `onReplaySizes`, and live output starts at the last.
   */
  onLive(seq: number, sizes: Resize[]): void;
  /**
   * The replayed output, or the reset, that follows was written for the last of these sizes (#745). One before it is a shorter size
   * the terminal had just before, without any output (#751). The core has them already: they are never sent back.
   */
  onReplaySizes(sizes: Resize[]): void;
  onExit(code: number): void;
  /** The connection was lost, or a new try failed; it is tried again, for as long as it takes. */
  onDropped?(): void;
  /**
   * The tab runs a later process than the one this terminal is for: a Restart or Resume while the connection was down. The connection is
   * closed for good and nothing entered here went to that process, so the terminal has to be made anew for `generation`.
   */
  onOtherProcess?(generation: number): void;
  /** The window's own path for an administrator session refused a keystroke or a size; `message` is the core's sentence. */
  onInputError?(message: string): void;
}

/**
 * What the person entered, as `enter` takes it: "kept" waits for the connection; "leftOut", a paste of several lines, doesn't, and takes
 * all that waits with it; "mouse" does the same, but is no part of a line, so the tab's next terminal doesn't go by it (`leftOut`).
 */
export type Entered = "kept" | "leftOut" | "mouse";

const ACK_EVERY_BYTES = 64 * 1024;
const ACK_DELAY_MS = 16;
/** What the person entered during a drop is kept when the connection is back this soon (#754). */
const BACK_WITHIN_MS = 2000;
/** By the wall clock, since a sleeping PC or a throttled window makes every timer late; a clock that went back counts as long ago too. */
const longAgo = (time: number): boolean => Math.abs(Date.now() - time) > BACK_WITHIN_MS;
/**
 * The tabs where something typed or pasted was left out since a terminal of theirs was last connected, and when the last of it came.
 * Guard: kept past the terminal, since the tab's next one (made anew for another process, or handed over) would else take the rest of a
 * line for a line of its own (#754). Only for a line typed across that change: `longAgo`, the next terminal keeps early keys as any does.
 */
const leftOut = new Map<string, number>();

/** One terminal's connection to the core. Reconnects with backoff and resumes where the renderer left off. */
export class PtySocket {
  private ws: WebSocket | null = null;
  private processedUpTo = 0;
  // The renderer's size, replayed on every open: resizes while CONNECTING would otherwise be dropped.
  private lastSize: Resize | null = null;
  private lastAckSent = 0;
  private ackTimer: ReturnType<typeof setTimeout> | null = null;
  private retryTimer: ReturnType<typeof setTimeout> | null = null;
  private retries = 0;
  private done = false;
  /**
   * What the person entered while the terminal isn't connected, in order. Null once anything was left out (`leaveOut`), and then nothing
   * more is kept until it is connected. Guard: never logged or stored, it may be a password.
   */
  private waiting: string[] | null = [];
  /** When the person last typed or pasted something since the terminal was last connected, kept or not. */
  private enteredAt: number | null = null;
  /** This connection has said which process it reached, and it is this terminal's. */
  private reached = false;
  /** When the connection was lost, until a new one has said which process it reached. None before the first one. */
  private droppedAt: number | null = null;
  private readonly stopFills: () => void;

  constructor(
    private readonly endpoint: Endpoint,
    private readonly tabId: string,
    private readonly handlers: PtyHandlers,
    private trusted: TrustedSink | null = null,
    /** The number of the process this terminal is for (`SessionInfo.generation`). Null where nobody knows it yet: then the first it reaches. */
    private process: number | null = null,
  ) {
    // Guard: that text goes straight to the terminal, ahead of what waits here, and a kept Enter would send it (ADR 0009).
    this.stopFills = onFill((filled) => filled === tabId && this.leaveOut());
    const left = leftOut.get(tabId);
    if (left !== undefined && !longAgo(left)) this.waiting = null;
    else leftOut.delete(tabId);
    this.leaveOutFilled();
    this.connect();
  }

  /** Connected: what is entered goes straight to the process this terminal is for. */
  private get connected(): boolean {
    return this.reached && !this.done && this.ws?.readyState === WebSocket.OPEN;
  }

  private connect(): void {
    if (this.done) return;
    const url = `ws://127.0.0.1:${this.endpoint.port}/v1/pty/${encodeURIComponent(this.tabId)}`;
    const ws = new WebSocket(url, [WS_SUBPROTOCOL, TOKEN_SUBPROTOCOL_PREFIX + this.endpoint.token]);
    ws.binaryType = "arraybuffer";
    ws.onopen = () => {
      this.leaveOutLate();
      this.retries = 0;
      ws.send(encodeResume(this.processedUpTo));
      // An administrator session's size goes through the window's own path, never this socket.
      if (this.lastSize && !this.trusted) ws.send(encodeResize(this.lastSize));
    };
    ws.onmessage = (ev) => {
      if (!(ev.data instanceof ArrayBuffer)) return;
      const frame = decodeServerFrame(ev.data);
      if (!frame) return;
      if (frame.kind === "output") this.handlers.onOutput(frame.seq, frame.bytes);
      else if (frame.kind === "reset") this.handlers.onReset(frame.seq, frame.screen);
      else if (frame.kind === "live") {
        // A core from before PROCESS (#771) names none: what waited has no sure way, and what comes next goes as it always did.
        if (!this.reached) this.reach(null, false);
        this.handlers.onLive(frame.seq, frame.sizes);
      } else if (frame.kind === "size") this.handlers.onReplaySizes(frame.sizes);
      else if (frame.kind === "process") {
        if (this.process !== null && frame.generation !== this.process) this.another(ws, frame.generation);
        else this.reach(frame.generation, frame.ended);
      } else {
        this.end();
        this.handlers.onExit(frame.code);
      }
    };
    ws.onclose = () => {
      this.ws = null;
      const dropped = this.reached;
      this.reached = false;
      if (this.done) return;
      // Tries that fail after a drop are part of it, one that opened and named no process too: its time stands.
      if (dropped) this.droppedAt = Date.now();
      this.leaveOutLate();
      this.leaveOutFilled();
      this.handlers.onDropped?.();
      const delay = Math.min(2000, 100 * 2 ** this.retries++);
      this.retryTimer = setTimeout(() => {
        this.retryTimer = null;
        this.connect();
      }, delay);
    };
    this.ws = ws;
  }

  private send(frame: Uint8Array<ArrayBuffer>): void {
    if (this.ws?.readyState === WebSocket.OPEN) this.ws.send(frame);
  }

  /**
   * Routes input and size through the window's own path (an administrator session, which the core takes nothing from over this
   * socket), or back to the socket with null. The size already known is sent through the new path at once.
   */
  setTrusted(sink: TrustedSink | null): void {
    const changed = (sink !== null) !== (this.trusted !== null);
    this.trusted = sink;
    // Guard: entered before anyone knew that the shell runs as administrator, so it goes to it by neither path (#754).
    if (sink) this.leaveOut();
    if (changed && sink && this.lastSize) this.viaWindow(sink.resize(this.lastSize.cols, this.lastSize.rows));
  }

  private viaWindow(sent: Promise<void>): void {
    sent.then(
      () => {},
      (e: unknown) => this.handlers.onInputError?.(e instanceof Error ? e.message : String(e)),
    );
  }

  /** Guard: an old Enter must not run something nobody is looking at (the owner, 2026-12-30). */
  private leaveOutLate(): void {
    if (this.droppedAt !== null && longAgo(this.droppedAt)) this.leaveOut();
  }

  private leaveOutFilled(): void {
    if (beingFilled(this.tabId)) this.leaveOut();
  }

  /**
   * The connection reached another process than this terminal's. Guard: the tab keeps its id over a Restart, so only the number tells the
   * two apart, and nothing entered while the old shell's screen can still be showing may go to the new one (#754).
   */
  private another(ws: WebSocket, generation: number): void {
    // The core counts up. An earlier one is still there for a moment while a Restart ends it: the next try finds this terminal's own.
    const later = generation > this.process!;
    if (later) this.end();
    ws.close();
    if (later) this.handlers.onOtherProcess?.(generation);
  }

  /** The connection reached this terminal's process, `generation` (null: the core can't name it): what waits goes to it, or nowhere. */
  private reach(generation: number | null, ended: boolean): void {
    // Again here: the PC can sleep between the opening and this.
    this.leaveOutLate();
    // Guard: an ended process gets none of what waits, and a terminal made without a number can't know that this is the shell it was typed for.
    const same = generation !== null && generation === this.process && !ended;
    // Fixed from here on: this terminal is for the first process it reached.
    this.process ??= generation;
    const waited = this.waiting ?? [];
    this.waiting = [];
    this.enteredAt = null;
    leftOut.delete(this.tabId);
    this.reached = true;
    this.droppedAt = null;
    // One frame each, as it was entered: the core reads a key by its frame (`typed`, crates/core/src/server/reports.rs).
    if (same) for (const data of waited) this.send(encodeInput(data));
  }

  /**
   * What the terminal says by itself, such as an answer to a program's question. While it isn't connected that is dropped, and what
   * waits stays: it comes all the time.
   */
  sendInput(data: string): void {
    if (this.trusted) this.viaWindow(this.trusted.input(data));
    else if (this.connected) this.send(encodeInput(data));
  }

  /** What the person entered. While the terminal isn't connected it waits, or is left out, as `kind` says. */
  enter(data: string, kind: Entered = "kept"): void {
    // An administrator tab's input goes by its own path, connection or none, so none of it ever waits here.
    if (this.trusted || this.connected) return this.sendInput(data);
    // Guard: the mouse begins no line, and xterm goes on reporting it after a program was killed with its tracking on.
    if (kind !== "mouse") this.enteredAt = Date.now();
    if (kind === "kept" && this.waiting) this.waiting.push(data);
    else this.leaveOut();
  }

  /**
   * Something entered is left out. Guard: while the terminal isn't connected, all that waits goes too and nothing more is kept until it
   * is, since what is left of a line can be another line (#754). Connected, nothing waits and this does nothing.
   */
  leaveOut(): void {
    if (this.connected) return;
    this.waiting = null;
    if (this.enteredAt !== null) leftOut.set(this.tabId, this.enteredAt);
  }

  /** This terminal takes nothing more. */
  private end(): void {
    this.done = true;
    this.leaveOut();
  }

  /** An old-style mouse report. Raw bytes above 0x7f can't travel as the window's text, so an administrator session gets none. */
  sendBytes(binary: string): void {
    if (this.trusted) return;
    if (this.connected) return this.send(encodeBinaryString(binary));
    this.leaveOut();
  }

  resize(cols: number, rows: number): void {
    if (cols <= 0 || rows <= 0) return;
    this.lastSize = { cols, rows };
    if (this.trusted) this.viaWindow(this.trusted.resize(cols, rows));
    else this.send(encodeResize(this.lastSize));
  }

  /** The renderer has fully processed output before this byte offset. Acks are batched. */
  processed(upTo: number): void {
    if (this.done) return;
    this.processedUpTo = upTo;
    if (upTo - this.lastAckSent >= ACK_EVERY_BYTES) {
      this.flushAck();
    } else if (this.ackTimer === null) {
      this.ackTimer = setTimeout(() => this.flushAck(), ACK_DELAY_MS);
    }
  }

  private flushAck(): void {
    if (this.ackTimer !== null) clearTimeout(this.ackTimer);
    this.ackTimer = null;
    this.lastAckSent = this.processedUpTo;
    this.send(encodeAck(this.processedUpTo));
  }

  close(): void {
    this.end();
    this.stopFills();
    if (this.ackTimer !== null) clearTimeout(this.ackTimer);
    this.ackTimer = null;
    if (this.retryTimer !== null) clearTimeout(this.retryTimer);
    this.retryTimer = null;
    this.ws?.close();
  }
}

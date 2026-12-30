import { TOKEN_SUBPROTOCOL_PREFIX, WS_SUBPROTOCOL } from "../../generated/constants";
import type { Endpoint } from "../../generated/Endpoint";
import type { Resize } from "../../generated/Resize";
import type { TrustedSink } from "./elevated";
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
  /** The window's own path for an administrator session refused a keystroke or a size; `message` is the core's sentence. */
  onInputError?(message: string): void;
}

const ACK_EVERY_BYTES = 64 * 1024;
const ACK_DELAY_MS = 16;
/** What the person entered during a drop is kept when the connection is back this soon (#754). */
const BACK_WITHIN_MS = 2000;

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
  /** What the person entered while no connection could take it, in order. Guard: never logged or stored, it may be a password. */
  private waiting: string[] = [];
  /** This connection has said which process it reached. */
  private reached = false;
  /** When the connection was lost, until a new one has said which process it reached. None before the first one. */
  private droppedAt: number | null = null;

  constructor(
    private readonly endpoint: Endpoint,
    private readonly tabId: string,
    private readonly handlers: PtyHandlers,
    private trusted: TrustedSink | null = null,
    /** The number of the process this terminal is for (`SessionInfo.generation`). Null where nobody knows it yet: then the first it reaches. */
    private process: number | null = null,
  ) {
    this.connect();
  }

  private connect(): void {
    if (this.done) return;
    const url = `ws://127.0.0.1:${this.endpoint.port}/v1/pty/${encodeURIComponent(this.tabId)}`;
    const ws = new WebSocket(url, [WS_SUBPROTOCOL, TOKEN_SUBPROTOCOL_PREFIX + this.endpoint.token]);
    ws.binaryType = "arraybuffer";
    let opened = false;
    ws.onopen = () => {
      opened = true;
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
      else if (frame.kind === "process") this.reach(frame.generation, frame.ended);
      else {
        this.done = true;
        this.forget();
        this.handlers.onExit(frame.code);
      }
    };
    ws.onclose = () => {
      this.ws = null;
      this.reached = false;
      if (this.done) return;
      // Tries that fail after a drop are part of it, one that opened and named no process too: its time stands.
      if (opened) this.droppedAt ??= Date.now();
      this.leaveOutLate();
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
    if (sink) this.forget();
    if (changed && sink && this.lastSize) this.viaWindow(sink.resize(this.lastSize.cols, this.lastSize.rows));
  }

  private viaWindow(sent: Promise<void>): void {
    sent.then(
      () => {},
      (e: unknown) => this.handlers.onInputError?.(e instanceof Error ? e.message : String(e)),
    );
  }

  /**
   * Guard: an old Enter must not run something nobody is looking at (the owner, 2026-12-30). By the wall clock, since a sleeping PC
   * or a throttled window makes every timer late; a clock that went back counts as late too.
   */
  private leaveOutLate(): void {
    if (this.droppedAt !== null && Math.abs(Date.now() - this.droppedAt) > BACK_WITHIN_MS) this.waiting = [];
  }

  /** The connection reached the process `generation` (null: the core can't name it): what waits goes to it, or nowhere. */
  private reach(generation: number | null, ended: boolean): void {
    // Guard: the tab keeps its id over a Restart, so only the number tells the shell it was entered for from another one (#754).
    const same = generation !== null && generation === this.process && !ended;
    // Fixed from here on: a terminal that a later connection brings to another process is still the first one's.
    this.process ??= generation;
    const waited = this.waiting.splice(0);
    this.reached = true;
    this.droppedAt = null;
    // One frame each, as it was entered: the core reads a key by its frame (`typed`, crates/core/src/server/reports.rs).
    if (same) for (const data of waited) this.send(encodeInput(data));
  }

  /** What the terminal says by itself, such as an answer to a program's question. With no connection it is dropped. */
  sendInput(data: string): void {
    if (this.trusted) this.viaWindow(this.trusted.input(data));
    else this.send(encodeInput(data));
  }

  /** What the person entered: a key, a paste, an input method's text. With no connection it waits for one. */
  enter(data: string): void {
    // An administrator tab's input goes by its own path, connection or none, so none of it ever waits here.
    if (this.trusted) this.sendInput(data);
    else if (this.done) return;
    else if (this.reached && this.ws?.readyState === WebSocket.OPEN) this.sendInput(data);
    else this.waiting.push(data);
  }

  /** Throws away what waits: the tab was paused, so its person was told that typing sends nothing. */
  forget(): void {
    this.waiting = [];
  }

  /** Raw bytes above 0x7f (an old-style mouse report) can't travel as the window's text, so an administrator session gets none. */
  sendBytes(binary: string): void {
    if (!this.trusted) this.send(encodeBinaryString(binary));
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
    this.done = true;
    this.forget();
    if (this.ackTimer !== null) clearTimeout(this.ackTimer);
    this.ackTimer = null;
    if (this.retryTimer !== null) clearTimeout(this.retryTimer);
    this.retryTimer = null;
    this.ws?.close();
  }
}

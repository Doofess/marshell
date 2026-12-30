import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { FRAME } from "../../generated/constants";
import type { Endpoint } from "../../generated/Endpoint";
import { PtySocket } from "./ptySocket";

/** Records sends; the test opens it by hand. */
class FakeWebSocket {
  static instances: FakeWebSocket[] = [];
  static readonly CONNECTING = 0;
  static readonly OPEN = 1;
  static readonly CLOSING = 2;
  static readonly CLOSED = 3;
  readyState = FakeWebSocket.CONNECTING;
  binaryType = "blob";
  sent: Uint8Array[] = [];
  onopen: (() => void) | null = null;
  onmessage: ((ev: { data: unknown }) => void) | null = null;
  onclose: (() => void) | null = null;
  constructor(
    public url: string,
    public protocols: string[],
  ) {
    FakeWebSocket.instances.push(this);
  }
  send(data: Uint8Array): void {
    this.sent.push(data);
  }
  close(): void {
    this.readyState = FakeWebSocket.CLOSED;
    this.onclose?.();
  }
  open(): void {
    this.readyState = FakeWebSocket.OPEN;
    this.onopen?.();
  }
}

const endpoint: Endpoint = { port: 1, token: "t", platform: "windows" };
const handlers = { onOutput: vi.fn(), onReset: vi.fn(), onLive: vi.fn(), onReplaySizes: vi.fn(), onExit: vi.fn() };
const opcodes = (ws: FakeWebSocket) => ws.sent.map((f) => f[0]);
const resizeJson = (f: Uint8Array) => JSON.parse(new TextDecoder().decode(f.subarray(1)));

beforeEach(() => {
  FakeWebSocket.instances = [];
  vi.stubGlobal("WebSocket", FakeWebSocket);
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("PtySocket", () => {
  it("replays a resize made before open as RESUME then RESIZE", () => {
    const socket = new PtySocket(endpoint, "tab", handlers);
    const ws = FakeWebSocket.instances[0]!;
    socket.resize(146, 40);
    expect(ws.sent).toHaveLength(0);

    ws.open();
    expect(opcodes(ws)).toEqual([FRAME.RESUME, FRAME.RESIZE]);
    expect(resizeJson(ws.sent[1]!)).toEqual({ cols: 146, rows: 40 });
    socket.close();
  });

  it("sends only RESUME on open when no size is known", () => {
    const socket = new PtySocket(endpoint, "tab", handlers);
    const ws = FakeWebSocket.instances[0]!;
    ws.open();
    expect(opcodes(ws)).toEqual([FRAME.RESUME]);
    socket.close();
  });

  it("replays the latest size after a reconnect", () => {
    const socket = new PtySocket(endpoint, "tab", handlers);
    const first = FakeWebSocket.instances[0]!;
    first.open();
    socket.resize(100, 30);
    expect(opcodes(first)).toEqual([FRAME.RESUME, FRAME.RESIZE]);

    first.close();
    socket.resize(120, 35); // while reconnecting: dropped on the wire, remembered
    vi.runOnlyPendingTimers();
    const second = FakeWebSocket.instances[1]!;
    second.open();
    expect(opcodes(second)).toEqual([FRAME.RESUME, FRAME.RESIZE]);
    expect(resizeJson(second.sent[1]!)).toEqual({ cols: 120, rows: 35 });
    socket.close();
  });
});

describe("PtySocket: a replay's sizes", () => {
  it("passes each on between the output around it, and sends none of them back", () => {
    const heard: string[] = [];
    const all = (sizes: { cols: number; rows: number }[]) => sizes.map(({ cols, rows }) => `${cols}x${rows}`).join(", ");
    const socket = new PtySocket(endpoint, "tab", {
      onLive: (seq, sizes) => heard.push(`live ${seq} ${all(sizes)}`),
      onReplaySizes: (sizes) => heard.push(`size ${all(sizes)}`),
      onOutput: (seq, bytes) => heard.push(`output ${seq} ${new TextDecoder().decode(bytes)}`),
      onReset: (seq) => heard.push(`reset ${seq}`),
      onExit: (code) => heard.push(`exit ${code}`),
    });
    const ws = FakeWebSocket.instances[0]!;
    ws.open();
    const seq = (n: number) => [0, 0, 0, 0, 0, 0, 0, n];
    for (const frame of [[4, ...seq(2), 0, 90, 0, 9, 0, 90, 0, 20], [5, 0, 36, 0, 8], [1, ...seq(0), 97], [5, 0, 183, 0, 7, 0, 183, 0, 49], [1, ...seq(1), 98], [5, 0, 80, 0, 24], [3, ...seq(9), 99], [2, 0, 0, 0, 0]])
      ws.onmessage?.({ data: new Uint8Array(frame).buffer });
    expect(heard).toEqual(["live 2 90x9, 90x20", "size 36x8", "output 0 a", "size 183x7, 183x49", "output 1 b", "size 80x24", "reset 9", "exit 0"]);
    expect(opcodes(ws)).toEqual([FRAME.RESUME]);
    socket.close();
  });
});

describe("PtySocket: a dropped connection", () => {
  it("is told when it is lost and tried again, and not when the terminal goes or its program ended", () => {
    const onDropped = vi.fn();
    const lost = new PtySocket(endpoint, "tab", { ...handlers, onDropped });
    FakeWebSocket.instances[0]!.open();
    expect(onDropped).not.toHaveBeenCalled();
    FakeWebSocket.instances[0]!.close();
    expect(onDropped).toHaveBeenCalledTimes(1);
    lost.close();
    expect(onDropped).toHaveBeenCalledTimes(1);

    new PtySocket(endpoint, "tab", { ...handlers, onDropped });
    const ws = FakeWebSocket.instances.at(-1)!;
    ws.open();
    ws.onmessage?.({ data: new Uint8Array([FRAME.EXIT, 0, 0, 0, 0]).buffer });
    ws.close();
    expect(onDropped).toHaveBeenCalledTimes(1);
  });
});

// What the person enters while no connection can take it (#754, the owner's three rules of 2026-12-30).
describe("PtySocket: input entered while there is no connection", () => {
  const SHELL = 7;
  const u64 = (n: number) => [0, 0, 0, 0, 0, 0, 0, n];
  const say = (ws: FakeWebSocket, ...bytes: number[]) => ws.onmessage?.({ data: new Uint8Array(bytes).buffer });
  /** The core's word, first after each RESUME, on which process the connection reached. */
  const reach = (ws: FakeWebSocket, generation = SHELL, ended = false) => say(ws, FRAME.PROCESS, ...u64(generation), ended ? 1 : 0);
  const last = () => FakeWebSocket.instances.at(-1)!;
  const inputs = (ws: FakeWebSocket) => ws.sent.filter((f) => f[0] === FRAME.INPUT).map((f) => new TextDecoder().decode(f.subarray(1)));
  const waiting = (socket: PtySocket) => (socket as unknown as { waiting: string[] | null }).waiting ?? [];
  /** Loses the connection, or fails the try under way, and every one after it for `ms`; then the next one is there to be opened. */
  const stayAway = (ms: number) => {
    const back = Date.now() + ms;
    while (Date.now() < back) {
      last().close();
      vi.advanceTimersToNextTimer();
    }
  };
  let tabs = 0;
  /** A terminal, of a tab of its own unless `tab` names one. */
  const make = (process: number | null = SHELL, tab = `tab${++tabs}`, more = {}) => new PtySocket(endpoint, tab, { ...handlers, ...more }, null, process);
  /** A terminal whose connection is up. */
  const connected = () => {
    const socket = make();
    last().open();
    reach(last());
    return socket;
  };

  it("keeps it before the first connection, however long that takes, and sends it in order, Enter included, once the process is named", () => {
    const socket = make();
    socket.enter("l");
    socket.resize(100, 30);
    stayAway(120_000);
    socket.enter("s");
    const ws = last();
    ws.open();
    socket.enter("\r");
    expect(opcodes(ws)).toEqual([FRAME.RESUME, FRAME.RESIZE]);
    reach(ws);
    socket.enter("x");
    expect(opcodes(ws)).toEqual([FRAME.RESUME, FRAME.RESIZE, FRAME.INPUT, FRAME.INPUT, FRAME.INPUT, FRAME.INPUT]);
    expect(inputs(ws)).toEqual(["l", "s", "\r", "x"]);
    socket.close();
  });

  it("throws it away when the first connection reaches a process that has ended, or one it can't compare", () => {
    for (const [process, reached, ended] of [[SHELL, SHELL, true], [null, SHELL, false]] as const) {
      const socket = make(process);
      socket.enter("old\r");
      last().open();
      reach(last(), reached, ended);
      expect(inputs(last()), `${process} ${reached} ${ended}`).toEqual([]);
      // From here on the person enters it with that process on screen.
      socket.enter("new");
      expect(inputs(last())).toEqual(["new"]);
      socket.close();
    }
  });

  it("gives a later process nothing at all, says which one it reached, once, and lets go of it", () => {
    for (const drop of [false, true]) {
      const onOtherProcess = vi.fn();
      const socket = make(SHELL, undefined, { onOtherProcess });
      if (drop) {
        last().open();
        reach(last());
        last().close();
      }
      socket.enter("rm ");
      if (drop) vi.runOnlyPendingTimers();
      const ws = last();
      ws.open();
      reach(ws, 8);
      expect(onOtherProcess.mock.calls, `${drop}`).toEqual([[8]]);
      expect(ws.readyState).toBe(FakeWebSocket.CLOSED);
      // The rest of the line, while the old shell's screen can still be showing.
      socket.enter("x\r");
      socket.enter("\x1b[A", "mouse");
      socket.sendBytes("\x1b[M !!");
      expect(inputs(ws)).toEqual([]);
      expect(waiting(socket)).toEqual([]);
      // Its view is made anew; this one never tries again.
      const made = FakeWebSocket.instances.length;
      vi.runAllTimers();
      expect(FakeWebSocket.instances).toHaveLength(made);
      socket.close();
    }
  });

  /** Each way a tab's terminal goes with the start of a line left out. */
  const leftBehind: [string, (tab: string) => void][] = [
    ["it reached a later process", (tab) => {
      const socket = make(SHELL, tab);
      socket.enter("rm ");
      last().open();
      reach(last(), 8);
      socket.close();
    }],
    ["it was typed into after its program ended", (tab) => {
      const socket = make(SHELL, tab);
      last().open();
      reach(last());
      say(last(), FRAME.EXIT, 0, 0, 0, 0);
      socket.enter("rm ");
      socket.close();
    }],
    ["it went while something waited", (tab) => {
      const socket = make(SHELL, tab);
      socket.enter("rm ");
      socket.close();
    }],
  ];
  /** What reaches the tab's next terminal of "ls" and Enter, typed before it is connected. */
  const early = (tab: string) => {
    const socket = make(8, tab);
    for (const key of ["l", "s", "\r"]) socket.enter(key);
    last().open();
    reach(last(), 8);
    const sent = inputs(last());
    socket.close();
    return sent;
  };

  it("keeps what is typed early into the tab's next terminal once 2 seconds have passed since the last input left out, by the clock", () => {
    for (const [name, before] of leftBehind)
      for (const [now, kept] of [[101_999, false], [102_000, false], [102_001, true], [4_000_000, true], [50_000, true]] as const) {
        const tab = `later${++tabs}`;
        vi.setSystemTime(100_000);
        before(tab);
        vi.setSystemTime(now);
        expect(early(tab), `${name}, ${now}`).toEqual(kept ? ["l", "s", "\r"] : []);
      }
  });

  it("goes by when it was entered, not by when it was thrown away, and by the last of it", () => {
    vi.setSystemTime(100_000);
    const first = make(SHELL, "late");
    first.enter("x");
    vi.setSystemTime(110_000);
    first.close();
    expect(early("late")).toEqual(["l", "s", "\r"]);

    vi.setSystemTime(200_000);
    const second = make(SHELL, "typing");
    second.enter("one\rtwo", "leftOut");
    vi.setSystemTime(203_000);
    second.enter("x");
    second.close();
    vi.setSystemTime(204_000);
    expect(early("typing")).toEqual([]);
  });

  /** What the mouse makes a terminal send, over a program that was killed with its tracking on too. */
  const mouse: [string, (socket: PtySocket) => void][] = [
    ["a report", (socket) => socket.enter("\x1b[<35;12;5M", "mouse")],
    ["the arrows of the wheel or of Alt+click", (socket) => socket.enter("\x1bOB\x1bOB", "mouse")],
    ["an old-style report", (socket) => socket.sendBytes("\x1b[M !!")],
  ];
  /** The two ways a terminal that was connected isn't any more, with its tab going on. */
  const gone: [string, () => void][] = [
    ["its program ended", () => say(last(), FRAME.EXIT, 0, 0, 0, 0)],
    ["a drop", () => last().close()],
  ];
  /** A connected terminal goes as `how` says, then `enter` acts on it. What the tab's next one, `later` ms after, gets of `early`. */
  const next = (how: () => void, enter: (socket: PtySocket) => void, later: number) => {
    const tab = `mouse${++tabs}`;
    vi.setSystemTime(100_000);
    const socket = make(SHELL, tab);
    last().open();
    reach(last());
    how();
    enter(socket);
    socket.close();
    vi.setSystemTime(100_000 + later);
    return early(tab);
  };

  it("keeps what is typed early into the tab's next terminal when only the mouse passed over the last one, a moment before", () => {
    for (const [went, how] of gone)
      for (const [name, move] of mouse) expect(next(how, move, 100), `${went}, ${name}`).toEqual(["l", "s", "\r"]);
  });

  it("goes by when the line was typed when a click came after it", () => {
    for (const [went, how] of gone)
      for (const [name, move] of mouse) {
        const lineThenClick = (socket: PtySocket) => {
          socket.enter("rm ");
          vi.setSystemTime(101_500);
          move(socket);
        };
        expect(next(how, lineThenClick, 2000), `${went}, ${name}`).toEqual([]);
        expect(next(how, lineThenClick, 2001), `${went}, ${name}`).toEqual(["l", "s", "\r"]);
      }
  });

  it("keeps nothing early in the tab's next terminal after a paste of several lines into the last one", () => {
    for (const [went, how] of gone) {
      const paste = (socket: PtySocket) => socket.enter("one\rtwo", "leftOut");
      expect(next(how, paste, 2000), went).toEqual([]);
      expect(next(how, paste, 2001), went).toEqual(["l", "s", "\r"]);
    }
  });

  it("keeps what is typed early into a terminal that a tab gets long after, or after one with nothing entered", () => {
    const HOUR = 3_600_000;
    /** A terminal whose connection was up, and its program's end. */
    const up = (tab: string) => {
      const socket = make(SHELL, tab);
      last().open();
      reach(last());
      return socket;
    };
    const exit = () => say(last(), FRAME.EXIT, 0, 0, 0, 0);
    const rows: [string, (tab: string) => void][] = [
      ["ended, nothing entered", (tab) => {
        const socket = up(tab);
        exit();
        socket.close();
        vi.setSystemTime(Date.now() + HOUR);
      }],
      ["a key in the ended terminal, an hour before", (tab) => {
        const socket = up(tab);
        exit();
        socket.enter("\r");
        vi.setSystemTime(Date.now() + HOUR);
        socket.close();
      }],
      ["the mouse over the ended terminal, an hour before", (tab) => {
        const socket = up(tab);
        exit();
        socket.enter("\x1b[<35;12;5M", "mouse");
        socket.sendBytes("\x1b[M !!");
        vi.setSystemTime(Date.now() + HOUR);
        socket.close();
      }],
      ["the core gone for over 2 seconds, nothing entered", (tab) => {
        const socket = up(tab);
        vi.setSystemTime(100_000);
        last().close();
        vi.setSystemTime(102_300);
        vi.runOnlyPendingTimers();
        last().close();
        socket.close();
      }],
      ["a key as the core went, an hour before", (tab) => {
        const socket = up(tab);
        last().close();
        socket.enter("x");
        socket.close();
        vi.setSystemTime(Date.now() + HOUR);
      }],
      ["a later process reached, nothing entered", (tab) => {
        const socket = up(tab);
        last().close();
        vi.runOnlyPendingTimers();
        last().open();
        reach(last(), 8);
        socket.close();
      }],
    ];
    const lost = rows.filter(([, before]) => {
      const tab = `row${++tabs}`;
      before(tab);
      return early(tab).join("") !== "ls\r";
    });
    expect(lost.map(([name]) => name)).toEqual([]);
  });

  it("keeps nothing in the tab's next terminal either, until that is connected, when the last one left something out", () => {
    for (const [name, before] of leftBehind) {
      const tab = `next${++tabs}`;
      before(tab);
      const socket = make(8, tab);
      // The rest of that line, typed on into the new terminal before it shows its shell.
      socket.enter("x\r");
      last().open();
      reach(last(), 8);
      expect(inputs(last()), name).toEqual([]);
      socket.enter("a");
      expect(inputs(last()), name).toEqual(["a"]);
      socket.close();
      // Once connected, that is over; so it is for a terminal whose program ended with nothing typed after.
      const after = make(8, tab);
      after.enter("b");
      last().open();
      reach(last(), 8);
      expect(inputs(last()), name).toEqual(["b"]);
      say(last(), FRAME.EXIT, 0, 0, 0, 0);
      after.close();
      const resumed = make(9, tab);
      resumed.enter("c");
      last().open();
      reach(last(), 9);
      expect(inputs(last()), name).toEqual(["c"]);
      resumed.close();
    }
  });

  it("tries again when it still finds the process before its own, and keeps what waits for its own", () => {
    // A Restart gives the row its number a moment before the old process leaves the core's list.
    const onOtherProcess = vi.fn();
    const socket = make(SHELL, undefined, { onOtherProcess });
    socket.enter("a");
    const old = last();
    old.open();
    reach(old, 6);
    socket.enter("b");
    expect(inputs(old)).toEqual([]);
    vi.runOnlyPendingTimers();
    vi.setSystemTime(Date.now() + 60_000);
    expect(last()).not.toBe(old);
    last().open();
    reach(last());
    expect(inputs(last())).toEqual(["a", "b"]);
    expect(onOtherProcess).not.toHaveBeenCalled();
    socket.close();
  });

  it("keeps it over a drop that is over within 2 seconds, and sends it once the new connection names the same process", () => {
    const socket = connected();
    vi.setSystemTime(100_000);
    last().close();
    socket.enter("l");
    vi.runOnlyPendingTimers();
    socket.enter("s");
    vi.setSystemTime(102_000);
    const ws = last();
    ws.open();
    socket.enter("\r");
    expect(inputs(ws)).toEqual([]);
    reach(ws);
    expect(inputs(ws)).toEqual(["l", "s", "\r"]);
    socket.close();
  });

  it("leaves it out after a longer drop, by the clock, with all that is entered until the process is named", () => {
    // A sleeping PC or a throttled window: the timer is late, or the clock goes back meanwhile.
    for (const now of [102_001, 4_000_000, 50_000]) {
      const socket = connected();
      vi.setSystemTime(100_000);
      last().close();
      socket.enter("rm -rf /tmp/a ");
      vi.runOnlyPendingTimers();
      vi.setSystemTime(now);
      last().open();
      // The rest of that line: alone it would be another one.
      socket.enter("b\r");
      reach(last());
      expect(inputs(last()), `${now}`).toEqual([]);
      socket.enter("new");
      expect(inputs(last()), `${now}`).toEqual(["new"]);
      socket.close();
    }
  });

  it("leaves it out when the 2 seconds run out between the opening and the process's name", () => {
    const socket = connected();
    vi.setSystemTime(100_000);
    last().close();
    socket.enter("rm x\r");
    vi.runOnlyPendingTimers();
    last().open();
    // The PC slept.
    vi.setSystemTime(100_000 + 3_600_000);
    reach(last());
    expect(inputs(last())).toEqual([]);
    socket.close();
  });

  it("keeps nothing more, until the process is named, once anything was left out", () => {
    const leaves: [string, (socket: PtySocket) => void][] = [
      ["a paste with a line break", (socket) => socket.enter("one\rtwo", "leftOut")],
      ["the wheel, Alt+click, a mouse report", (socket) => socket.enter("\x1b[<0;12;5M", "mouse")],
      ["an old-style mouse report", (socket) => socket.sendBytes("\x1b[M !\xff")],
      ["a pause", (socket) => socket.leaveOut()],
    ];
    for (const [name, leave] of leaves)
      for (const first of [true, false]) {
        const socket = first ? make() : connected();
        if (!first) stayAway(100);
        socket.enter("rm -rf /tmp/a ");
        leave(socket);
        expect(waiting(socket), name).toEqual([]);
        socket.enter("b");
        last().open();
        socket.enter("\r");
        reach(last());
        expect(inputs(last()), `${name}, ${first}`).toEqual([]);
        // The next drop is a new one.
        stayAway(100);
        socket.enter("c");
        last().open();
        reach(last());
        expect(inputs(last()), `${name}, ${first}`).toEqual(["c"]);
        socket.close();
      }
  });

  it("sends the same while the connection is up, and leaves nothing out for it", () => {
    const socket = connected();
    socket.enter("one\rtwo", "leftOut");
    socket.enter("\x1b[<0;12;5M", "mouse");
    socket.sendBytes("\x1b[M !!");
    socket.leaveOut();
    socket.enter("a");
    expect(inputs(last())).toEqual(["one\rtwo", "\x1b[<0;12;5M", "\x1b[M !!", "a"]);
    stayAway(100);
    socket.enter("b");
    last().open();
    reach(last());
    expect(inputs(last())).toEqual(["b"]);
    socket.close();
  });

  it("drops what the terminal says by itself and keeps what is entered around it", () => {
    const socket = make();
    socket.enter("a");
    socket.sendInput("\x1b[I");
    socket.sendInput("\x1b[1;1R");
    socket.enter("b");
    last().open();
    // Open, it can still turn out to be another process's.
    socket.sendInput("\x1b[O");
    reach(last());
    expect(inputs(last())).toEqual(["a", "b"]);
    socket.close();
  });

  it("takes several failed tries in a row for one drop, one that opened and named no process included", () => {
    const socket = connected();
    stayAway(1400); // tried at 0.1, 0.3, 0.7 and 1.5 s
    socket.enter("a");
    last().open();
    last().close();
    vi.runOnlyPendingTimers(); // 1.6 s
    last().close();
    socket.enter("b");
    vi.runOnlyPendingTimers(); // 1.8 s
    last().close();
    vi.runOnlyPendingTimers(); // 2.2 s
    socket.enter("c");
    last().open();
    reach(last());
    expect(inputs(last())).toEqual([]);

    // The next drop is a new one.
    stayAway(100);
    socket.enter("d");
    last().open();
    reach(last());
    expect(inputs(last())).toEqual(["d"]);

    // Too late, it is gone at the next failed try already.
    last().close();
    socket.enter("e");
    stayAway(3000);
    last().close();
    expect(waiting(socket)).toEqual([]);
    socket.close();
  });

  it("throws away what waits when the terminal goes, its program ended, or its view says so (a paused tab)", () => {
    const ends: [string, (socket: PtySocket) => void][] = [
      ["closed", (socket) => socket.close()],
      ["exited", () => say(last(), FRAME.EXIT, 0, 0, 0, 0)],
      ["left out", (socket) => socket.leaveOut()],
    ];
    for (const [name, end] of ends) {
      const socket = make();
      socket.enter("a");
      const ws = last();
      ws.open();
      end(socket);
      // Nor does it stay in memory, where a password would.
      expect(waiting(socket), name).toEqual([]);
      ws.readyState = FakeWebSocket.OPEN;
      reach(ws);
      expect(inputs(ws), name).toEqual([]);
      socket.close();
    }
  });

  it("throws it away when the tab turns out to be an administrator's, on either path, and not at the word that it is none", () => {
    const socket = make();
    socket.enter("a");
    socket.setTrusted(null);
    last().open();
    reach(last());
    expect(inputs(last())).toEqual(["a"]);
    stayAway(100);
    socket.enter("b");
    const trusted = { input: vi.fn().mockResolvedValue(undefined), resize: vi.fn().mockResolvedValue(undefined) };
    socket.setTrusted(trusted);
    socket.setTrusted(null);
    last().open();
    reach(last());
    expect(inputs(last())).toEqual([]);
    expect(trusted.input).not.toHaveBeenCalled();
    socket.close();
  });

  it("keeps nothing entered after the end, or of what the terminal says by itself", () => {
    const socket = make();
    socket.sendInput("\x1b[1;1R");
    last().open();
    reach(last());
    say(last(), FRAME.EXIT, 0, 0, 0, 0);
    socket.enter("a");
    last().close();
    socket.enter("b");
    expect(inputs(last())).toEqual([]);
    expect(waiting(socket)).toEqual([]);
    socket.close();
  });

  it("keeps what is entered while the connection is on its way down", () => {
    const socket = connected();
    last().readyState = FakeWebSocket.CLOSING;
    socket.enter("a");
    stayAway(100);
    last().open();
    reach(last());
    expect(inputs(last())).toEqual(["a"]);
    socket.close();
  });

  it("sends what is entered as before, and nothing that waited, to a core that names no process", () => {
    const socket = make();
    socket.enter("a");
    last().open();
    say(last(), FRAME.LIVE, ...u64(0), 0, 80, 0, 24);
    socket.enter("b");
    expect(inputs(last())).toEqual(["b"]);
    socket.close();
  });

  it("goes by the first process it reached where it was made without a number", () => {
    const socket = make(null);
    last().open();
    reach(last());
    for (const [next, sent] of [[SHELL, ["a"]], [8, []]] as const) {
      stayAway(100);
      socket.enter("a");
      last().open();
      reach(last(), next);
      expect(inputs(last()), `${next}`).toEqual(sent);
    }
    socket.close();
  });
});

describe("PtySocket for an administrator session", () => {
  const sink = () => ({ input: vi.fn().mockResolvedValue(undefined), resize: vi.fn().mockResolvedValue(undefined) });

  it("elevated_rows_send_input_through_invoke_not_the_socket", () => {
    const trusted = sink();
    const socket = new PtySocket(endpoint, "tab", handlers, trusted);
    const ws = FakeWebSocket.instances[0]!;
    ws.open();
    socket.sendInput("ls");
    socket.sendBytes("");
    expect(trusted.input).toHaveBeenCalledWith("ls");
    expect(opcodes(ws)).toEqual([FRAME.RESUME]);
    socket.close();
  });

  it("resize_of_an_elevated_row_goes_through_invoke", () => {
    const trusted = sink();
    const socket = new PtySocket(endpoint, "tab", handlers, trusted);
    const ws = FakeWebSocket.instances[0]!;
    socket.resize(100, 30);
    ws.open();
    socket.resize(120, 40);
    expect(trusted.resize).toHaveBeenCalledWith(100, 30);
    expect(trusted.resize).toHaveBeenLastCalledWith(120, 40);
    expect(opcodes(ws)).toEqual([FRAME.RESUME]);
    socket.close();
  });

  it("a_plain_row_still_uses_the_socket", () => {
    const socket = new PtySocket(endpoint, "tab", handlers);
    const ws = FakeWebSocket.instances[0]!;
    ws.open();
    ws.onmessage?.({ data: new Uint8Array([FRAME.PROCESS, 0, 0, 0, 0, 0, 0, 0, 7, 0]).buffer });
    socket.sendInput("ls");
    socket.resize(100, 30);
    expect(opcodes(ws)).toEqual([FRAME.RESUME, FRAME.INPUT, FRAME.RESIZE]);
    socket.close();
  });

  it("switches to the window's path when a row turns out to be elevated, and sends the known size once", () => {
    const trusted = sink();
    const socket = new PtySocket(endpoint, "tab", handlers);
    socket.resize(90, 20);
    socket.setTrusted(trusted);
    expect(trusted.resize).toHaveBeenCalledWith(90, 20);
    socket.setTrusted(null);
    socket.sendInput("a");
    expect(trusted.input).not.toHaveBeenCalled();
    socket.close();
  });

  it("an_invoke_error_shows_the_core_copy: a refused keystroke reaches onInputError with the sentence", async () => {
    const onInputError = vi.fn();
    const trusted = { input: vi.fn().mockRejectedValue(new Error("No such session.")), resize: vi.fn() };
    const socket = new PtySocket(endpoint, "tab", { ...handlers, onInputError }, trusted);
    socket.sendInput("a");
    await vi.advanceTimersByTimeAsync(0);
    expect(onInputError).toHaveBeenCalledWith("No such session.");
    socket.close();
  });
});

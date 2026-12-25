import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TOKEN_SUBPROTOCOL_PREFIX, WS_SUBPROTOCOL } from "../../generated/constants";
import type { Endpoint } from "../../generated/Endpoint";
import type { SessionsSnapshot } from "../../generated/SessionsSnapshot";
import { EventSocket, parseEvent } from "./events";

class FakeWebSocket {
  static instances: FakeWebSocket[] = [];
  onopen: (() => void) | null = null;
  onmessage: ((ev: { data: unknown }) => void) | null = null;
  onclose: (() => void) | null = null;
  constructor(
    public url: string,
    public protocols: string[],
  ) {
    FakeWebSocket.instances.push(this);
  }
  close(): void {
    this.onclose?.();
  }
  open(): void {
    this.onopen?.();
  }
  receive(data: unknown): void {
    this.onmessage?.({ data });
  }
}

const endpoint: Endpoint = { port: 7, token: "t0k", platform: "windows" };
const snapshot = (names: string[]): SessionsSnapshot => ({
  sessions: names.map((name, i) => ({
    tab_id: `tab-${name}`,
    name,
    agent: null,
    profile_id: "p",
    cwd: "C:/x",
    project: "C:/x",
    subfolder: "",
    mode: null,
    state: { kind: "running" },
    command: { kind: "unknown" },
    paused: false,
    elevated: false,
    foreground: null,
    live: null,
    activity: null,
    status_note: null,
    muted: false,
    attention: null,
    stuck: null,
  })),
  closed: [],
});
const frame = (s: SessionsSnapshot) => JSON.stringify({ type: "sessions", data: s });

beforeEach(() => {
  FakeWebSocket.instances = [];
  vi.stubGlobal("WebSocket", FakeWebSocket);
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("EventSocket", () => {
  it("connects to /v1/events with the token subprotocol", () => {
    const socket = new EventSocket(endpoint, vi.fn());
    const ws = FakeWebSocket.instances[0]!;
    expect(ws.url).toBe("ws://127.0.0.1:7/v1/events");
    expect(ws.protocols).toEqual([WS_SUBPROTOCOL, `${TOKEN_SUBPROTOCOL_PREFIX}t0k`]);
    socket.close();
  });

  it("delivers snapshot messages", () => {
    const onSnapshot = vi.fn();
    const socket = new EventSocket(endpoint, onSnapshot);
    const ws = FakeWebSocket.instances[0]!;
    ws.open();
    ws.receive(frame(snapshot(["a"])));
    ws.receive(frame(snapshot(["a", "b"])));

    expect(onSnapshot).toHaveBeenCalledTimes(2);
    expect(onSnapshot.mock.calls[1]![0]).toEqual(snapshot(["a", "b"]));
    socket.close();
  });

  it("replaces the list on reconnect", () => {
    const onSnapshot = vi.fn();
    const socket = new EventSocket(endpoint, onSnapshot);
    const first = FakeWebSocket.instances[0]!;
    first.open();
    first.receive(frame(snapshot(["a", "b"])));

    first.close();
    expect(FakeWebSocket.instances).toHaveLength(1);
    vi.advanceTimersByTime(250);
    expect(FakeWebSocket.instances).toHaveLength(2);
    const second = FakeWebSocket.instances[1]!;
    second.open();
    second.receive(frame(snapshot(["c"])));

    expect(onSnapshot).toHaveBeenCalledTimes(2);
    expect(onSnapshot.mock.calls[1]![0]).toEqual(snapshot(["c"]));
    socket.close();
  });

  it("backs off 250 ms doubling up to 5 s, and resets on open", () => {
    const socket = new EventSocket(endpoint, vi.fn());
    const delays = [250, 500, 1000, 2000, 4000, 5000, 5000];
    delays.forEach((delay, i) => {
      FakeWebSocket.instances[i]!.close();
      vi.advanceTimersByTime(delay - 1);
      expect(FakeWebSocket.instances).toHaveLength(i + 1);
      vi.advanceTimersByTime(1);
      expect(FakeWebSocket.instances).toHaveLength(i + 2);
    });
    const last = FakeWebSocket.instances.at(-1)!;
    last.open();
    last.close();
    vi.advanceTimersByTime(250);
    expect(FakeWebSocket.instances).toHaveLength(delays.length + 2);
    socket.close();
  });

  it("ignores unknown message types and bad data", () => {
    const onSnapshot = vi.fn();
    const socket = new EventSocket(endpoint, onSnapshot);
    const ws = FakeWebSocket.instances[0]!;
    ws.open();
    ws.receive(JSON.stringify({ type: "other", data: snapshot(["a"]) }));
    ws.receive("not json");
    ws.receive(new ArrayBuffer(4));
    ws.receive(JSON.stringify({ type: "sessions" }));

    expect(onSnapshot).not.toHaveBeenCalled();
    socket.close();
  });

  it("ignores a kind of event it doesn't know, and applies the ones after it", () => {
    const onSnapshot = vi.fn();
    const onPermissions = vi.fn();
    const socket = new EventSocket(endpoint, onSnapshot, onPermissions);
    const ws = FakeWebSocket.instances[0]!;
    ws.open();
    const unknown = JSON.stringify({ type: "a_kind_the_window_does_not_know", data: { issues: 3 } });
    expect(parseEvent(unknown)).toBeNull();
    ws.receive(unknown);
    ws.receive(frame(snapshot(["a"])));
    ws.receive(unknown);
    ws.receive(JSON.stringify({ type: "permissions", data: [] }));
    expect(onSnapshot.mock.calls).toEqual([[snapshot(["a"])]]);
    expect(onPermissions.mock.calls).toEqual([[[]]]);
    socket.close();
  });

  it("an_opens_frame_reaches_its_handler", () => {
    const opens = [{ id: 4, tab_id: "t", kind: "file", target: "C:/a.md", by: "claude" }];
    expect(parseEvent(JSON.stringify({ type: "opens", data: opens }))).toEqual({ type: "opens", data: opens });
    expect(parseEvent(JSON.stringify({ type: "opens", data: [] }))).toEqual({ type: "opens", data: [] });
    const onOpens = vi.fn();
    const socket = new EventSocket(endpoint, vi.fn(), undefined, onOpens);
    const ws = FakeWebSocket.instances[0]!;
    ws.open();
    ws.receive(JSON.stringify({ type: "opens", data: opens }));
    ws.receive(JSON.stringify({ type: "opens", data: [] }));
    expect(onOpens.mock.calls).toEqual([[opens], [[]]]);
    socket.close();
  });

  it("a_malformed_opens_frame_is_dropped", () => {
    const good = { id: 1, tab_id: "t", kind: "file", target: "x", by: "claude" };
    for (const data of [undefined, null, {}, "x", [null], [{ ...good, id: "1" }], [{ ...good, target: 5 }], [good, { id: 2 }]]) {
      expect(parseEvent(JSON.stringify({ type: "opens", data }))).toBeNull();
    }
    const onOpens = vi.fn();
    const socket = new EventSocket(endpoint, vi.fn(), undefined, onOpens);
    const ws = FakeWebSocket.instances[0]!;
    ws.open();
    ws.receive(JSON.stringify({ type: "opens", data: {} }));
    expect(onOpens).not.toHaveBeenCalled();
    socket.close();
  });

  it("a_typed_frame_reaches_its_handler_and_a_malformed_one_is_dropped", () => {
    const notice = { tab_id: "t", feature: "resume_harness", line: "claude --resume a1" };
    const onTyped = vi.fn();
    const socket = new EventSocket(endpoint, vi.fn(), undefined, undefined, onTyped);
    const ws = FakeWebSocket.instances[0]!;
    ws.open();
    ws.receive(JSON.stringify({ type: "typed", data: notice }));
    for (const data of [undefined, null, {}, "x", { ...notice, tab_id: 1 }, { ...notice, line: 2 }, { ...notice, feature: null }]) ws.receive(JSON.stringify({ type: "typed", data }));
    expect(onTyped.mock.calls).toEqual([[notice]]);
    socket.close();
  });

  it("does not reconnect after close()", () => {
    const socket = new EventSocket(endpoint, vi.fn());
    socket.close();
    vi.advanceTimersByTime(10_000);
    expect(FakeWebSocket.instances).toHaveLength(1);
  });

  it("delivers nothing after close(), even from a late message", () => {
    const onSnapshot = vi.fn();
    const socket = new EventSocket(endpoint, onSnapshot);
    const ws = FakeWebSocket.instances[0]!;
    ws.open();
    socket.close();
    // A real socket in CLOSING can still deliver a frame; receive() does not fire onclose.
    ws.receive(frame(snapshot(["late"])));

    expect(onSnapshot).not.toHaveBeenCalled();
  });

  it("delivers a permissions frame as the whole replacement list", () => {
    const onPermissions = vi.fn();
    const onSnapshot = vi.fn();
    const socket = new EventSocket(endpoint, onSnapshot, onPermissions);
    const ws = FakeWebSocket.instances[0]!;
    ws.open();
    ws.receive(JSON.stringify({ type: "permissions", data: [{ rid: "r1" }] }));
    ws.receive(JSON.stringify({ type: "permissions", data: [] }));

    expect(onPermissions.mock.calls).toEqual([[[{ rid: "r1" }]], [[]]]);
    expect(onSnapshot).not.toHaveBeenCalled();
    socket.close();
  });
});

describe("parseEvent", () => {
  it("accepts a permissions frame and keeps sessions frames", () => {
    expect(parseEvent(JSON.stringify({ type: "permissions", data: [] }))).toEqual({ type: "permissions", data: [] });
    expect(parseEvent(frame(snapshot(["a"])))).toEqual({ type: "sessions", data: snapshot(["a"]) });
  });
  it("rejects a permissions frame whose data is not a list, and anything else", () => {
    expect(parseEvent(JSON.stringify({ type: "permissions", data: {} }))).toBeNull();
    expect(parseEvent(JSON.stringify({ type: "permissions" }))).toBeNull();
    expect(parseEvent("nope")).toBeNull();
  });
});

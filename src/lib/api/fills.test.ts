import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { askReview, postComments } from "../../features/changes/changesApi";
import { ask } from "../../features/changes/githubApi";
import { pasteAttachment, pastePaths } from "../../features/regions/regionsApi";
import { FRAME } from "../../generated/constants";
import type { AskRequest } from "../../generated/AskRequest";
import type { Endpoint } from "../../generated/Endpoint";
import type { PasteRequest } from "../../generated/PasteRequest";
import { resetEndpoint } from "./client";
import { PtySocket } from "./ptySocket";
import { sessions } from "./sessions";

// Text StackADE fills in goes to the core past the terminal's connection, so it overtakes the keys that wait for one, and a kept Enter
// would send text nobody sent (#754, ADR 0009). Here through the requests themselves.
const endpoint = vi.hoisted(() => ({ port: 1, token: "t", platform: "windows" }) as Endpoint);
vi.mock("@tauri-apps/api/core", () => ({ invoke: async () => endpoint }));

class FakeWebSocket {
  static last: FakeWebSocket;
  static readonly OPEN = 1;
  readyState = 0;
  binaryType = "";
  sent: Uint8Array[] = [];
  onopen: (() => void) | null = null;
  onmessage: ((ev: { data: unknown }) => void) | null = null;
  onclose: (() => void) | null = null;
  constructor() {
    FakeWebSocket.last = this;
  }
  send(data: Uint8Array): void {
    this.sent.push(data);
  }
  close(): void {
    this.readyState = 3;
    this.onclose?.();
  }
}

const TAB = "t/1";
const handlers = { onOutput: vi.fn(), onReset: vi.fn(), onLive: vi.fn(), onReplaySizes: vi.fn(), onExit: vi.fn() };
const make = (tab = TAB) => new PtySocket(endpoint, tab, handlers, null, 7);
/** The connection comes up and names the process. */
const connect = () => {
  const ws = FakeWebSocket.last;
  ws.readyState = FakeWebSocket.OPEN;
  ws.onopen?.();
  ws.onmessage?.({ data: new Uint8Array([FRAME.PROCESS, 0, 0, 0, 0, 0, 0, 0, 7, 0]).buffer });
};
const drop = () => FakeWebSocket.last.close();
const inputs = () => FakeWebSocket.last.sent.filter((f) => f[0] === FRAME.INPUT).map((f) => new TextDecoder().decode(f.subarray(1)));

/** The requests the core is still to answer. */
let answers: (() => void)[] = [];
beforeEach(() => {
  answers = [];
  vi.useFakeTimers();
  vi.stubGlobal("WebSocket", FakeWebSocket);
  vi.stubGlobal("fetch", () => new Promise((resolve) => answers.push(() => resolve(new Response("{}")))));
});
afterEach(() => {
  resetEndpoint();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});
const settle = () => vi.advanceTimersByTimeAsync(0);

const FILLS: [string, (tab: string) => Promise<unknown>][] = [
  ["Ask agent, or a review's text (/input)", (tab) => sessions.input(endpoint, tab, "Fix it.")],
  ["a region or an image, with its comment (/paste)", (tab) => pasteAttachment(endpoint, tab, {} as PasteRequest)],
  ["dropped files (/paste-paths)", (tab) => pastePaths(endpoint, tab, ["C:\\a.txt"])],
  ["Review (/review)", (tab) => askReview(tab, null)],
  ["the comments on the changes (/comments)", (tab) => postComments(tab, "1. Fix it.")],
  ["a question about the pull request (/github/ask)", (tab) => ask(tab, {} as AskRequest)],
];

describe("text StackADE fills in while a terminal isn't connected", () => {
  it.each(FILLS)("%s: nothing entered around it is sent", async (_name, fill) => {
    const socket = make();
    socket.enter("a");
    const filled = fill(TAB);
    await settle();
    socket.enter("\r");
    answers.forEach((answer) => answer());
    await filled;
    socket.enter("\r");
    connect();
    expect(inputs()).toEqual([]);
    socket.enter("b");
    expect(inputs()).toEqual(["b"]);
    socket.close();
  });

  it("leaves another tab's keys alone, and those of a request that types nothing", async () => {
    const socket = make();
    socket.enter("a\r");
    void sessions.input(endpoint, "t2", "Fix it.");
    void sessions.rename(endpoint, TAB, "Name");
    void sessions.markRead(endpoint, TAB);
    await settle();
    connect();
    expect(inputs()).toEqual(["a\r"]);
    socket.close();
  });

  it("keeps nothing either when the connection drops, or the terminal is made, while the request is out", async () => {
    const before = make();
    connect();
    const filled = sessions.input(endpoint, TAB, "Fix it.");
    await settle();
    drop();
    before.enter("\r");
    await vi.advanceTimersByTimeAsync(100);
    connect();
    expect(inputs()).toEqual([]);
    before.close();

    const during = make();
    during.enter("\r");
    connect();
    expect(inputs()).toEqual([]);

    answers.forEach((answer) => answer());
    await filled;
    drop();
    during.enter("c");
    await vi.advanceTimersByTimeAsync(100);
    connect();
    expect(inputs()).toEqual(["c"]);
    during.close();
  });

  it("goes on after a request that fails", async () => {
    vi.stubGlobal("fetch", async () => Promise.reject(new Error("no core")));
    await expect(sessions.input(endpoint, TAB, "Fix it.")).rejects.toThrow("no core");
    const socket = make();
    socket.enter("a");
    connect();
    expect(inputs()).toEqual(["a"]);
    socket.close();
  });
});

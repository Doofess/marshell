import { readFileSync } from "node:fs";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { handOverForQuit, listenForQuit, onQuit, underWayUntil } from "./quitSave";

const shell = vi.hoisted(() => ({ quitSave: undefined as (() => void) | undefined, sent: [] as string[] }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (event: string, cb: () => void) => {
    if (event === "quit-save") shell.quitSave = cb;
    return () => {};
  },
  emit: async (event: string) => void shell.sent.push(event),
}));

const turn = () => new Promise((resolve) => setTimeout(resolve, 0));

/** A request the test answers when it likes. */
function request() {
  let answer: () => void = () => {};
  let fail: () => void = () => {};
  const work = new Promise<void>((resolve, reject) => {
    answer = resolve;
    fail = () => reject(new Error("no core"));
  });
  return { work, answer, fail };
}

describe("listenForQuit (#782)", () => {
  beforeEach(async () => {
    shell.sent.length = 0;
    await listenForQuit();
  });

  it("answers at once with nothing to hand over", async () => {
    shell.quitSave!();
    await turn();
    expect(shell.sent).toEqual(["quit-saved"]);
  });

  it("answers only once every request under way is answered, a failed one too", async () => {
    const save = request();
    const drop = request();
    void underWayUntil(save.work);
    void underWayUntil(drop.work).catch(() => {});
    shell.quitSave!();
    await turn();
    expect(shell.sent).toEqual([]);
    save.answer();
    await turn();
    expect(shell.sent).toEqual([]);
    drop.fail();
    await turn();
    expect(shell.sent).toEqual(["quit-saved"]);
  });

  it("answers a second quit, after one that did not end the app", async () => {
    shell.quitSave!();
    await turn();
    const put = request();
    void underWayUntil(put.work);
    shell.quitSave!();
    await turn();
    expect(shell.sent).toEqual(["quit-saved"]);
    put.answer();
    await turn();
    expect(shell.sent).toEqual(["quit-saved", "quit-saved"]);
  });
});

describe("the page (#782)", () => {
  // Above the app, so the loading and the error screens answer the shell too, instead of holding the quit to its limit.
  it("listens for the quit from the start, above the app", () => {
    const main = readFileSync(new URL("../../main.tsx", import.meta.url), "utf8");
    expect(main).toContain("void listenForQuit();");
  });
});

describe("handOverForQuit (#782)", () => {
  it("has every editor end what is being typed before any sends", async () => {
    const log: string[] = [];
    const first = onQuit({ finish: () => void log.push("end a"), send: () => void log.push("send a") });
    const second = onQuit({ finish: () => void log.push("end b"), send: () => void log.push("send b") });
    await handOverForQuit();
    first();
    second();
    expect(log).toEqual(["end a", "end b", "send a", "send b"]);
  });

  it("an editor that throws does not keep the others from handing over", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const log: string[] = [];
    const broken = () => {
      throw new TypeError("no layer");
    };
    const first = onQuit({ finish: broken, send: broken });
    const second = onQuit({ finish: () => void log.push("end"), send: () => void log.push("send") });
    await handOverForQuit();
    first();
    second();
    expect(log).toEqual(["end", "send"]);
  });

  it("a request that is never answered does not keep another's follow-up from going", async () => {
    const hangs = request();
    void underWayUntil(hangs.work);
    const save = request();
    void underWayUntil(save.work);
    // What an editor holds back once its save is answered.
    let held = false;
    const log: string[] = [];
    void save.work.then(() => (held = true));
    const forget = onQuit({
      send: () => {
        if (held) log.push("draft");
        held = false;
      },
    });
    let done = false;
    const over = handOverForQuit().then(() => (done = true));
    await turn();
    save.answer();
    await turn();
    expect(log).toEqual(["draft"]);
    expect(done).toBe(false);
    hangs.answer();
    await over;
    forget();
  });
});

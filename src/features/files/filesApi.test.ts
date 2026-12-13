import { afterEach, describe, expect, it, vi } from "vitest";
import type { Endpoint } from "../../generated/Endpoint";

const ep: Endpoint = { port: 7, token: "t", platform: "windows" };
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn().mockResolvedValue({ port: 7, token: "t", platform: "windows" }) }));

import { NO_FOLDER_LINE } from "./noFolder";
import { listTree, searchFiles } from "./filesApi";

afterEach(() => vi.unstubAllGlobals());

const reply = { root: "C:/p", dirs: [] };

describe("listTree", () => {
  it("posts the asks as { dirs } and returns the reply", async () => {
    const fetchMock = vi.fn().mockResolvedValue(new Response(JSON.stringify(reply), { status: 200 }));
    vi.stubGlobal("fetch", fetchMock);
    const asks = [{ dir: "", stamp: null }];
    expect(await listTree("a b", asks)).toEqual(reply);
    const [url, init] = fetchMock.mock.calls[0]!;
    expect(url).toBe(`http://127.0.0.1:${ep.port}/v1/sessions/a%20b/tree`);
    expect(init.method).toBe("POST");
    expect(JSON.parse(init.body)).toEqual({ dirs: asks });
  });
  it("passes the signal to the request, so a hung one can be cut", async () => {
    const fetchMock = vi.fn().mockResolvedValue(new Response(JSON.stringify(reply), { status: 200 }));
    vi.stubGlobal("fetch", fetchMock);
    const ctl = new AbortController();
    await listTree("t", [], ctl.signal);
    expect(fetchMock.mock.calls[0]![1].signal).toBe(ctl.signal);
  });
  it("answers no-folder on a 404, with the core's sentence as it came", async () => {
    const sentence = "This terminal is on me@box over SSH, so Files doesn't show its files.";
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response(sentence, { status: 404 })));
    expect(await listTree("t", [])).toEqual({ kind: "no-folder", sentence });
  });
  it("says the plain no-folder line when a 404 carries no sentence", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response("", { status: 404 })));
    expect(await listTree("t", [])).toEqual({ kind: "no-folder", sentence: NO_FOLDER_LINE });
  });
  it("throws on another error", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response("boom", { status: 500 })));
    await expect(listTree("t", [])).rejects.toThrow("boom");
  });
});

describe("searchFiles", () => {
  it("posts { q } and passes the signal", async () => {
    const fetchMock = vi.fn().mockResolvedValue(new Response(JSON.stringify({ root: "r", files: [], cut: null }), { status: 200 }));
    vi.stubGlobal("fetch", fetchMock);
    const ctl = new AbortController();
    await searchFiles("t", "a b", ctl.signal);
    const [url, init] = fetchMock.mock.calls[0]!;
    expect(url).toBe(`http://127.0.0.1:${ep.port}/v1/sessions/t/search`);
    expect(JSON.parse(init.body)).toEqual({ q: "a b" });
    expect(init.signal).toBe(ctl.signal);
  });
  it("answers no-folder on a 404, with the core's sentence as it came", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response("C:\\gone no longer exists.", { status: 404 })));
    expect(await searchFiles("t", "ab", new AbortController().signal)).toEqual({ kind: "no-folder", sentence: "C:\\gone no longer exists." });
  });
});

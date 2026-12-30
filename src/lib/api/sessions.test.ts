import { afterEach, describe, expect, it, vi } from "vitest";
import type { Endpoint } from "../../generated/Endpoint";
import type { ResumePlan } from "../../generated/ResumePlan";
import { ApiError } from "./client";
import { profiles } from "./profiles";
import { projects } from "./projects";
import { sessions } from "./sessions";

const endpoint: Endpoint = { port: 9, token: "t", platform: "windows" };
const respond = (body: unknown, status = 200) =>
  vi.fn().mockResolvedValue(new Response(body === null ? null : JSON.stringify(body), { status }));
const call = (fetchMock: ReturnType<typeof vi.fn>) => {
  const [url, init] = fetchMock.mock.calls[0]!;
  return { url: url as string, method: init.method as string, body: init.body ? JSON.parse(init.body) : undefined };
};

afterEach(() => vi.unstubAllGlobals());

/** The terminal's background, as every start says it (#344). */
const BG = "#242424";
const none = { terminal_background: undefined };

describe("sessions", () => {
  it("lists and creates", async () => {
    const list = respond({ sessions: [], closed: [] });
    vi.stubGlobal("fetch", list);
    await sessions.list(endpoint);
    expect(call(list)).toMatchObject({ url: "http://127.0.0.1:9/v1/sessions", method: "GET" });

    const create = respond({ tab_id: "t1" });
    vi.stubGlobal("fetch", create);
    await expect(sessions.create(endpoint, { cols: 80, rows: 24, elevated: false, terminal_background: BG })).resolves.toEqual({ tab_id: "t1" });
    expect(call(create)).toMatchObject({
      url: "http://127.0.0.1:9/v1/sessions",
      method: "POST",
      body: { cols: 80, rows: 24, elevated: false, terminal_background: BG },
    });
  });

  it("renames, reorders and closes, encoding the tab id", async () => {
    const rename = respond(null, 204);
    vi.stubGlobal("fetch", rename);
    await sessions.rename(endpoint, "a/b", "New");
    expect(call(rename)).toMatchObject({
      url: "http://127.0.0.1:9/v1/sessions/a%2Fb",
      method: "PATCH",
      body: { name: "New" },
    });

    const reorder = respond(null, 204);
    vi.stubGlobal("fetch", reorder);
    await sessions.reorder(endpoint, ["b", "a"]);
    expect(call(reorder)).toMatchObject({
      url: "http://127.0.0.1:9/v1/sessions/reorder",
      method: "POST",
      body: { tab_ids: ["b", "a"] },
    });

    const close = respond(null, 204);
    vi.stubGlobal("fetch", close);
    await sessions.close(endpoint, "t1");
    expect(call(close)).toMatchObject({ url: "http://127.0.0.1:9/v1/sessions/t1", method: "DELETE" });
  });

  it("reopens the latest, or a given tab, and surfaces 404", async () => {
    const latest = respond({ tab_id: "t2" });
    vi.stubGlobal("fetch", latest);
    await sessions.reopen(endpoint, undefined, undefined);
    expect(call(latest)).toMatchObject({ url: "http://127.0.0.1:9/v1/sessions/reopen", method: "POST" });
    expect(call(latest).body).toBeUndefined();

    const given = respond({ tab_id: "t3" });
    vi.stubGlobal("fetch", given);
    await sessions.reopen(endpoint, "t3", undefined);
    expect(call(given).body).toEqual({ tab_id: "t3" });

    const drawn = respond({ tab_id: "t4" });
    vi.stubGlobal("fetch", drawn);
    await sessions.reopen(endpoint, "t3", BG);
    expect(call(drawn).body).toEqual({ tab_id: "t3", terminal_background: BG });
    const newest = respond({ tab_id: "t5" });
    vi.stubGlobal("fetch", newest);
    await sessions.reopen(endpoint, undefined, BG);
    expect(call(newest).body).toEqual({ terminal_background: BG });

    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response("nothing to reopen", { status: 404 })));
    const err = await sessions.reopen(endpoint, undefined, undefined).catch((e: unknown) => e);
    expect(err).toBeInstanceOf(ApiError);
    expect((err as ApiError).status).toBe(404);
  });
});

describe("sessions.input", () => {
  it("posts the text to the tab's input route, encoding the id, and adds no Enter", async () => {
    const input = respond(null, 204);
    vi.stubGlobal("fetch", input);
    await sessions.input(endpoint, "a/b", "Merging x into main conflicts in a.txt.");
    expect(call(input)).toMatchObject({ url: "http://127.0.0.1:9/v1/sessions/a%2Fb/input", method: "POST", body: { text: "Merging x into main conflicts in a.txt." } });
  });
  it("rejects with the core's status when the tab is unknown or the text has a line break", async () => {
    vi.stubGlobal("fetch", respond(null, 404));
    await expect(sessions.input(endpoint, "t1", "x")).rejects.toMatchObject({ status: 404 });
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response("The text can't contain a line break.", { status: 400 })));
    await expect(sessions.input(endpoint, "t1", "a\nb")).rejects.toBeInstanceOf(ApiError);
  });
});

describe("sessions.resume", () => {
  it("posts the size and resolves ok", async () => {
    const ok = respond({ tab_id: "t 1" });
    vi.stubGlobal("fetch", ok);
    await expect(sessions.resume(endpoint, "t 1", { cols: 90, rows: 30, terminal_background: BG })).resolves.toEqual({ ok: true });
    expect(call(ok)).toMatchObject({
      url: "http://127.0.0.1:9/v1/sessions/t%201/resume",
      method: "POST",
      body: { cols: 90, rows: 30, terminal_background: BG },
    });
  });

  it("returns the core's reason on a 409 and rejects on other errors", async () => {
    vi.stubGlobal("fetch", respond({ reason: "Its shell profile was removed." }, 409));
    await expect(sessions.resume(endpoint, "t1", { cols: 80, rows: 24, ...none })).resolves.toEqual({
      ok: false,
      reason: "Its shell profile was removed.",
    });
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response("No such session.", { status: 404 })));
    await expect(sessions.resume(endpoint, "t1", { cols: 80, rows: 24, ...none })).rejects.toBeInstanceOf(ApiError);
  });
});

describe("the Resume plan", () => {
  const plan: ResumePlan = { start: { kind: "harness", harness: "claude", command: "claude --resume a1", form: "by_id" }, directory: "C:\\dev\\billing" };

  it("asks what Resume runs, and checks again, with the core's plan or its reason coming back", async () => {
    const ok = respond(plan);
    vi.stubGlobal("fetch", ok);
    await expect(sessions.resumePlan(endpoint, "t 1")).resolves.toEqual({ ok: true, plan });
    expect(call(ok)).toMatchObject({ url: "http://127.0.0.1:9/v1/sessions/t%201/resume-plan", method: "GET" });
    const again = respond(plan);
    vi.stubGlobal("fetch", again);
    await expect(sessions.recheckPlan(endpoint, "t 1")).resolves.toEqual({ ok: true, plan });
    expect(call(again)).toMatchObject({ url: "http://127.0.0.1:9/v1/sessions/t%201/resume-plan/recheck", method: "POST" });
    vi.stubGlobal("fetch", respond({ reason: "Its shell profile was removed." }, 409));
    await expect(sessions.resumePlan(endpoint, "t1")).resolves.toEqual({ ok: false, reason: "Its shell profile was removed." });
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response("No such session.", { status: 404 })));
    await expect(sessions.resumePlan(endpoint, "t1")).rejects.toBeInstanceOf(ApiError);
  });

  it("sends what the bar showed with Resume", async () => {
    const resume = respond({ tab_id: "t1" });
    vi.stubGlobal("fetch", resume);
    await sessions.resume(endpoint, "t1", { cols: 90, rows: 30, ...none }, plan);
    expect(call(resume).body).toEqual({ cols: 90, rows: 30, shown: plan });
  });
});

describe("the Mark commands' routes", () => {
  it("posts mark unread and mark read to the tab's own route, encoding the id", async () => {
    const unread = respond(null, 204);
    vi.stubGlobal("fetch", unread);
    await expect(sessions.markUnread(endpoint, "t 1")).resolves.toEqual({ ok: true });
    expect(call(unread)).toMatchObject({ url: "http://127.0.0.1:9/v1/sessions/t%201/unread", method: "POST" });
    const read = respond(null, 204);
    vi.stubGlobal("fetch", read);
    await expect(sessions.markRead(endpoint, "t 1")).resolves.toEqual({ ok: true });
    expect(call(read)).toMatchObject({ url: "http://127.0.0.1:9/v1/sessions/t%201/read", method: "POST" });
  });
  it("returns the core's words when a terminal has no finished turn (409), and rejects for an unknown one (404)", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response("This terminal has no finished turn.", { status: 409 })));
    await expect(sessions.markUnread(endpoint, "t1")).resolves.toEqual({ ok: false, reason: "This terminal has no finished turn." });
    vi.stubGlobal("fetch", vi.fn().mockImplementation(async () => new Response("No such terminal.", { status: 404 })));
    await expect(sessions.markUnread(endpoint, "t1")).rejects.toBeInstanceOf(ApiError);
    await expect(sessions.markRead(endpoint, "t1")).rejects.toBeInstanceOf(ApiError);
  });
  it("posts mark all read to the list's own route", async () => {
    const all = respond(null, 204);
    vi.stubGlobal("fetch", all);
    await sessions.markAllRead(endpoint);
    expect(call(all)).toMatchObject({ url: "http://127.0.0.1:9/v1/sessions/read", method: "POST" });
  });
});

describe("sessions.restart", () => {
  it("posts the mode and size and resolves ok", async () => {
    const ok = respond({ tab_id: "t 1" });
    vi.stubGlobal("fetch", ok);
    await expect(sessions.restart(endpoint, "t 1", "bypass", { cols: 90, rows: 30, terminal_background: BG })).resolves.toEqual({ ok: true });
    expect(call(ok)).toMatchObject({ url: "http://127.0.0.1:9/v1/sessions/t%201/restart", method: "POST", body: { mode: "bypass", cols: 90, rows: 30, terminal_background: BG } });
  });
  it("returns the core's reason on a 409 and rejects on other errors", async () => {
    vi.stubGlobal("fetch", respond({ reason: "Only an agent session has a mode." }, 409));
    await expect(sessions.restart(endpoint, "t1", "plan", { cols: 80, rows: 24, ...none })).resolves.toEqual({ ok: false, reason: "Only an agent session has a mode." });
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response("No such session.", { status: 404 })));
    await expect(sessions.restart(endpoint, "t1", "plan", { cols: 80, rows: 24, ...none })).rejects.toBeInstanceOf(ApiError);
  });
});

describe("the number of the process a start made (#754)", () => {
  it("comes with the answer to Restart, Resume and the panel's shell, and is left out where the core gives none", async () => {
    vi.stubGlobal("fetch", vi.fn().mockImplementation(async () => Response.json({ tab_id: "t1", cwd: "C:\\work", generation: 42 })));
    const size = { cols: 80, rows: 24, ...none };
    expect(await sessions.restart(endpoint, "t1", "plan", size)).toEqual({ ok: true, generation: 42 });
    expect(await sessions.resume(endpoint, "t1", size)).toEqual({ ok: true, generation: 42 });
    expect(await sessions.shellPanel(endpoint, null, size)).toEqual({ tabId: "t1", cwd: "C:\\work", generation: 42 });
    vi.stubGlobal("fetch", vi.fn().mockImplementation(async () => Response.json({ tab_id: "t1", cwd: "C:\\work" })));
    expect(await sessions.restart(endpoint, "t1", "plan", size)).toStrictEqual({ ok: true });
  });
});

describe("the shell panel", () => {
  it("opens it with a folder and size, and returns the tab id and the folder", async () => {
    const open = respond({ tab_id: "p1", cwd: "C:\\work" });
    vi.stubGlobal("fetch", open);
    await expect(sessions.shellPanel(endpoint, "C:\\work", { cols: 70, rows: 20, terminal_background: BG })).resolves.toEqual({
      tabId: "p1",
      cwd: "C:\\work",
    });
    expect(call(open)).toMatchObject({
      url: "http://127.0.0.1:9/v1/shell-panel",
      method: "POST",
      body: { cwd: "C:\\work", cols: 70, rows: 20, terminal_background: BG },
    });
  });

  it("sends the focused tab's id, so a fresh panel can start in its current directory", async () => {
    const open = respond({ tab_id: "p1", cwd: "C:\\work\\sub" });
    vi.stubGlobal("fetch", open);
    await sessions.shellPanel(endpoint, "C:\\work", { cols: 70, rows: 20, terminal_background: BG }, "t1");
    expect(call(open)).toMatchObject({ body: { cwd: "C:\\work", tab_id: "t1", cols: 70, rows: 20 } });
  });

  it("posts a null cwd with no session", async () => {
    const open = respond({ tab_id: "p1", cwd: "C:\\Users\\me\\StackADE" });
    vi.stubGlobal("fetch", open);
    await expect(sessions.shellPanel(endpoint, null, { cols: 70, rows: 20, terminal_background: BG })).resolves.toEqual({
      tabId: "p1",
      cwd: "C:\\Users\\me\\StackADE",
    });
    // No tab, so no `tab_id` key at all.
    expect(call(open).body).toEqual({ cwd: null, cols: 70, rows: 20, terminal_background: BG });
  });

  it("returns the running shell's profile name, for the panel's header", async () => {
    vi.stubGlobal("fetch", respond({ tab_id: "p1", cwd: "C:\\work", profile_id: "pwsh", profile_name: "PowerShell 7" }));
    await expect(sessions.shellPanel(endpoint, "C:\\work", { cols: 70, rows: 20, terminal_background: BG })).resolves.toMatchObject({ profileName: "PowerShell 7" });
  });

  it("adopts it and returns the tab id", async () => {
    const adopt = respond({ tab_id: "p1" });
    vi.stubGlobal("fetch", adopt);
    await expect(sessions.adoptShellPanel(endpoint)).resolves.toBe("p1");
    expect(call(adopt)).toMatchObject({ url: "http://127.0.0.1:9/v1/shell-panel/adopt", method: "POST" });
  });
});

describe("profiles and projects", () => {
  it("gets and puts profiles", async () => {
    const doc = { profiles: [], default_id: "x" };
    const get = respond(doc);
    vi.stubGlobal("fetch", get);
    await expect(profiles.get(endpoint)).resolves.toEqual(doc);
    expect(call(get)).toMatchObject({ url: "http://127.0.0.1:9/v1/profiles", method: "GET" });

    const put = respond(doc);
    vi.stubGlobal("fetch", put);
    await profiles.put(endpoint, doc);
    expect(call(put)).toMatchObject({ url: "http://127.0.0.1:9/v1/profiles", method: "PUT", body: doc });
  });

  it("lists projects", async () => {
    const list = respond([]);
    vi.stubGlobal("fetch", list);
    await projects.list(endpoint);
    expect(call(list)).toMatchObject({ url: "http://127.0.0.1:9/v1/projects", method: "GET" });
  });
});

describe("sessions.resumeCommand and openOutside", () => {
  it("gets the command from the encoded tab path", async () => {
    const ok = respond({ command: "cd x; claude --resume 1", form: "by_id" });
    vi.stubGlobal("fetch", ok);
    await expect(sessions.resumeCommand(endpoint, "t 1")).resolves.toEqual({ ok: true, command: "cd x; claude --resume 1", form: "by_id" });
    expect(call(ok)).toMatchObject({ url: "http://127.0.0.1:9/v1/sessions/t%201/resume-command", method: "GET" });
  });
  it("returns the core's reason on a 409 and rejects on a 404", async () => {
    vi.stubGlobal("fetch", respond({ reason: "Codex has no resume command." }, 409));
    await expect(sessions.resumeCommand(endpoint, "t1")).resolves.toEqual({ ok: false, reason: "Codex has no resume command." });
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response("No such session.", { status: 404 })));
    await expect(sessions.resumeCommand(endpoint, "t1")).rejects.toBeInstanceOf(ApiError);
  });
  it("posts open-outside and resolves ok on a 204, with the reason on a 409", async () => {
    const ok = vi.fn().mockResolvedValue(new Response(null, { status: 204 }));
    vi.stubGlobal("fetch", ok);
    await expect(sessions.openOutside(endpoint, "t 1")).resolves.toEqual({ ok: true });
    expect(call(ok)).toMatchObject({ url: "http://127.0.0.1:9/v1/sessions/t%201/open-outside", method: "POST" });
    vi.stubGlobal("fetch", respond({ reason: "End the terminal first." }, 409));
    await expect(sessions.openOutside(endpoint, "t1")).resolves.toEqual({ ok: false, reason: "End the terminal first." });
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response("boom", { status: 500 })));
    await expect(sessions.openOutside(endpoint, "t1")).rejects.toBeInstanceOf(ApiError);
  });
});

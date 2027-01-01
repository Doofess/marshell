import { describe, expect, it } from "vitest";
import { BANNER_COMMAND_MAX, batchBanner, bannerFor, DONE_MIN_BACKGROUND_MS, escalationBanner, type NotifyEvent } from "./banner";

const perm: NotifyEvent = { kind: "needs-permission", name: "api-server", project: "my-app", detail: "npm test" };
describe("bannerFor: what it says", () => {
  it("a repeated name adds its folder to the meta line, as the core does", () => {
    expect(bannerFor({ ...perm, project: "billing", name: "pwsh", folder: "src\\api" }, "windows")!.meta).toBe("billing · pwsh (src\\api)");
    expect(bannerFor({ ...perm, project: "billing", name: "pwsh" }, "windows")!.meta).toBe("billing · pwsh");
  });
  it("a permission request names the session and the command and offers Allow and Deny where the OS can", () => {
    const b = bannerFor(perm, "windows")!;
    expect(b.title).toBe("api-server needs you");
    expect(b.body).toBe("Wants to run `npm test`");
    expect(b.meta).toBe("my-app · api-server");
    expect(bannerFor({ ...perm, project: undefined }, "windows")!.meta).toBe("api-server");
    expect(b).not.toHaveProperty("sessionNumber");
    expect(b.actions).toEqual(["Allow", "Deny"]);
    expect(bannerFor(perm, "mac")!.actions).toEqual(["Allow", "Deny"]);
    expect(bannerFor(perm, "linux")!.actions).toEqual(["Open"]);
  });
  it("a risky request shows only Review and never the command", () => {
    for (const os of ["windows", "mac", "linux"] as const) {
      const b = bannerFor({ ...perm, risky: true, detail: "rm -rf node_modules" }, os)!;
      expect(b.actions).toEqual(["Review"]);
      expect(`${b.title} ${b.body}`).not.toContain("rm -rf");
      expect(b.body).toBe("Needs a careful look.");
    }
  });
  it("a question says so and opens the session", () => {
    const b = bannerFor({ kind: "needs-question", name: "infra", project: "terraform" }, "windows")!;
    expect(b.body).toBe("Has a question");
    expect(b.actions).toEqual(["Open"]);
  });
  it("an error says why and when it resets", () => {
    const b = bannerFor({ kind: "error", name: "scratch", detail: "rate limit reached", resetsAt: "3:40 pm" }, "windows")!;
    expect(b.title).toBe("scratch stopped");
    expect(b.body).toBe("Stopped: rate limit reached. Resets at 3:40 pm.");
  });
});

describe("bannerFor: Allow only when the whole command is shown", () => {
  it("has a cap per system: 160 characters on Windows and Linux, 120 on macOS", () => {
    expect(BANNER_COMMAND_MAX).toEqual({ windows: 160, mac: 120, linux: 160 });
  });
  it("offers Allow and Deny only for a command that fits on one line", () => {
    expect(bannerFor({ ...perm, detail: "x".repeat(160) }, "windows")!.actions).toEqual(["Allow", "Deny"]);
    expect(bannerFor({ ...perm, detail: "x".repeat(120) }, "mac")!.actions).toEqual(["Allow", "Deny"]);
  });
  it("offers only Open for a command over the cap, so a cut-short command cannot be allowed", () => {
    const b = bannerFor({ ...perm, detail: "x".repeat(161) }, "windows")!;
    expect(b.actions).toEqual(["Open"]);
    expect(b.body).not.toContain("xxxxx");
  });
  it("a 121-character command is over the cap on macOS and within it on Windows", () => {
    const cmd = "x".repeat(121);
    expect(bannerFor({ ...perm, detail: cmd }, "mac")!.actions).toEqual(["Open"]);
    expect(bannerFor({ ...perm, detail: cmd }, "mac")!.body).toBe("Wants to run a command.");
    expect(bannerFor({ ...perm, detail: cmd }, "windows")!.actions).toEqual(["Allow", "Deny"]);
  });
  it("Linux shows a command up to 160 characters in the body, with Open as the only action either way", () => {
    expect(bannerFor({ ...perm, detail: "x".repeat(160) }, "linux")!.body).toContain("xxxxx");
    expect(bannerFor({ ...perm, detail: "x".repeat(161) }, "linux")!.body).toBe("Wants to run a command.");
    expect(bannerFor({ ...perm, detail: "x".repeat(161) }, "linux")!.actions).toEqual(["Open"]);
  });
  it("offers only Open for a multi-line command", () => {
    expect(bannerFor({ ...perm, detail: "cd app\nrm file" }, "mac")!.actions).toEqual(["Open"]);
  });
  it("offers only Open when the command is not known", () => {
    expect(bannerFor({ ...perm, detail: undefined }, "windows")!.actions).toEqual(["Open"]);
  });
});

describe("bannerFor: when it stays quiet", () => {
  it("is silent while the window is focused", () => {
    expect(bannerFor({ ...perm, windowFocused: true }, "windows")).toBeNull();
  });
  it("never notifies for a stuck session or a finished subagent", () => {
    expect(bannerFor({ kind: "stuck", name: "a" }, "windows")).toBeNull();
    expect(bannerFor({ kind: "subagent-done", name: "a" }, "windows")).toBeNull();
  });
  it("says done only for a session that has been in the background for more than 30 seconds", () => {
    expect(DONE_MIN_BACKGROUND_MS).toBe(30_000);
    expect(bannerFor({ kind: "done", name: "docs", backgroundMs: 29_000 }, "windows")).toBeNull();
    expect(bannerFor({ kind: "done", name: "docs", backgroundMs: 31_000 }, "windows")!.title).toBe("docs is done");
  });
});

describe("bannerFor: what every banner promises", () => {
  it("is silent (StackADE plays its own sound), never raises the window, and focuses the session when clicked", () => {
    for (const os of ["windows", "mac", "linux"] as const) {
      const b = bannerFor(perm, os)!;
      expect(b.silent).toBe(true);
      expect(b.raisesWindow).toBe(false);
      expect(b.activation).toBe("focus-session");
    }
  });
  it("follows the copy rules", () => {
    const all = [bannerFor(perm, "windows")!, bannerFor({ ...perm, risky: true }, "windows")!, bannerFor({ kind: "error", name: "x", detail: "rate limit reached" }, "windows")!];
    for (const b of all) expect(`${b.title} ${b.body}`).not.toMatch(/!|successfully|oops|the ai/i);
  });
});

describe("batching and escalation", () => {
  const q: NotifyEvent = { kind: "needs-question", name: "infra" };
  const p2: NotifyEvent = { kind: "needs-permission", name: "billing", detail: "npm test" };
  it("folds several requests within 3 seconds into one banner", () => {
    const b = batchBanner([perm, q, p2], "windows")!;
    expect(b.title).toBe("3 terminals need you");
    expect(b.meta).toBe("3 terminals");
    expect(b.body).toBe("my-app · api-server, infra and billing");
    expect(b.actions).toEqual(["Open StackADE"]);
  });
  it("names each terminal by project and name, as everywhere else, with no number", () => {
    const b = batchBanner([perm, { ...q, project: "web", name: "web" }], "windows")!;
    expect(b.title).toBe("2 terminals need you");
    expect(b.body).toBe("my-app · api-server and web · web");
    expect(b.meta).toBe("2 terminals");
  });
  it("says done and stopped for a batch of only those", () => {
    const done = (name: string): NotifyEvent => ({ kind: "done", name, project: "web", backgroundMs: 60_000 });
    const stopped = (name: string): NotifyEvent => ({ kind: "error", name, project: "web", detail: "rate limit reached" });
    expect(batchBanner([done("a"), done("b")], "windows")!.title).toBe("2 terminals are done");
    expect(batchBanner([stopped("a"), stopped("b"), stopped("c")], "windows")!.title).toBe("3 terminals stopped");
    expect(batchBanner([done("a"), stopped("b")], "windows")!.title).toBe("2 terminals need you");
  });
  it("shows only Review when any of them is risky", () => {
    expect(batchBanner([perm, { ...p2, risky: true }], "windows")!.actions).toEqual(["Review"]);
  });
  it("is the ordinary banner for one event and nothing for none", () => {
    expect(batchBanner([perm], "windows")).toEqual(bannerFor(perm, "windows"));
    expect(batchBanner([], "windows")).toBeNull();
  });
  it("escalates once with the wait in minutes", () => {
    expect(escalationBanner({ ...perm, phrase: "Wants to Run Bash", waitedMs: 60_000 }, "windows").body).toBe("api-server has waited 1 min to run a command");
  });
  // #801: the reminder says what the core's does (crates/core/src/notify/copy.rs, `waits_for`), whichever the wait is.
  it.each([
    ["Wants to Run Bash", "to run a command"],
    ["Wants to Run PowerShell", "to run a command"],
    ["Wants to Run Command", "to run a command"],
    ["Wants to Run Subagent", "to run a subagent"],
    ["Wants to Edit File", "to edit a file"],
    ["Wants to Read File", "to read a file"],
    ["Wants to Search Files", "to search files"],
    ["Wants to Search the Web", "to search the web"],
    ["Wants to Fetch Web Page", "to fetch a web page"],
    ["Wants to Use a Tool", "to use a tool"],
    ["Wants to Use context7", "to use context7"],
    ["Needs Permission", "for permission"],
    ["Has a Plan to Approve", "for you to approve its plan"],
    ["Has a Plan to Start", "for you to start its plan"],
    ["Asks to Trust This Folder", "for you to trust this folder"],
    ["Hooks Need Review", "for you to review its hooks"],
    ["Needs Sign-In", "for you to sign in"],
    ["Waiting for You in the Terminal", "for an answer"],
    ["Has a Question", "for an answer"],
    ["", "for an answer"],
  ])("a wait on \"%s\" is reminded of %s", (phrase, waits) => {
    expect(escalationBanner({ ...perm, phrase, waitedMs: 60_000 }, "windows").body).toBe(`api-server has waited 1 min ${waits}`);
  });
  it("cuts a very long server name at 160 characters, and at a line break", () => {
    const body = (phrase: string) => escalationBanner({ ...perm, phrase, waitedMs: 60_000 }, "windows").body;
    expect(body(`Wants to Use ${"x".repeat(300)}`)).toBe(`api-server has waited 1 min to use ${"x".repeat(159)}…`);
    expect(body("Wants to Use one\ntwo")).toBe("api-server has waited 1 min to use one…");
  });
  it("an escalation never offers Allow or Deny: its body no longer shows the command", () => {
    for (const os of ["windows", "mac", "linux"] as const) {
      expect(escalationBanner({ ...perm, waitedMs: 120_000 }, os).actions).toEqual(["Open"]);
      expect(escalationBanner({ ...perm, risky: true, waitedMs: 120_000 }, os).actions).toEqual(["Review"]);
    }
  });
});

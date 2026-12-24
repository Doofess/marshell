import { describe, expect, it, vi } from "vitest";
import type { PermissionDecision } from "../../generated/PermissionDecision";
import type { ResumePlan } from "../../generated/ResumePlan";
import { ApiError } from "./client";
import { createSession, decide, recheckElevated, reopenSession, restartSession, resize, resumeSession, sendInput, setAllowInput, trustedSink, typeResume, typeText } from "./elevated";

const allow: PermissionDecision = { behavior: "allow", scope: "once", message: null };

describe("the window's trusted path", () => {
  it("elevated_rows_send_input_through_invoke_not_the_socket: input becomes the elevated_input command", async () => {
    const ask = vi.fn().mockResolvedValue(undefined);
    await sendInput("t1", "ls\r", ask);
    expect(ask).toHaveBeenCalledWith("elevated_input", { tabId: "t1", text: "ls\r" });
    await trustedSink("t2", ask).input("x");
    expect(ask).toHaveBeenLastCalledWith("elevated_input", { tabId: "t2", text: "x" });
  });

  it("resize_of_an_elevated_row_goes_through_invoke", async () => {
    const ask = vi.fn().mockResolvedValue(undefined);
    await resize("t1", 120, 30, ask);
    expect(ask).toHaveBeenCalledWith("elevated_resize", { tabId: "t1", cols: 120, rows: 30 });
    await trustedSink("t1", ask).resize(80, 24);
    expect(ask).toHaveBeenLastCalledWith("elevated_resize", { tabId: "t1", cols: 80, rows: 24 });
  });

  it("an_elevated_approval_answer_goes_through_invoke: decide becomes the elevated_decide command", async () => {
    const ask = vi.fn().mockResolvedValue(undefined);
    await decide("r1", allow, ask);
    expect(ask).toHaveBeenCalledWith("elevated_decide", { rid: "r1", decision: allow });
  });

  it("an_invoke_error_shows_the_core_copy: Tauri's string rejection becomes an Error with that sentence", async () => {
    const copy = "Not an administrator session.";
    await expect(sendInput("t1", "x", vi.fn().mockRejectedValue(copy))).rejects.toThrow(new Error(copy));
    await expect(resize("t1", 1, 1, vi.fn().mockRejectedValue(copy))).rejects.toThrow(new Error(copy));
    await expect(decide("r1", allow, vi.fn().mockRejectedValue(copy))).rejects.toThrow(new Error(copy));
  });

  it("types a prompt-line text through the window for an elevated row and through the API for any other", async () => {
    const ask = vi.fn().mockResolvedValue(undefined);
    const viaApi = vi.fn().mockResolvedValue(undefined);
    await typeText("t1", "fix it", true, viaApi, ask);
    expect(ask).toHaveBeenCalledWith("elevated_input", { tabId: "t1", text: "fix it" });
    expect(viaApi).not.toHaveBeenCalled();
    await typeText("t1", "fix it", false, viaApi, ask);
    expect(viaApi).toHaveBeenCalledTimes(1);
    expect(ask).toHaveBeenCalledTimes(1);
  });

  it("keeps the no-Enter rule for an elevated row", async () => {
    const ask = vi.fn();
    await expect(typeText("t1", "a\nb", true, vi.fn(), ask)).rejects.toThrow("The text can't contain a line break.");
    expect(ask).not.toHaveBeenCalled();
  });

  const size = { cols: 100, rows: 30 };
  const started = { tab_id: "t9" };

  it("creates an administrator session through elevated_create and any other through the API", async () => {
    const ask = vi.fn().mockResolvedValue(started);
    const viaApi = vi.fn().mockResolvedValue(started);
    const req = { cols: 80, rows: 24, elevated: true };
    expect(await createSession(req, viaApi, ask)).toEqual(started);
    expect(ask).toHaveBeenCalledWith("elevated_create", { req });
    expect(viaApi).not.toHaveBeenCalled();
    await createSession({ ...req, elevated: false }, viaApi, ask);
    expect(viaApi).toHaveBeenCalledTimes(1);
    expect(ask).toHaveBeenCalledTimes(1);
  });

  it("a refused administrator create rejects with an ApiError carrying the core sentence", async () => {
    const copy = "Administrator rights were declined. Nothing was started.";
    const err = await createSession({ cols: 1, rows: 1, elevated: true }, vi.fn(), vi.fn().mockRejectedValue(copy)).catch((e: unknown) => e);
    expect(err).toBeInstanceOf(ApiError);
    expect((err as ApiError).message).toBe(copy);
  });

  it("resumes and restarts an administrator row through the window, the core's refusal coming back as a reason", async () => {
    const ask = vi.fn().mockResolvedValue(started);
    const viaApi = vi.fn().mockResolvedValue({ ok: true });
    expect(await resumeSession(true, "t1", size, viaApi, ask)).toEqual({ ok: true });
    expect(ask).toHaveBeenLastCalledWith("elevated_resume", { tabId: "t1", ...size });
    expect(await restartSession(true, "t1", "bypass", size, viaApi, ask)).toEqual({ ok: true });
    expect(ask).toHaveBeenLastCalledWith("elevated_restart", { tabId: "t1", req: { mode: "bypass", ...size } });
    expect(viaApi).not.toHaveBeenCalled();
    const refused = vi.fn().mockRejectedValue("Administrator rights were declined. Nothing was started.");
    expect(await resumeSession(true, "t1", size, viaApi, refused)).toEqual({
      ok: false,
      reason: "Administrator rights were declined. Nothing was started.",
    });
  });

  it("resumes and restarts any other row through the API", async () => {
    const ask = vi.fn();
    const viaApi = vi.fn().mockResolvedValue({ ok: true });
    await resumeSession(false, "t1", size, viaApi, ask);
    await restartSession(false, "t1", "plan", size, viaApi, ask);
    expect(viaApi).toHaveBeenCalledTimes(2);
    expect(ask).not.toHaveBeenCalled();
  });

  const plan: ResumePlan = { start: { kind: "harness", harness: "claude", command: "claude --resume a1", form: "by_id" }, directory: "C:\\dev\\billing" };

  it("sends what the Resume bar showed, untouched, with an administrator row's Resume and Restart", async () => {
    const ask = vi.fn().mockResolvedValue(started);
    await resumeSession(true, "t1", size, vi.fn(), ask, plan);
    expect(ask).toHaveBeenLastCalledWith("elevated_resume", { tabId: "t1", ...size, shown: plan });
    await restartSession(true, "t1", "manual", size, vi.fn(), ask, plan);
    expect(ask).toHaveBeenLastCalledWith("elevated_restart", { tabId: "t1", req: { mode: "manual", ...size, shown: plan } });
    // A plan with no mode sends none.
    await restartSession(true, "t1", undefined, size, vi.fn(), ask, plan);
    expect(ask.mock.lastCall![1]).toEqual({ tabId: "t1", req: { ...size, shown: plan } });
    expect("mode" in (ask.mock.lastCall![1] as { req: object }).req).toBe(false);
  });

  it("types the Resume line through the window's command, and keeps a refusal's kind and the core's sentence", async () => {
    const types: ResumePlan = { start: { kind: "types", harness: "claude", line: "claude --resume a1" } };
    const ask = vi.fn().mockResolvedValue(undefined);
    expect(await typeResume("t1", types, ask)).toEqual({ ok: true });
    expect(ask).toHaveBeenCalledWith("type_resume", { tabId: "t1", shown: types });
    const refusal = { kind: "failed", message: "Marshell failed before it typed anything, so nothing was typed." };
    expect(await typeResume("t1", types, vi.fn().mockRejectedValue(refusal))).toEqual({ ok: false, kind: "failed", reason: refusal.message });
    // A command that never reached the core is no refusal of its own: its text is shown, and it is no kind to branch on.
    expect(await typeResume("t1", types, vi.fn().mockRejectedValue("not allowed"))).toEqual({ ok: false, reason: "not allowed" });
  });

  it("sets Allow Marshell to Input through the window's command, answering the saved value or the core's sentence", async () => {
    const ask = vi.fn().mockResolvedValue(true);
    expect(await setAllowInput(true, ask)).toBe(true);
    expect(ask).toHaveBeenCalledWith("set_allow_input", { on: true });
    await expect(setAllowInput(false, vi.fn().mockRejectedValue("Marshell's core isn't running."))).rejects.toThrow("Marshell's core isn't running.");
  });

  it("checks an administrator tab again through the window, the fresh plan or the core's sentence coming back", async () => {
    const ask = vi.fn().mockResolvedValue(plan);
    expect(await recheckElevated("t1", ask)).toEqual({ ok: true, plan });
    expect(ask).toHaveBeenCalledWith("elevated_recheck", { tabId: "t1" });
    expect(await recheckElevated("t1", vi.fn().mockRejectedValue("It is already running."))).toEqual({ ok: false, reason: "It is already running." });
  });

  it("reopens through the API, and through the window when the API says the row runs as administrator", async () => {
    const ask = vi.fn().mockResolvedValue(started);
    const ok = vi.fn().mockResolvedValue(started);
    await reopenSession("t1", ok, ask);
    expect(ok).toHaveBeenCalledTimes(1);
    expect(ask).not.toHaveBeenCalled();
    const refused = vi.fn().mockRejectedValue(new ApiError(409, "This session runs as administrator, so only Marshell's own window can start it."));
    await reopenSession("t1", refused, ask);
    expect(ask).toHaveBeenCalledWith("elevated_reopen", { tabId: "t1" });
    await reopenSession(undefined, refused, ask);
    expect(ask).toHaveBeenLastCalledWith("elevated_reopen", { tabId: null });
    // Any other failure stays the API's.
    const gone = vi.fn().mockRejectedValue(new ApiError(404, "Nothing to reopen."));
    await expect(reopenSession(undefined, gone, ask)).rejects.toThrow("Nothing to reopen.");
  });
});

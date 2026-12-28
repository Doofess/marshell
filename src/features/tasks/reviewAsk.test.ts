import { describe, expect, it, vi } from "vitest";
import type { SessionInfo } from "../../generated/SessionInfo";
import { ApiError } from "../../lib/api/client";
import { trustedSink } from "../../lib/api/elevated";
import { askAgentNotice, askAgentText } from "./reviewAsk";

const info = (patch: Partial<SessionInfo> = {}): SessionInfo => ({
  tab_id: "t1",
  name: "Shell",
  agent: null,
  profile_id: "pwsh",
  cwd: "C:\\dev\\my-app",
  project: "C:\\dev\\my-app",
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
  ...patch,
});

const setup = () => ({ ask: vi.fn().mockResolvedValue(undefined), viaApi: vi.fn().mockResolvedValue(undefined) });

describe("askAgentText: the review sheet's Ask <agent> to fix them", () => {
  it("an_administrator_tab_running_a_recognised_harness_is_never_typed_into: nothing goes through elevated_input, and #464's sentence is the reason", async () => {
    const { ask, viaApi } = setup();
    const grok = info({ elevated: true, agent: "claude", harness: "grok" });
    await expect(askAgentText(grok, "t1", "fix it", viaApi, ask)).rejects.toThrow("StackADE can't tell when it is safe to type into Grok Build, so it types nothing there.");
    expect(ask).not.toHaveBeenCalled();
    expect(viaApi).not.toHaveBeenCalled();
  });

  it("the_sentence_names_the_harness_running_now: Cursor CLI, not the harness the tab was launched as", async () => {
    const { ask, viaApi } = setup();
    await expect(askAgentText(info({ elevated: true, agent: "codex", harness: "cursor" }), "t1", "fix it", viaApi, ask)).rejects.toThrow("safe to type into Cursor CLI,");
    expect(ask).not.toHaveBeenCalled();
  });

  it("a_supported_harness_in_an_administrator_tab_is_typed_into: elevated_input, marked as StackADE's own text", async () => {
    const { ask, viaApi } = setup();
    for (const harness of ["claude", "codex", "antigravity"]) {
      ask.mockClear();
      await askAgentText(info({ elevated: true, agent: harness, harness }), "t1", "fix it", viaApi, ask);
      expect(ask).toHaveBeenCalledWith("elevated_input", { tabId: "t1", text: "fix it", ownText: true });
    }
    expect(viaApi).not.toHaveBeenCalled();
  });

  it("an_administrator_tab_whose_row_names_no_harness_yet_is_typed_into_as_before", async () => {
    const { ask, viaApi } = setup();
    await askAgentText(info({ elevated: true, agent: "claude" }), "t1", "fix it", viaApi, ask);
    expect(ask).toHaveBeenCalledWith("elevated_input", { tabId: "t1", text: "fix it", ownText: true });
    expect(viaApi).not.toHaveBeenCalled();
  });

  it("any_other_tab_goes_to_the_api_as_before, which keeps the core's own refusal for a recognised harness", async () => {
    const { ask, viaApi } = setup();
    await askAgentText(info({ agent: "claude", harness: "claude" }), "t1", "fix it", viaApi, ask);
    await askAgentText(info({ harness: "grok" }), "t1", "fix it", viaApi, ask);
    await askAgentText(undefined, "t1", "fix it", viaApi, ask);
    expect(viaApi).toHaveBeenCalledTimes(3);
    expect(ask).not.toHaveBeenCalled();
  });

  it("the_no_line_break_rule_holds_for_an_administrator_tab", async () => {
    const { ask, viaApi } = setup();
    await expect(askAgentText(info({ elevated: true, harness: "claude" }), "t1", "a\nb", viaApi, ask)).rejects.toThrow("The text can't contain a line break.");
    expect(ask).not.toHaveBeenCalled();
  });

  it("the_person's_own_keys_in_an_administrator_tab_running_a_recognised_harness_still_reach_it: the sink is not gated", async () => {
    const ask = vi.fn().mockResolvedValue(undefined);
    await trustedSink("t1", ask).input("1");
    expect(ask).toHaveBeenCalledWith("elevated_input", { tabId: "t1", text: "1" });
  });
});

describe("askAgentNotice: what is said when nothing was typed", () => {
  const failure = (run: Promise<void>) => run.then(() => expect.fail("it was typed"), (e: unknown) => e);

  it("an_open_question_reads_the_same_on_both_paths: the API's 409 and the window's own refusal of an administrator tab", async () => {
    const api = await failure(askAgentText(info({ harness: "claude" }), "t1", "fix it", () => Promise.reject(new ApiError(409, '{"reason":"waiting"}')), vi.fn()));
    const door = await failure(askAgentText(info({ elevated: true, harness: "claude" }), "t1", "fix it", vi.fn(), vi.fn().mockRejectedValue("waiting")));
    for (const e of [api, door]) expect(askAgentNotice(e, "Claude Code")).toBe("Claude Code is waiting for an answer, so nothing was typed.");
  });

  it("names a harness that isn't ready", () => {
    expect(askAgentNotice(new ApiError(409, '{"reason":"not_ready"}'), "Codex")).toBe("Codex isn't ready yet, so nothing was typed.");
  });

  it("any other failure keeps its sentence, and never shows the JSON around one", async () => {
    expect(askAgentNotice(new ApiError(409, '{"reason":"It is paused."}'), "Codex")).toBe("Couldn't type that into the agent's terminal: It is paused.");
    const gone = await failure(askAgentText(info({ elevated: true, harness: "claude" }), "t1", "fix it", vi.fn(), vi.fn().mockRejectedValue("No such terminal.")));
    expect(askAgentNotice(gone, "Claude Code")).toBe("Couldn't type that into the agent's terminal: No such terminal.");
    expect(askAgentNotice(new Error("boom"), "Codex")).toBe("Couldn't type that into the agent's terminal: boom");
  });
});

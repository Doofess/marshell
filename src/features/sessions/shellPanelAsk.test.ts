import { describe, expect, it } from "vitest";
import { shellPanelAsk } from "./shellPanelAsk";

const focused = { tab_id: "t1", cwd: "C:\\work" };

describe("shellPanelAsk", () => {
  it("not ready asks nothing", () => {
    expect(shellPanelAsk({ ready: false, sessions: 0, focused: undefined })).toBeNull();
    expect(shellPanelAsk({ ready: false, sessions: 2, focused })).toBeNull();
  });
  it("a hidden panel still asks", () => {
    expect(shellPanelAsk({ ready: true, sessions: 0, focused: undefined })).toEqual({ cwd: null });
  });
  it("a focused tab gives its folder and its id", () => {
    expect(shellPanelAsk({ ready: true, sessions: 2, focused })).toEqual({ cwd: "C:\\work", tabId: "t1" });
  });
  it("no session gives the default folder", () => {
    expect(shellPanelAsk({ ready: true, sessions: 0, focused: undefined })).toEqual({ cwd: null });
  });
  it("sessions with none focused waits", () => {
    expect(shellPanelAsk({ ready: true, sessions: 2, focused: undefined })).toBeNull();
  });
});

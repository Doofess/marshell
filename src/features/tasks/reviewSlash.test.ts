import { describe, expect, it, vi } from "vitest";
import type { GithubReply } from "../../generated/GithubReply";
import { readReply } from "./reviewSlash";

const reply = { kind: "ready" } as GithubReply;

describe("readReply", () => {
  it("asks for the tab's reply without making GitHub answer afresh, so opening the sheet costs no extra ask", async () => {
    const read = vi.fn(async () => reply);
    await expect(readReply("tab1", read)).resolves.toBe(reply);
    expect(read).toHaveBeenCalledWith("tab1", false);
  });
  it("answers null when the core cannot say, which counts as not signed in", async () => {
    await expect(readReply("tab1", async () => Promise.reject(new Error("gone")))).resolves.toBeNull();
  });
});

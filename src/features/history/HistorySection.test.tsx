import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { HistorySettingsView } from "./HistorySection";

const none = () => {};
const view = (on: boolean | null, error: string | null = null) => renderToStaticMarkup(<HistorySettingsView on={on} error={error} onChange={none} />);

describe("HistorySettingsView", () => {
  it("draws no dialog shell, title or Close button: the Settings page owns them", () => {
    const h = view(true);
    expect(h).not.toContain('role="dialog"');
    expect(h).not.toMatch(/<h[12]/);
    expect(h).not.toContain("History settings");
    expect(h).not.toContain(">Close</button>");
  });
  it("has the switch and the hint, word for word", () => {
    const h = view(true);
    expect(h).toContain('<span class="switch__text">Copy conversations run outside Marshell</span>');
    expect(h).toContain("Marshell reads the conversation folders of Claude Code, Codex, Qwen Code and Copilot CLI and keeps its own copy of each conversation. It never changes their files. Conversations run in a Marshell terminal are kept whether this is on or off.");
    expect(h).not.toContain("Marshell tab");
  });
  it("shows the switch checked or not from the setting", () => {
    expect(view(true)).toMatch(/<input[^>]*role="switch"[^>]*checked=""/);
    expect(view(false)).not.toMatch(/<input[^>]*role="switch"[^>]*checked=""/);
  });
  it("shows no switch until the setting has been read", () => {
    expect(view(null)).not.toContain('role="switch"');
  });
  it("shows the Storage section under the switch, and none before the setting is read", () => {
    const h = view(true);
    expect(h.indexOf('role="switch"')).toBeGreaterThan(-1);
    expect(h.indexOf(">Storage</h3>")).toBeGreaterThan(h.indexOf('role="switch"'));
    expect(view(null)).not.toContain(">Storage</h3>");
  });
});

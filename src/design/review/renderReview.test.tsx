import { describe, expect, it, vi } from "vitest";
import { renderReview } from "./renderReview";

// The Colours story parses the CSS it imports with ?raw, which Vitest hands over as empty strings, so it is stubbed here;
// the real page is built and checked by `pnpm review:build`.
vi.mock("../Colours.stories", () => ({ default: { title: "Design / Colours" }, Palette: { render: () => null } }));

// Each test renders whole review pages: well under a second locally, but past the 5 s default on a busy Windows CI runner.
vi.setConfig({ testTimeout: 30_000 });

describe("renderReview", () => {
  it("is cumulative: 2a contains batch 1 and the approve card", () => {
    const html = renderReview("2a");
    expect(html).toContain('id="sidebar-session-rows"');
    expect(html).toContain('id="approve-card"');
  });
  it("batch 1 alone has no approve card", () => {
    expect(renderReview("1")).not.toContain('id="approve-card"');
  });
  it("renders every approve card story", () => {
    const html = renderReview("2a");
    for (const name of ["Safe bash", "Risky bash", "Edit with diff", "Write new file", "Mcp tool", "Long command", "Question card", "After decision", "Answered in terminal", "Released on timeout"])
      expect(html, name).toContain(name);
  });
});

describe("renderReview 2b", () => {
  it("adds the lane and the main window to the approve card and batch 1", () => {
    const html = renderReview("2b");
    expect(html).toContain('id="approve-card"');
    expect(html).toContain('id="needs-you-lane"');
    expect(html).toContain('id="main-window"');
  });
  it("renders every window story", () => {
    const html = renderReview("2b");
    for (const name of ["Five agents", "Focus mode", "Collapsed rail", "Auto collapse at 940", "Minimum window 720", "Drawer pushes", "Drawer overlays", "Light terminal in dark app"])
      expect(html, name).toContain(name);
  });
  it("leaves terminals as empty labelled hosts for the page script", () => {
    expect(renderReview("2b")).toContain('class="scripted-terminal"');
  });
});

describe("renderReview 3a to 3c", () => {
  it("is cumulative: 3a keeps everything up to 2c", () => {
    const html = renderReview("3a");
    expect(html).toContain('id="launcher"');
    expect(html).toContain('id="command-palette"');
  });
  it("accepts 3b and 3c", () => {
    expect(() => renderReview("3b")).not.toThrow();
    expect(() => renderReview("3c")).not.toThrow();
  });
});

describe("renderReview 3a content", () => {
  it("renders onboarding and the empty states", () => {
    const html = renderReview("3a");
    expect(html).toContain('id="onboarding"');
    expect(html).toContain('id="empty-states"');
    for (const name of ["Detected all", "Consent claude diff open", "Notifications blocked", "First terminal"]) expect(html, name).toContain(name);
  });
});

describe("renderReview 3b content", () => {
  it("renders the Instructions sheet and the settings page", () => {
    const html = renderReview("3b");
    expect(html).toContain('id="instructions-sheet"');
    expect(html).toContain('class="instructions-sheet"');
    expect(html).toContain('id="settings"');
    for (const name of ["Copies to update", "Changed since", "Reviewing change", "Unparsable file", "Conflict", "Managed locked", "Raw mode with error"]) expect(html, name).toContain(name);
  });
  it("keeps sub-review A below it", () => {
    expect(renderReview("3b")).toContain('id="onboarding"');
  });
});

describe("renderReview ids", () => {
  it("never repeats an element id across stories, so labels and radio groups stay with their own story", () => {
    const html = renderReview("3b");
    const ids = [...html.matchAll(/\sid="([^"]+)"/g)].map((m) => m[1]!);
    const dup = ids.filter((id, i) => ids.indexOf(id) !== i);
    expect([...new Set(dup)]).toEqual([]);
  });
});

describe("renderReview 3c content", () => {
  it("renders Departures, notifications and the tray", () => {
    const html = renderReview("3c");
    expect(html).toContain('id="departures"');
    expect(html).toContain('id="notifications"');
    expect(html).toContain('id="tray-and-icon"');
    for (const name of ["Twelve sessions", "Motion clip", "Motion filmstrip", "Windows risky", "Windows batched", "Icon sizes", "Tray menu windows"]) expect(html, name).toContain(name);
  });
  it("is cumulative", () => {
    expect(renderReview("3c")).toContain('id="settings"');
  });
  it("says harness where the page's own sentences name what runs in a terminal, never an agent CLI", () => {
    const html = renderReview("3c");
    expect(html).toContain("but it runs no harness");
    expect(html).toMatch(/Form and raw editing of each harness(&#x27;|')s settings/);
    expect(html).not.toContain("but it runs no agent CLI");
    expect(html).not.toMatch(/editing of each CLI/);
  });
  it("never repeats an element id on the whole 3c page", () => {
    const ids = [...renderReview("3c").matchAll(/\sid="([^"]+)"/g)].map((m) => m[1]!);
    expect([...new Set(ids.filter((id, i) => ids.indexOf(id) !== i))]).toEqual([]);
  });
});

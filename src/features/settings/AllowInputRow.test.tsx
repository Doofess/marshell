import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { SettingsSync } from "../appearance/settingsSync";
import { ALLOW_INPUT_HINT, ALLOW_INPUT_LABEL, AllowInputRow } from "./AllowInputRow";

const sync = (allowInput: boolean | null, readFailed = false) =>
  ({ allowInput, readFailed, subscribe: () => () => {}, load: vi.fn(), setAllowInput: vi.fn() }) as unknown as SettingsSync;

describe("AllowInputRow", () => {
  it("is a switch named Allow Marshell to Input, off unless it was turned on, described by the one line on what it allows", () => {
    expect(ALLOW_INPUT_LABEL).toBe("Allow Marshell to Input");
    expect(ALLOW_INPUT_HINT).toBe("Marshell may type a resume command at a tab's shell prompt and run it when you press Resume, instead of restarting the tab.");
    const off = renderToStaticMarkup(<AllowInputRow sync={sync(false)} />);
    const box = off.match(/<input[^>]*role="switch"[^>]*>/)![0];
    expect(box).not.toContain("checked");
    const describedBy = box.match(/aria-describedby="([^"]+)"/)![1]!;
    expect(off).toContain(`id="${describedBy}" class="switch__reason">${ALLOW_INPUT_HINT.replace("'", "&#x27;")}`);
    expect(off).toContain(ALLOW_INPUT_LABEL);
    expect(renderToStaticMarkup(<AllowInputRow sync={sync(true)} />)).toMatch(/<input[^>]*role="switch"[^>]*checked=""/);
  });

  it("shows no switch for a value not read yet, and says when the settings can't be read", () => {
    expect(renderToStaticMarkup(<AllowInputRow sync={sync(null)} />)).not.toContain('role="switch"');
    const failed = renderToStaticMarkup(<AllowInputRow sync={sync(null, true)} />);
    expect(failed).not.toContain('role="switch"');
    expect(failed).toContain("Couldn&#x27;t read your settings.");
  });
});

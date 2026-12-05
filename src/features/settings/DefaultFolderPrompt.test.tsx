import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { DefaultFolderPromptView, promptAnswer, promptState, refetchesChoice } from "./DefaultFolderPrompt";

const none = () => {};
const view = (props: Partial<Parameters<typeof DefaultFolderPromptView>[0]> = {}) =>
  renderToStaticMarkup(<DefaultFolderPromptView path="C:\Marshell" unwritable={false} busy={false} error={null} onChoose={none} onSkip={none} onDismiss={none} {...props} />);
const buttons = (h: string) => [...h.matchAll(/<button[^>]*>([^<]*)<\/button>/g)].map((m) => m[1]);

describe("DefaultFolderPromptView", () => {
  it("names the folder Marshell couldn't make and where terminals start meanwhile", () => {
    const h = view();
    expect(h).toContain("Marshell couldn&#x27;t make C:\\Marshell");
    expect(h).toContain("New terminals start in your home folder until you choose a folder.");
  });
  it("says so when the core has no folder to name", () => {
    expect(view({ path: null })).toContain("Marshell couldn&#x27;t make its own folder");
  });
  it("says a folder that is there can't be written to, rather than that it couldn't be made", () => {
    const h = view({ unwritable: true });
    expect(h).toContain("Marshell can&#x27;t write to C:\\Marshell.");
    expect(h).not.toContain("couldn&#x27;t make");
    expect(h).toContain("New terminals start in your home folder until you choose a folder.");
  });
  it("offers Choose folder first, as the default, then Not now", () => {
    const h = view();
    expect(buttons(h)).toEqual(["Choose folder…", "Not now"]);
    expect(h.match(/<button[^>]*data-default[^>]*>Choose folder…</)).not.toBeNull();
    expect(h.match(/<button[^>]*data-default[^>]*>Not now</)).toBeNull();
  });
  it("is a modal dialog named by its title and described by the sentence", () => {
    const h = view();
    const dialog = h.match(/<div[^>]*role="dialog"[^>]*>/)![0];
    expect(dialog).toContain('aria-modal="true"');
    const named = dialog.match(/aria-labelledby="([^"]+)"/)![1];
    const described = dialog.match(/aria-describedby="([^"]+)"/)![1];
    expect(h).toMatch(new RegExp(`<h2[^>]*id="${named}"[^>]*>Choose a folder for new terminals<`));
    expect(h).toMatch(new RegExp(`<p[^>]*id="${described}"[^>]*>Marshell couldn`));
  });
  it("keeps both buttons in the tab order but off while a choice is being saved", () => {
    expect(view({ busy: true }).match(/<button[^>]*aria-disabled="true"/g)).toHaveLength(2);
    expect(view().match(/aria-disabled/g)).toBeNull();
  });
  it("shows a failed save as a sentence that can take focus", () => {
    const h = view({ error: "That folder isn't there." });
    expect(h).toMatch(/<p[^>]*tabindex="-1"[^>]*data-focus=""[^>]*>That folder isn&#x27;t there\.<\/p>/);
    expect(view().match(/data-focus/g)).toBeNull();
  });
});

describe("promptAnswer", () => {
  it("saves a picked folder as the default folder and marks the question answered", async () => {
    const saved: (string | null)[] = [];
    const out = await promptAnswer(async () => "D:\\Work", async (dir) => void saved.push(dir), "C:\\Marshell");
    expect(saved).toEqual(["D:\\Work"]);
    expect(out).toBe("D:\\Work");
  });
  it("asks the picker to open at the folder that failed", async () => {
    let start: string | null = "unset";
    await promptAnswer(async (s) => ((start = s), null), async () => {}, "C:\\Marshell");
    expect(start).toBe("C:\\Marshell");
  });
  it("saves nothing and answers null when the picker is cancelled, so the caller only marks the question answered", async () => {
    const saved: (string | null)[] = [];
    const out = await promptAnswer(async () => null, async (dir) => void saved.push(dir), null);
    expect(saved).toEqual([]);
    expect(out).toBeNull();
  });
});

describe("promptState", () => {
  const found = { path: "C:\\Marshell", unwritable: false };
  it("is unknown until the core has answered", () => {
    expect(promptState(undefined, false)).toBe("unknown");
  });
  it("shows only when the core asks for a choice, and stays done when it never asks or the question failed to load", () => {
    expect(promptState(found, false)).toBe("showing");
    expect(promptState(null, false)).toBe("done");
  });
  // Esc and a click outside close it for this run only: nothing is saved, so the next start asks again.
  it("is done for this run once it is dismissed", () => {
    expect(promptState(found, true)).toBe("done");
  });
});

describe("refetchesChoice", () => {
  it("asks the core again after a save that clears the chosen folder, whose own folder may not work", () => {
    expect(refetchesChoice("D:\\Work", null)).toBe(true);
  });
  it("does not for a save that keeps or sets a folder", () => {
    expect(refetchesChoice("D:\\Work", "D:\\Work")).toBe(false);
    expect(refetchesChoice(null, "D:\\Work")).toBe(false);
    expect(refetchesChoice(null, null)).toBe(false);
  });
});

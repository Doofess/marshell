import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ConfigPreview } from "../../generated/ConfigPreview";
import type { DocSave } from "../../generated/DocSave";
import type { Endpoint } from "../../generated/Endpoint";
import type { LibraryDoc } from "../../generated/LibraryDoc";
import type { LibraryView } from "../../generated/LibraryView";
import { elements, mountHook } from "../../test/hooks";
import { EDITOR_DEFAULTS } from "../editor/editorPrefs";
import { CopiesReview } from "./CopiesReview";
import { COPIES_PREVIEW } from "./fixtures";
import { InstructionsPage } from "./InstructionsPage";
import { LiveInstructions } from "./LiveInstructions";

vi.mock("react", async () => ({ ...(await vi.importActual<object>("react")), ...(await import("../../test/hooks")).hooks }));
vi.mock("../../lib/useDialogFocus", () => ({ useDialogFocus: () => {} }));
vi.mock("../browser/pageCover", () => ({ useCoverPage: () => {} }));
vi.mock("../../lib/api/projects", () => ({ projects: { list: async () => [] } }));

/** A stand-in for the core: what the library holds, and why it refuses (null: it doesn't). */
const core = vi.hoisted(() => ({ view: null as unknown, preview: null as unknown, refusal: null as string | null, applyRefusal: "", saves: [] as unknown[] }));
vi.mock("../../lib/api/instructions", () => {
  const plan = async () => {
    if (core.refusal !== null) throw new Error(core.refusal);
    return core.preview;
  };
  return {
    libraryView: async () => core.view,
    reviewCopies: plan,
    previewDelete: plan,
    previewCopyFix: plan,
    saveDoc: async (_ep: unknown, req: unknown) => {
      core.saves.push(req);
      return { ok: false, conflict: false, message: core.refusal };
    },
  };
});
vi.mock("../../lib/api/agents", () => ({
  applyPreview: async () => ({ ok: false, conflict: core.applyRefusal === "", message: core.applyRefusal }),
  undoSnapshot: async () => ({ ok: false, message: "" }),
}));

const UNREAD = "StackADE can't read your instructions folder: access to it is denied. The copies made from its docs stay as they are.";
const HELD = "another program holds security.md.";
const security: LibraryDoc = { name: "security", scope: "user", path: "~/security.md", description: "d", clis: ["claude"], globs: [], enabled: true, body: "text\n", hash: "h1" };
const readable: LibraryView = { user_docs: [{ doc: security, rows: [] }], project_docs: [], user_orphans: [], project_orphans: [], out_of_date: 1, changed_outside: 0, found: ["claude"] };
const unread: LibraryView = { ...readable, user_note: UNREAD, user_docs: [], out_of_date: 0 };

/** One object for every render, as the app's is: a new one would read the library again. */
const ENDPOINT = { platform: "windows" } as unknown as Endpoint;
const settle =() => new Promise((resolve) => setTimeout(resolve, 0));

/** The page over the stand-in, with security open. */
async function openPage() {
  const said: string[] = [];
  const announce = (text: string) => void said.push(text);
  const onClose = () => {};
  const h = mountHook(() => LiveInstructions({ endpoint: ENDPOINT, folder: undefined, prefs: EDITOR_DEFAULTS, announce, onClose }));
  const find = (type: unknown) => elements(h.current).find((e) => e.type === type)?.props;
  const page = (): Parameters<typeof InstructionsPage>[0] => find(InstructionsPage);
  const act = async (press: () => void) => {
    press();
    await settle();
    h.flush();
  };
  await act(() => {});
  await act(() => page().onOpen("user", "security"));
  return { said, page, act, sheet: (): Parameters<typeof CopiesReview>[0] | undefined => find(CopiesReview) };
}

beforeEach(() => {
  Object.assign(core, { view: readable, preview: COPIES_PREVIEW satisfies ConfigPreview, refusal: null, applyRefusal: "", saves: [] });
});

// #848: the reason was only read out.
describe("a refused change", () => {
  const line = `Couldn't prepare the change: ${HELD}`;
  it.each([
    ["Delete…", (p: Parameters<typeof InstructionsPage>[0]) => p.onDelete()],
    ["Review", (p: Parameters<typeof InstructionsPage>[0]) => p.onReview()],
    ["a copy's fix", (p: Parameters<typeof InstructionsPage>[0]) => p.onCopyFix({ cli: "claude", state: "changed_outside", notes: [], fixes: true }, false)],
  ])("of %s shows its reason on the page and reads it out once", async (_name, press) => {
    core.refusal = HELD;
    const t = await openPage();
    expect(t.page().refused).toBeNull();
    await t.act(() => press(t.page()));
    expect(t.page().refused).toBe(line);
    expect(t.said).toEqual([line]);
    await t.act(() => t.page().onCheckAgain());
    expect(t.page().refused).toBeNull();
  });
  it("by Reload shows in the sheet, which covers the page's line", async () => {
    const t = await openPage();
    await t.act(() => t.page().onDelete());
    await t.act(() => t.sheet()!.onApply());
    expect(t.sheet()).toMatchObject({ conflict: true, refused: null });
    core.refusal = HELD;
    await t.act(() => t.sheet()!.onReload());
    expect(t.sheet()).toMatchObject({ conflict: true, refused: line });
    expect(t.page().refused).toBeNull();
    await t.act(() => t.sheet()!.onCancel());
    expect(t.page().refused).toBe(line);
  });
  it("by Apply closes the sheet and shows its reason on the page", async () => {
    core.applyRefusal = UNREAD;
    const t = await openPage();
    await t.act(() => t.page().onDelete());
    await t.act(() => t.sheet()!.onApply());
    expect(t.sheet()).toBeUndefined();
    expect(t.page().refused).toBe(UNREAD);
    expect(t.said).toEqual([UNREAD]);
  });
});

describe("an open file whose folder can't be read any more (#848)", () => {
  it("keeps its edits under the reason, read out once, and Save sends the edit it is", async () => {
    const t = await openPage();
    await t.act(() => t.page().onDraft({ ...t.page().draft!, body: "typed\n" }));
    core.view = unread;
    core.refusal = UNREAD;
    await t.act(() => t.page().onCheckAgain());
    await t.act(() => t.page().onCheckAgain());
    expect(t.page()).toMatchObject({ unread: UNREAD, gone: null, draft: { body: "typed\n" } });
    expect(t.said).toEqual([UNREAD]);
    await t.act(() => t.page().onSave());
    expect(core.saves as DocSave[]).toMatchObject([{ name: "security", old_name: "security", expected_hash: "h1", body: "typed\n" }]);
    expect(t.page().errors).toEqual({ save: UNREAD });
    core.view = readable;
    await t.act(() => t.page().onCheckAgain());
    expect(t.page()).toMatchObject({ unread: null, gone: null, errors: {}, draft: { body: "typed\n" } });
  });
  it("reads out that the file is gone when that is what the folder then shows", async () => {
    const t = await openPage();
    await t.act(() => t.page().onDraft({ ...t.page().draft!, body: "typed\n" }));
    core.view = unread;
    await t.act(() => t.page().onCheckAgain());
    core.view = { ...readable, user_docs: [] };
    await t.act(() => t.page().onCheckAgain());
    expect(t.said).toEqual([UNREAD, "security's file is no longer there. Your edits are still here, and Save writes the file again."]);
  });
});

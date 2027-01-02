import { readFileSync } from "node:fs";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { CopyRow } from "../../generated/CopyRow";
import type { DocView } from "../../generated/DocView";
import type { LibraryView } from "../../generated/LibraryView";
import { EDITOR_DEFAULTS } from "../editor/editorPrefs";
import { CopiesReview } from "./CopiesReview";
import { COPIES_PREVIEW } from "./fixtures";
import { InstructionsPage } from "./InstructionsPage";
import { type Draft, newDraft } from "./instructionsModel";

const noop = () => {};
const row = (over: Partial<CopyRow> = {}): CopyRow => ({ cli: "claude", path: ".claude/rules/stackade-style.md", state: "in_sync", notes: [], ...over });
const docView = (name: string, rows: CopyRow[] = [row()]): DocView => ({
  doc: { name, scope: "project", path: `docs/instructions/${name}.md`, description: "How we write", clis: ["claude", "codex"], globs: [], enabled: true, body: "Be brief.", hash: "abc" },
  rows,
});
const view = (over: Partial<LibraryView> = {}): LibraryView => ({ project: "C:\\dev\\app", user_docs: [], project_docs: [], user_orphans: [], project_orphans: [], out_of_date: 0, changed_outside: 0, found: ["claude"], ...over });
const draft = (over: Partial<Draft> = {}): Draft => ({ ...newDraft("project", []), name: "style", oldName: "style", ...over });

type Props = Parameters<typeof InstructionsPage>[0];
const page = (over: Partial<Props> = {}) =>
  renderToStaticMarkup(
    <InstructionsPage
      view={view()}
      projects={[{ path: "C:\\dev\\app", name: "app", branch: null, last_used_ms: 0 }]}
      project="C:\\dev\\app"
      open={null}
      draft={null}
      errors={{}}
      busy={false}
      status={null}
      prefs={EDITOR_DEFAULTS}
      appChord={() => false}
      textRev={0}
      onPickProject={noop}
      onOpen={noop}
      onNew={noop}
      onDraft={noop}
      onSave={noop}
      onDelete={noop}
      onReview={noop}
      onCopyFix={noop}
      onCheckAgain={noop}
      onClose={noop}
      editorRef={null}
      {...over}
    />,
  );
const opened = (d: Draft, rows: CopyRow[], over: Partial<Props> = {}) =>
  page({ view: view({ project_docs: [docView("style", rows)] }), open: { scope: d.scope, name: "style" }, draft: d, ...over });

const hintOf = (h: string) => /id="([^"]*-text-hint)"/.exec(h)?.[1];

const UNREAD = "StackADE can't read your instructions folder: access to it is denied. The copies made from its docs stay as they are.";
const PUT_BACK = "Put the doc&#x27;s text back";
const USE_COPY = "Use this copy&#x27;s text";

describe("InstructionsPage", () => {
  it("shows the bar's text and Review for 4 out-of-date copies, and no bar for 0 and 0", () => {
    const h = page({ view: view({ out_of_date: 4 }) });
    expect(h).toContain("4 copies are out of date");
    expect(h).toContain(">Review<");
    const none = page();
    expect(none).not.toContain(">Review<");
    expect(none).toContain("Check again");
    expect(none).toContain('aria-label="Close Instructions"');
  });
  it("says Copies updated with Undo after an apply", () => {
    const h = page({ status: { text: "Copies updated.", undo: noop } });
    expect(h).toContain("Copies updated.");
    expect(h).toContain(">Undo<");
  });
  it("says No docs yet. for an empty user list, and the no-project sentence", () => {
    const h = page({ project: null, projects: [], view: view({ project: undefined }) });
    expect(h).toContain("Every project");
    expect(h).toContain("No docs yet.");
    expect(h).toContain("New doc for every project");
    expect(h).toContain("No project yet. Open a terminal in a folder, or add one in Settings → Projects.");
  });
  it("lists docs as buttons with aria-current on the open one, and the project picker", () => {
    const h = opened(draft(), [row()]);
    expect(h).toMatch(/aria-current="true"[^>]*>style</);
    expect(h).toContain('aria-label="Project"');
    expect(h).toContain("New doc for this project");
  });
  it("renders a project_note and no New doc for this project", () => {
    const h = page({ view: view({ project_note: "Ubuntu is stopped." }) });
    expect(h).toContain("Ubuntu is stopped.");
    expect(h).not.toContain("New doc for this project");
  });
  // #848: the person's own folder is there and can't be read, so the page knows nothing about its docs.
  it("renders a user_note where a project's note shows, with no No docs yet. and no New doc beside it", () => {
    const h = page({ view: view({ user_note: UNREAD, project_docs: [docView("style")] }) });
    expect(h).toMatch(/Every project<\/h3><p class="doclist__note">StackADE can&#x27;t read your instructions folder: access to it is denied\. [^<]*<\/p><\/section>/);
    expect(h).not.toContain("No docs yet.");
    expect(h).not.toContain("New doc for every project");
    expect(h).toContain("New doc for this project");
  });
  it("offers a doc to pick or start only where a folder can be read", () => {
    const pick = "Pick a doc, or start a new one.";
    expect(page({ view: view({ user_note: UNREAD }) })).toContain(pick);
    expect(page({ view: view({ project_note: "Ubuntu is stopped." }) })).toContain(pick);
    expect(page({ view: view({ user_note: UNREAD, project_note: "Ubuntu is stopped." }) })).not.toContain(pick);
    expect(page({ view: view({ user_note: UNREAD, project: undefined }), project: null, projects: [] })).not.toContain(pick);
  });
  it("renders both fix buttons for a changed_outside row with fixes, and none for in_sync, an orphan, or a row without fixes", () => {
    const fix = opened(draft(), [row({ state: "changed_outside", fixes: true })]);
    expect(fix).toContain(PUT_BACK);
    expect(fix).toContain(USE_COPY);
    expect(fix).toContain("Takes the text, not the frontmatter.");
    for (const rows of [[row()], [row({ state: "changed_outside" })]]) {
      const h = opened(draft(), rows);
      expect(h).not.toContain(PUT_BACK);
      expect(h).not.toContain(USE_COPY);
    }
    const orphan = page({ view: view({ project_orphans: [row({ state: "changed_outside", fixes: true })] }) });
    expect(orphan).not.toContain(PUT_BACK);
  });
  it("renders Copies with no doc with an orphan", () => {
    expect(page({ view: view({ project_orphans: [row({ state: "taken" })] }) })).toContain("Copies with no doc");
    expect(page()).not.toContain("Copies with no doc");
  });
  it("shows a row's note", () => {
    const h = opened(draft(), [row({ cli: "antigravity", notes: ["Antigravity documents no limit."] })]);
    expect(h).toContain("Antigravity documents no limit.");
  });
  it("offers the three supported harnesses' boxes and none for Copilot CLI (#359) or Qwen Code (#360), recognised harnesses", () => {
    const h = opened(draft({ clis: ["claude"] }), []);
    const legend = h.indexOf("<legend>Harnesses</legend>");
    expect(legend).toBeGreaterThan(-1);
    const boxes = [...h.slice(legend, h.indexOf("</fieldset>", legend)).matchAll(/<input[^>]*type="checkbox"[^>]*><span[^>]*>([^<]*)</g)].map((m) => m[1]);
    expect(boxes).toEqual(["Claude Code", "Codex", "Antigravity CLI"]);
    expect(h).not.toContain("Copilot CLI");
    expect(h).not.toContain("Qwen Code");
    expect(h).not.toMatch(/<input(?=[^>]*type="checkbox")[^>]*disabled/);
  });
  // #362: the page says harness; a product name ("Antigravity CLI") keeps its own word.
  it("says harness, never a generic CLI", () => {
    for (const h of [page(), opened(draft(), [row()]), opened(draft({ scope: "user" }), [])]) expect(h.replace(/(Codex|Antigravity) CLI/g, "")).not.toMatch(/\bCLIs?\b/);
  });
  it("renders no On in this project for a user draft", () => {
    const h = opened(draft({ scope: "user" }), []);
    expect(h).not.toContain("On in this project");
    expect(opened(draft(), [])).toContain("On in this project");
  });
  it("ties a name error to its field with aria-describedby", () => {
    const h = opened(draft(), [], { errors: { name: "A doc named style already exists." } });
    const id = /id="([^"]+)"[^>]*>A doc named style already exists\./.exec(h)?.[1];
    expect(id).toBeDefined();
    expect(h).toMatch(new RegExp(`<input[^>]*aria-describedby="${id}"`));
  });
  // #845: the form stays open over a file that is gone; its line is what Save is described by.
  it("says over the form that the file is gone, tells Save's reader so, and stands Delete and Loads in down", () => {
    const line = "style has no file.";
    const h = opened(draft({ body: "typed" }), [], { view: view(), gone: line });
    const id = new RegExp(`<p id="([^"]+)" class="instructions__problem">${line}</p>`).exec(h)?.[1];
    expect(id).toBeDefined();
    expect(h).toMatch(new RegExp(`<button type="submit"[^>]*aria-describedby="${id}"[^>]*>Save<`));
    expect(h).toMatch(/aria-disabled="true"[^>]*>Delete…</);
    expect(h).not.toContain("Loads in");
    const there = opened(draft(), []);
    expect(there).not.toContain("instructions__problem");
    expect(there).not.toMatch(/<button type="submit"[^>]*aria-describedby/);
    expect(there).not.toMatch(/aria-disabled="true"[^>]*>Delete…</);
  });
  // #848: the file is there for all the page knows, so Delete… stays and answers why it can't.
  it("says over the form why the doc's folder can't be read, tells Save's reader so, and lists no copies", () => {
    const line = "The folder can't be read.";
    const h = opened(draft({ body: "typed" }), [], { view: view(), unread: line });
    const id = /<p id="([^"]+)" class="instructions__problem">The folder can&#x27;t be read\.<\/p>/.exec(h)?.[1];
    expect(id).toBeDefined();
    expect(h).toMatch(new RegExp(`<button type="submit"[^>]*aria-describedby="${id}"[^>]*>Save<`));
    expect(h).toContain(">Delete…<");
    expect(h).not.toMatch(/aria-disabled="true"[^>]*>Delete…</);
    expect(h).not.toContain("Loads in");
  });
  it("shows a refused preview's reason in the bar over the page, beside an Undo that stays", () => {
    const reason = "Couldn't prepare the change: another program holds the file.";
    const h = page({ refused: reason, status: { text: "Copies updated.", undo: noop } });
    expect(h).toMatch(/<div class="instructions__bar"><p class="instructions__bar-text">Couldn&#x27;t prepare the change: another program holds the file\.<\/p>/);
    expect(h).toContain(">Undo<");
    expect(page({ refused: reason })).toContain("instructions__bar");
    expect(page()).not.toContain("instructions__bar");
  });
  it("outlines that line in forced colors, where its fill and bar are gone", () => {
    const css = readFileSync(new URL("./instructions.css", import.meta.url), "utf8");
    expect(css.slice(css.indexOf("@media (forced-colors: active)"))).toMatch(/\.instructions__problem,[^{}]*\{\s*outline: 1px solid CanvasText;/);
  });
  it("has the form's labels and buttons", () => {
    const h = opened(draft(), []);
    for (const t of ["Name", "Description", "Harnesses", "Globs", "Text", "Save", "Ctrl+S", "Delete…", "Loads in", "One per line, relative to the project. Empty: the doc always loads."]) expect(h).toContain(t);
  });
});

describe("CopiesReview", () => {
  const sheet = (over: Partial<Parameters<typeof CopiesReview>[0]> = {}) =>
    renderToStaticMarkup(<CopiesReview title="Update the copies" preview={COPIES_PREVIEW} busy={false} conflict={false} onApply={noop} onCancel={noop} onReload={noop} {...over} />);
  it("is a modal dialog with its title and a heading that takes focus", () => {
    const h = sheet();
    expect(h).toContain('aria-modal="true"');
    expect(h).toContain("Update the copies");
    expect(h).toMatch(/<h2[^>]*tabindex="-1"/);
    expect(h).toContain(">Apply<");
    expect(h).toContain(">Cancel<");
  });
  it("offers Reload and no Apply on a conflict", () => {
    const h = sheet({ conflict: true });
    expect(h).toContain("A file changed since this preview. Reload it to see the change.");
    expect(h).toContain(">Reload<");
    expect(h).not.toContain(">Apply<");
  });
  it("says in the sheet why a Reload was refused, and keeps Reload (#848)", () => {
    const h = sheet({ conflict: true, refused: "Couldn't prepare the change: access to it is denied." });
    expect(h).toContain('<p class="instructions-sheet__conflict">Couldn&#x27;t prepare the change: access to it is denied.</p>');
    expect(h).toContain(">Reload<");
  });
  it("says why a refused file can't change, and offers no working Apply", () => {
    const refusedFile = { ...COPIES_PREVIEW.files[0]!, path: "C:/p/.claude/rules/stackade-a.md", diff: "", status: { kind: "refused" as const, reason: "readOnly" as const, detail: "it is read-only" } };
    const h = sheet({ preview: { ...COPIES_PREVIEW, can_apply: false, files: [...COPIES_PREVIEW.files, refusedFile] } });
    expect(h).toContain('StackADE will not edit <code dir="auto">C:/p/.claude/rules/stackade-a.md</code>: it is read-only');

    expect(h).toMatch(/aria-disabled="true">Apply</);
  });
  it("says there is nothing to update and offers only Close", () => {
    const h = sheet({ preview: { ...COPIES_PREVIEW, files: [] } });
    expect(h).toContain("Nothing to update: the copies are up to date.");
    expect(h).toContain(">Close<");
    expect(h).not.toContain(">Apply<");
    expect(h).not.toContain(">Cancel<");
  });
  it("shows how to leave the editor, under an id the editor is described by", () => {
    const h = opened(draft(), []);
    const id = hintOf(h);
    expect(id).toBeDefined();
    expect(h).toContain(`<p id="${id}" class="instructions__hint">Esc, then Tab, leaves the editor</p>`);
  });
});

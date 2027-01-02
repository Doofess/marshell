import { useEffect } from "react";
import { beforeAll, describe, expect, it, vi } from "vitest";
import { FakeNode, installFakeDom } from "../../../../test/fakeDom";
import { CommentPopup } from "./CommentPopup";

vi.mock("../../../browser/pageCover", () => ({ useCoverPage: () => {} }));

// The popup mounted by React, so that its going is React's own: which cleanup runs first, and whether its box is still there.
describe("a comment popup that goes with no press and no key (#847)", () => {
  let doc: any;
  beforeAll(() => {
    doc = installFakeDom();
    (FakeNode.prototype as any).setSelectionRange = () => {};
  });
  const settle = () => new Promise((resolve) => setTimeout(resolve, 30));
  const find = (node: any, name: string): any => (node.nodeName === name ? node : node.childNodes.map((c: any) => find(c, name)).find(Boolean));

  /** A view with the popup in it, which lets go of its note editor as it goes, as PdfView does. */
  async function view(had: string) {
    const { createRoot } = await import("react-dom/client");
    const log: Array<string | null> = [];
    const request = { page: 1, anchor: {} as DOMRect, note: doc.createElement("div"), text: had, done: (text: string | null) => void log.push(text) };
    function View({ popup }: { popup: boolean }) {
      useEffect(() => () => void log.push("editor gone"), []);
      return <div>{popup && <CommentPopup request={request} onClose={() => {}} />}</div>;
    }
    const container = doc.createElement("div");
    const root = createRoot(container);
    root.render(<View popup />);
    await settle();
    return {
      log,
      type: (text: string) => void (find(container, "TEXTAREA").value = text),
      /** Its page scrolled far away: the view stays. */
      async dropPage() {
        root.render(<View popup={false} />);
        await settle();
      },
      /** The session changed: the whole view goes. */
      async leave() {
        root.unmount();
        await settle();
      },
    };
  }

  it("keeps what was typed when its page is scrolled far away, as Done does", async () => {
    const t = await view("");
    t.type("see the table");
    await t.dropPage();
    expect(t.log).toEqual(["see the table"]);
    await t.leave();
  });

  it("keeps what was typed while the view's editor is still there, when the session changes", async () => {
    const t = await view("as it was");
    t.type("see the table");
    await t.leave();
    expect(t.log).toEqual(["see the table", "editor gone"]);
  });

  it("leaves no note behind with nothing typed in it", async () => {
    const t = await view("");
    t.type("");
    await t.dropPage();
    expect(t.log).toEqual([null]);
    await t.leave();
  });
});

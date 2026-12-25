import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { focusOrder } from "../../lib/focusOrder";
import { Page } from "./Page";

describe("Page", () => {
  it("is a labelled section with a heading, actions and a body", () => {
    const h = renderToStaticMarkup(<Page title="History" subtitle="Checked 12 s ago" actions={<button>Run again</button>}>body</Page>);
    expect(h).toContain("<h2");
    expect(h).toContain("History");
    expect(h).toContain("Run again");
    expect(h).toContain('class="page__body"');
    expect(h).toMatch(/<section[^>]*aria-labelledby="([^"]+)"/);
  });
  it("its scrolling body is a focusable labelled region, so a long page can be scrolled from the keyboard", () => {
    const h = renderToStaticMarkup(
      <Page title="History" actions={<button>Run again</button>}>
        <button>Fix</button>
      </Page>,
    );
    expect(h).toMatch(/<div class="page__body" role="region" aria-label="History content" tabindex="0">/);
    expect(focusOrder(h)).toEqual(["Run again", "History content", "Fix"]);
  });
  it("can be the page's h1", () => {
    expect(renderToStaticMarkup(<Page title="Settings" level={1}>x</Page>)).toContain("<h1");
  });
});

import { describe, expect, it } from "vitest";
import { focusOrder } from "./focusOrder";

describe("focusOrder", () => {
  it("walks what the dialog trap walks, an editor's contenteditable included", () => {
    const html = '<div><button>Save</button><div contenteditable="true" aria-label="Doc, editor"></div><div contenteditable="false" aria-label="Read only"></div><span tabindex="-1">x</span></div>';
    expect(focusOrder(html)).toEqual(["Save", "Doc, editor"]);
  });
  it("walks a disclosure's summary, named by its text", () => {
    expect(focusOrder("<details><summary>Show the files</summary><p>AGENTS.md</p></details><button>Close</button>")).toEqual(["Show the files", "Close"]);
  });
});

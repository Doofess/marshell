import { expect, it } from "vitest";
import { topName } from "./names";

it("names every title-bar target", () => {
  expect(["palette", "sidebar", "launcher", "panel-browser", "panel-files", "panel-changes"].map(topName)).toEqual(["Command palette", "Sidebar", "New terminal", "Browser", "Files", "Changes"]);
  expect(topName("brand")).toBe("brand");
});

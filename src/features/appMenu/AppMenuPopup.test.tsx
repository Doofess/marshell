import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { AppMenu } from "./AppMenuPopup";

const render = () => renderToStaticMarkup(<AppMenu os="windows" anchor={null} onRun={() => {}} onClose={() => {}} />);

describe("AppMenu", () => {
  it("is a menu named Menu", () => {
    expect(render()).toContain('role="menu" aria-label="Menu"');
  });
  it("marks Settings as a closed submenu", () => {
    const h = render();
    expect(h).toContain('aria-haspopup="menu"');
    expect(h).toContain('aria-expanded="false"');
  });
  it("gives History its shortcut", () => {
    expect(render()).toContain('aria-keyshortcuts="Ctrl+Shift+Y"');
  });
});

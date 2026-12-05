import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const css = readFileSync(new URL("./MainWindow.css", import.meta.url), "utf8");
const rule = (s: string) => {
  const i = css.indexOf(`${s} {`);
  return i < 0 ? "" : css.slice(i, css.indexOf("}", i));
};

describe("MainWindow.css", () => {
  it("a filling pane has one column", () => {
    expect(rule('.window__main[data-pane="fill"]')).toContain("grid-template-columns: minmax(0, 1fr)");
  });
  it("makes the top bar one 40 px row", () => {
    expect(rule(".window__bar")).toContain("block-size: 40px");
  });
  it("makes a window button 46 px wide", () => {
    const r = rule(".window__control");
    expect(r).toContain("inline-size: 46px");
  });
  it("a window button has no height of its own", () => {
    expect(rule(".window__control")).not.toContain("block-size");
    expect(rule(".window__controls")).toContain("align-self: stretch");
    expect(rule(".window__bar-end")).toContain("align-self: stretch");
  });
  it("the probes take the hover rules", () => {
    // The probe comes first: windowFrame.css.test.ts looks for `.window__control--close:hover {` right before the declarations.
    expect(css).toMatch(/\.window__control\[data-look="hover"\],\s+\.window__control:hover \{/);
    expect(css).toMatch(/\.window__control--close\[data-look="hover"\],\s+\.window__control--close:hover \{/);
  });
  it("draws the preview divider as a hairline with an 8 px hit area, a resize cursor and a focus ring", () => {
    expect(rule(".pane__divider")).toContain("--hit: 8px");
    expect(rule(".pane__divider")).toContain("cursor: col-resize");
    expect(css).toContain(".pane__divider::before");
    expect(css).toContain(".pane__divider:focus-visible");
    expect(css).not.toContain("split__handle");
  });
  it("keeps the divider visible in forced colours, in a system colour", () => {
    const start = css.indexOf("@media (forced-colors: active) {", css.indexOf(".pane__divider {"));
    const forced = css.slice(start, css.indexOf("\n}", start));
    expect(forced).toMatch(/\.pane__divider \{\s*background: CanvasText;/);
  });
  // A line you can drag must not light up under the mouse, while hovering or dragging it (#314).
  it("never colours the resize dividers on hover or while dragged, in forced colours or out", () => {
    expect(css).not.toMatch(/\.pane__divider[^{]*:(hover|active)/);
    expect(css).not.toMatch(/\.window__side-handle[^{]*:(hover|active)/);
  });
  it("the sidebar handle keeps its resize cursor, so the edge still shows it can be dragged", () => {
    expect(rule(".window__side-handle")).toContain("cursor: col-resize");
  });
  it("stacks the terminals above the prompt bar in one centre column", () => {
    const r = rule(".window__center");
    expect(r).toContain("flex-direction: column");
    expect(r).toContain("flex: 1 1 0");
  });
  it("docks the prompt line flat at the foot of its slot: no inset, no lift, no shadow", () => {
    const r = rule(".window__composer > .composer");
    expect(r).toContain("inset-inline: 0");
    expect(r).toContain("inset-block-end: 0");
    expect(r).not.toMatch(/box-shadow/);
    expect(r).not.toMatch(/var\(--space-\d\)/);
  });
  it("styles focus and press on the bar buttons", () => {
    expect(css).toContain(".window__control:focus-visible");
    expect(css).toContain(".window__control:active");
    expect(css).not.toMatch(/outline:\s*none/);
  });
  it("makes the sidebar handle an 8 px strip that a touch drag cannot scroll, with a focus ring", () => {
    const r = rule(".window__side-handle");
    expect(r).toContain("inline-size: 8px");
    expect(r).toContain("touch-action: none");
    expect(css).toContain(".window__side-handle:focus-visible");
  });
  it("makes the focus-mode peek strip 8 px", () => {
    expect(rule(".window__peek")).toContain("block-size: 8px");
  });
  it("uses tokens and logical properties only", () => {
    expect(css).not.toMatch(/#[0-9a-f]{3,8}\b|rgb\(/i);
    expect(css).not.toMatch(/\b(margin|padding|border)-(left|right|top|bottom)\b/);
    expect(css).not.toMatch(/\b(left|right|top|bottom):/);
  });
});

import { readFileSync } from "node:fs";
import type { ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { TypedBar, typedHidden } from "./TypedBar";

describe("TypedBar", () => {
  const at = new Date(2026, 0, 2, 14, 32, 5).getTime();

  it("shows the line Marshell typed and when, and never says that it ran", () => {
    const h = renderToStaticMarkup(<TypedBar line="claude --resume a1" at={at} onDismiss={() => {}} />);
    expect(h.replace(/<[^>]+>/g, "")).toBe("Marshell typed claude --resume a1 into this tab&#x27;s shell at 14:32:05.Dismiss");
    expect(h).toMatch(/<code[^>]*>claude --resume a1<\/code>/);
    // The Announcer is the only live region.
    expect(h).not.toMatch(/role="(status|alert)"|aria-live/);
  });

  it("looks different for the same line typed again, so each typing shows", () => {
    const show = (when: number) => renderToStaticMarkup(<TypedBar line="x" at={when} onDismiss={() => {}} />);
    expect(show(at + 1000)).not.toBe(show(at));
  });

  it("goes with its button, which the keyboard reaches and activates", () => {
    const onDismiss = vi.fn();
    const tree = TypedBar({ line: "x", at, onDismiss }) as ReactElement<{ children: ReactElement<{ type?: string; onClick?: () => void }>[] }>;
    const button = tree.props.children[1]!;
    expect(button.type).toBe("button");
    expect(button.props.type).toBe("button");
    button.props.onClick!();
    expect(onDismiss).toHaveBeenCalledTimes(1);
  });

  it("keeps its button visible in forced colors, with system colors only", () => {
    const css = readFileSync(new URL("./TypedBar.css", import.meta.url), "utf8");
    expect(css).toMatch(/@media \(forced-colors: active\) \{\s*\.typed-bar__btn \{\s*outline: 1px solid CanvasText;/);
    expect(css).toMatch(/\.typed-bar__btn:focus-visible \{\s*outline: 2px solid/);
    expect(css).not.toMatch(/#[0-9a-f]{3,8}\b/i);
  });
});

describe("typedHidden", () => {
  it("hides the palette's dismissal unless the focused tab has a notice", () => {
    const typed = { a: { tab_id: "a", seq: 1, at: 0, feature: "resume_harness" as const, line: "x" } };
    expect(typedHidden(typed, "a")).toEqual([]);
    expect(typedHidden(typed, "b")).toEqual(["dismiss-typed-notice"]);
    expect(typedHidden(typed, undefined)).toEqual(["dismiss-typed-notice"]);
  });
});

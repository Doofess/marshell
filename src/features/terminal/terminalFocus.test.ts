import { describe, expect, it } from "vitest";
import { focusOnChange, focusOnShow, focusOnUnblock, terminalFocusProps } from "./terminalFocus";

describe("terminalFocusProps", () => {
  // A link's hold isn't an overlay: picking the terminal ends it, and the terminal takes the keyboard then (threat model, link hold).
  it("keeps the selected terminal from focusing while a link holds the keyboard, without blocking it", () => {
    expect(terminalFocusProps({ selected: true, linkHeld: true, overlayUp: false })).toEqual({ autoFocus: false, focusBlocked: false });
  });

  it("turns autoFocus on when a link's hold ends", () => {
    expect(terminalFocusProps({ selected: true, linkHeld: false, overlayUp: false }).autoFocus).toBe(true);
  });

  it("blocks the selected terminal while an overlay is up and leaves its autoFocus on", () => {
    expect(terminalFocusProps({ selected: true, linkHeld: false, overlayUp: true })).toEqual({ autoFocus: true, focusBlocked: true });
  });
});

describe("focusOnChange", () => {
  it("focuses the selected session's terminal when nothing blocks it", () => {
    expect(focusOnChange({ selected: true, blocked: false })).toBe(true);
  });

  it("leaves the keyboard alone while an overlay blocks", () => {
    expect(focusOnChange({ selected: true, blocked: true })).toBe(false);
  });

  it("leaves a terminal that is not selected alone", () => {
    expect(focusOnChange({ selected: false, blocked: false })).toBe(false);
  });
});

describe("focusOnShow", () => {
  // `asks` is everything but `visible` that asks for the keyboard: picked, made, "back to the terminal".
  const hidden = { visible: false, asks: [true, 1] };
  const drawn = { visible: true, asks: [true, 1] };

  it("leaves the keyboard in the Sidebar Shell when a terminal is only drawn again (#843)", () => {
    expect(focusOnShow(hidden, drawn, true)).toBe(false);
  });

  it("takes a keyboard that is anywhere else, or nowhere, when drawn again", () => {
    expect(focusOnShow(hidden, drawn, false)).toBe(true);
  });

  it("takes it from the Sidebar Shell when its tab was just picked, in the change that draws it too", () => {
    expect(focusOnShow({ visible: false, asks: [false, 1] }, drawn, true)).toBe(true);
  });

  it("takes it from the Sidebar Shell when asked for, and on a new terminal", () => {
    expect(focusOnShow(drawn, { visible: true, asks: [true, 2] }, true)).toBe(true);
    expect(focusOnShow(null, drawn, true)).toBe(true);
  });
});

describe("focusOnUnblock", () => {
  it("leaves the keyboard to the terminal when the overlay restored nothing", () => {
    expect(focusOnUnblock({ selected: true, onNothing: true })).toBe(true);
  });

  it("keeps the focus an overlay restored", () => {
    expect(focusOnUnblock({ selected: true, onNothing: false })).toBe(false);
  });

  it("does nothing for a terminal that is not selected", () => {
    expect(focusOnUnblock({ selected: false, onNothing: true })).toBe(false);
  });
});

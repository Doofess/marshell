import { describe, expect, it } from "vitest";
import { enteredRow, inMenu, leavesMenu, menuKey, menuRowAfter, placeMenu, rowAfter, type MenuItem } from "./menuKeys";

const items: MenuItem[] = [
  { id: "a", label: "Rename" },
  { id: "b", label: "Resume" },
  { separator: true },
  { id: "c", label: "Close" },
];

describe("menuKey", () => {
  it("moves down past the separator and wraps", () => {
    expect(menuKey("ArrowDown", items, 0)).toEqual({ kind: "move", index: 1 });
    expect(menuKey("ArrowDown", items, 1)).toEqual({ kind: "move", index: 3 });
    expect(menuKey("ArrowDown", items, 3)).toEqual({ kind: "move", index: 0 });
  });
  it("moves up and wraps", () => {
    expect(menuKey("ArrowUp", items, 0)).toEqual({ kind: "move", index: 3 });
    expect(menuKey("ArrowUp", items, 3)).toEqual({ kind: "move", index: 1 });
  });
  it("jumps to the ends", () => {
    expect(menuKey("Home", items, 3)).toEqual({ kind: "move", index: 0 });
    expect(menuKey("End", items, 0)).toEqual({ kind: "move", index: 3 });
  });
  it("runs the active item on Enter and Space", () => {
    expect(menuKey("Enter", items, 1)).toEqual({ kind: "run", id: "b" });
    expect(menuKey(" ", items, 1)).toEqual({ kind: "run", id: "b" });
  });
  it("closes on Escape with a refocus, and on Tab without", () => {
    expect(menuKey("Escape", items, 0)).toEqual({ kind: "close", refocus: true });
    expect(menuKey("Tab", items, 0)).toEqual({ kind: "close", refocus: false });
  });
  it("jumps to the next item starting with the typed letter, wrapping, ignoring case", () => {
    expect(menuKey("c", items, 0)).toEqual({ kind: "move", index: 3 });
    expect(menuKey("r", items, 0)).toEqual({ kind: "move", index: 1 });
    expect(menuKey("R", items, 1)).toEqual({ kind: "move", index: 0 });
  });
  it("ignores keys it has no use for", () => {
    expect(menuKey("x", items, 0)).toBeNull();
    expect(menuKey("F5", items, 0)).toBeNull();
  });
});

describe("placeMenu", () => {
  const size = { w: 200, h: 100 };
  const vp = { w: 800, h: 600 };
  it("opens at the anchor when it fits", () => {
    expect(placeMenu({ x: 10, y: 10 }, size, vp)).toEqual({ x: 10, y: 10 });
  });
  it("pulls the menu back from the right and bottom edges", () => {
    expect(placeMenu({ x: 700, y: 10 }, size, vp).x).toBe(592);
    expect(placeMenu({ x: 10, y: 580 }, size, vp).y).toBe(492);
  });
  it("keeps the margin when the menu is larger than the viewport", () => {
    expect(placeMenu({ x: 300, y: 300 }, { w: 900, h: 700 }, vp)).toEqual({ x: 8, y: 8 });
  });
});

describe("menuKey with modifiers held", () => {
  it("type-ahead ignores a letter pressed with Ctrl, Alt or Meta (an app shortcut, not a search)", () => {
    expect(menuKey("c", items, 0, { ctrlKey: true })).toBeNull();
    expect(menuKey("c", items, 0, { altKey: true })).toBeNull();
    expect(menuKey("c", items, 0, { metaKey: true })).toBeNull();
  });
  it("still searches with Shift or no modifier", () => {
    expect(menuKey("C", items, 0, { ctrlKey: false, altKey: false, metaKey: false })).toEqual({ kind: "move", index: 3 });
  });
});

describe("inMenu", () => {
  it("is true for a target inside a menu, false for anything else", () => {
    expect(inMenu({ closest: (s: string) => (s === '[role="menu"]' ? {} : null) })).toBe(true);
    expect(inMenu({ closest: () => null })).toBe(false);
    expect(inMenu({})).toBe(false);
    expect(inMenu(null)).toBe(false);
  });
});

describe("leavesMenu", () => {
  const menu = { contains: (n: object) => n === inside };
  const inside = {};
  it("is true when focus lands on something outside the menu", () => {
    expect(leavesMenu({}, menu)).toBe(true);
  });
  it("is false while focus moves between the menu's own items", () => {
    expect(leavesMenu(inside, menu)).toBe(false);
  });
  it("is false when focus goes to nothing (the window lost focus, or the item unmounted)", () => {
    expect(leavesMenu(null, menu)).toBe(false);
  });
});

describe("a disabled item", () => {
  const items: MenuItem[] = [{ id: "a", label: "A" }, { id: "b", label: "B", disabled: "Not now." }];
  it("is reached by the arrows but never runs", () => {
    expect(menuKey("ArrowDown", items, 0)).toEqual({ kind: "move", index: 1 });
    expect(menuKey("Enter", items, 1)).toBeNull();
    expect(menuKey("Enter", items, 0)).toEqual({ kind: "run", id: "a" });
  });
});

describe("menuKey rows that carry rows", () => {
  const withRows: MenuItem[] = [
    { id: "viewport", label: "Viewport", rows: [{ id: "viewport:phone", label: "Phone", checked: false, radio: true }] },
    { id: "links", label: "Open terminal links here", checked: true },
    { id: "auto", label: "Automatic", checked: false, note: "A note." },
  ];
  it("a row with rows opens on Enter, Space and the right arrow, like a submenu row", () => {
    for (const k of ["Enter", " ", "ArrowRight"]) expect(menuKey(k, withRows, 0)).toEqual({ kind: "open", id: "viewport" });
  });
  it("a disabled row with rows does not open", () => {
    const off: MenuItem[] = [{ id: "v", label: "Viewport", disabled: "Not now.", rows: [{ id: "v:a", label: "A" }] }];
    for (const k of ["Enter", " ", "ArrowRight"]) expect(menuKey(k, off, 0)).toBeNull();
  });
  it("a checked row runs on Enter and Space, and the right arrow does nothing", () => {
    expect(menuKey("Enter", withRows, 1)).toEqual({ kind: "run", id: "links" });
    expect(menuKey(" ", withRows, 2)).toEqual({ kind: "run", id: "auto" });
    expect(menuKey("ArrowRight", withRows, 1)).toBeNull();
  });
  it("type-ahead finds a checked row by its label", () => {
    expect(menuKey("o", withRows, 0)).toEqual({ kind: "move", index: 1 });
    expect(menuKey("a", withRows, 0)).toEqual({ kind: "move", index: 2 });
  });
});

describe("menuKey submenus", () => {
  const sub: MenuItem[] = [{ id: "s", label: "Settings", submenu: true }, { id: "h", label: "History" }];
  it("a_submenu_item_opens_on_enter_space_and_right_arrow", () => {
    for (const k of ["Enter", " ", "ArrowRight"]) expect(menuKey(k, sub, 0)).toEqual({ kind: "open", id: "s" });
  });
  it("left_arrow_goes_back", () => {
    expect(menuKey("ArrowLeft", sub, 0)).toEqual({ kind: "back" });
    expect(menuKey("ArrowLeft", sub, 1)).toEqual({ kind: "back" });
  });
  it("right_arrow_on_a_plain_item_does_nothing", () => {
    expect(menuKey("ArrowRight", sub, 1)).toBeNull();
  });
});

describe("rowAfter", () => {
  const before = ["a", "b", "c", "d"];
  it("is the same row while it is still there, wherever it moved to", () => {
    expect(rowAfter(before, ["c", "d", "e"], "c")).toBe("c");
  });
  it("is the next row when the row with the keys goes", () => {
    expect(rowAfter(before, ["a", "c", "d"], "b")).toBe("c");
    expect(rowAfter(before, ["a", "d"], "b")).toBe("d");
    expect(rowAfter(before, ["b", "c", "d"], "a")).toBe("b");
    // Rows before it went too.
    expect(rowAfter(before, ["d"], "b")).toBe("d");
  });
  it("is the row that filled in after the last one", () => {
    expect(rowAfter(["a", "b"], ["a", "c"], "b")).toBe("c");
  });
  it("is none when no row is left after it", () => {
    expect(rowAfter(before, ["a", "b", "c"], "d")).toBeNull();
    expect(rowAfter(before, [], "a")).toBeNull();
  });
});

describe("menuRowAfter", () => {
  const rows = (...ids: string[]): MenuItem[] => [{ id: "go", label: "Go to file…" }, { separator: true }, ...ids.map((id) => ({ id, label: id }))];
  it("keeps the keys on their row when a row above it goes", () => {
    expect(menuRowAfter(rows("a", "b", "c"), rows("b", "c"), 3)).toBe(2);
  });
  it("hands them to the next row, and past the last one to the first", () => {
    expect(menuRowAfter(rows("a", "b", "c"), rows("a", "c"), 3)).toBe(3);
    expect(menuRowAfter(rows("a", "b"), rows("a"), 3)).toBe(0);
  });
  it("stays at the place of a row that only changed its name", () => {
    expect(menuRowAfter(rows("pause", "close"), rows("resume", "close"), 2)).toBe(2);
  });
});

describe("enteredRow", () => {
  it("is true on the first move over a row and after the pointer moved to another row", () => {
    expect(enteredRow(null, 2)).toBe(true);
    expect(enteredRow(1, 2)).toBe(true);
  });
  it("is false for a move over the row the pointer already rests on, so a submenu closed with the keyboard stays closed", () => {
    expect(enteredRow(2, 2)).toBe(false);
  });
});

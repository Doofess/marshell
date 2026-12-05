import { describe, expect, it } from "vitest";
import { MENU_MIN_ROOM, MENU_MARGIN, menuPlacement, roomAround } from "./menuPlacement";

describe("menuPlacement: where a chip's dropdown opens, and how tall it may be (#317)", () => {
  it("opens_upward_from_the_chip_when_the_list_fits_above", () => {
    expect(menuPlacement({ above: 300, below: 500, needed: 240 })).toEqual({ side: "up", room: 300 });
  });
  it("opens_downward_when_it_does_not_fit_above_and_there_is_more_room_below", () => {
    expect(menuPlacement({ above: 164, below: 540, needed: 260 })).toEqual({ side: "down", room: 540 });
  });
  it("stays_upward_when_below_is_no_better_and_scrolls_inside_the_room_above", () => {
    expect(menuPlacement({ above: 164, below: 120, needed: 260 })).toEqual({ side: "up", room: 164 });
    expect(menuPlacement({ above: 200, below: 200, needed: 260 })).toEqual({ side: "up", room: 200 });
  });
  it("never_caps_the_menu_under_the_minimum_room_even_when_the_window_is_tiny_or_the_numbers_are_bad", () => {
    expect(menuPlacement({ above: 10, below: 20, needed: 260 })).toEqual({ side: "down", room: MENU_MIN_ROOM });
    expect(menuPlacement({ above: -50, below: -80, needed: 100 })).toEqual({ side: "up", room: MENU_MIN_ROOM });
    expect(menuPlacement({ above: Number.NaN, below: Number.NaN, needed: 100 })).toEqual({ side: "up", room: MENU_MIN_ROOM });
  });
});

describe("roomAround: the room a dropdown has above and below its chip, inside the launcher", () => {
  const launcher = { top: 0, bottom: 780 };
  const chip = { top: 180, bottom: 208 };
  it("above_runs_from_the_launcher_top_to_the_chip_bottom_and_below_from_the_chip_top_to_the_launcher_bottom_less_a_margin", () => {
    expect(roomAround(chip, launcher)).toEqual({ above: 208 - MENU_MARGIN, below: 780 - 180 - MENU_MARGIN });
  });
  it("a_menu_beside_its_field_stops_at_the_field's_own_edge_so_it_never_covers_it", () => {
    expect(roomAround(chip, launcher, "beside")).toEqual({ above: 180 - MENU_MARGIN, below: 780 - 208 - MENU_MARGIN });
  });
  it("is_measured_from_the_launcher_not_the_screen", () => {
    expect(roomAround({ top: 230, bottom: 258 }, { top: 50, bottom: 830 })).toEqual({ above: 208 - MENU_MARGIN, below: 780 - 180 - MENU_MARGIN });
  });
});

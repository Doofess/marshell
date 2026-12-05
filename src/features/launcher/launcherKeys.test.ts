import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { adminKey, adminKeyClaimed, backdropPress, chipLetter, escapeStep, EXIT_MS, exitDelay, focusFellOut, focusLeftDrop, focusReturn, letterPick, listNavKeys, listToClose, menuPresence, nameKey, nameKeyClaimed, opensDropdown, openFolder, openFor, openList, pressOutside, settleLists, sheetHandoff, sheetRefocus, stepActive, type OpenLists } from "./launcherKeys";

describe("launcherKeys: which keys move the highlighted option", () => {
  it("in the folder field only Up and Down do: Left and Right move the caret, so a typo can be fixed", () => {
    expect(listNavKeys("folder")).toEqual(["ArrowDown", "ArrowUp"]);
    expect(listNavKeys("folder")).not.toContain("ArrowLeft");
    expect(listNavKeys("folder")).not.toContain("ArrowRight");
  });
  it("in the shell, agent and mode lists all four arrows do", () => {
    for (const list of ["shells", "agents", "modes"] as const) expect([...listNavKeys(list)].sort()).toEqual(["ArrowDown", "ArrowLeft", "ArrowRight", "ArrowUp"]);
  });
  it("with no list open, none do", () => {
    expect(listNavKeys(null)).toEqual([]);
  });
});

describe("launcherKeys: stepping the highlighted option", () => {
  it("moves forward on Down and Right, back on Up and Left, and wraps", () => {
    expect(stepActive(0, "ArrowDown", 3)).toBe(1);
    expect(stepActive(2, "ArrowRight", 3)).toBe(0);
    expect(stepActive(0, "ArrowUp", 3)).toBe(2);
    expect(stepActive(1, "ArrowLeft", 3)).toBe(0);
  });
  it("stays at 0 for an empty list, and recovers from a stale index", () => {
    expect(stepActive(5, "ArrowDown", 0)).toBe(0);
    expect(stepActive(99, "ArrowDown", 3)).toBe(0); // clamped to the last row, then one step on wraps
    expect(stepActive(-4, "ArrowUp", 3)).toBe(2);
  });
});

describe("launcherKeys: focus when the folder field closes", () => {
  it("goes back to the folder chip when the field closed and focus fell to the page", () => {
    expect(focusFellOut({ wasOpen: true, isOpen: false, activeIsBody: true })).toBe(true);
  });
  it("is left alone when focus is somewhere real, when the field is still open, or when it was never open", () => {
    expect(focusFellOut({ wasOpen: true, isOpen: false, activeIsBody: false })).toBe(false);
    expect(focusFellOut({ wasOpen: true, isOpen: true, activeIsBody: true })).toBe(false);
    expect(focusFellOut({ wasOpen: false, isOpen: false, activeIsBody: true })).toBe(false);
  });
});

describe("launcherKeys: one list open at a time", () => {
  const closed = { query: null, shellsOpen: false, agentsOpen: false, modesOpen: false };
  it("opening_one_list_closes_the_others", () => {
    expect(openList({ ...closed, query: "air" }, "shells", true)).toEqual({ ...closed, shellsOpen: true });
    expect(openList({ ...closed, query: "" }, "agents", true)).toEqual({ ...closed, agentsOpen: true });
    expect(openList({ ...closed, shellsOpen: true }, "agents", true)).toEqual({ ...closed, agentsOpen: true });
    expect(openList({ ...closed, agentsOpen: true }, "shells", true)).toEqual({ ...closed, shellsOpen: true });
    expect(openList({ ...closed, modesOpen: true }, "shells", true)).toEqual({ ...closed, shellsOpen: true });
    expect(openList({ ...closed, shellsOpen: true }, "modes", true)).toEqual({ ...closed, modesOpen: true });
    expect(openList({ ...closed, query: "ai" }, "modes", true)).toEqual({ ...closed, modesOpen: true });
    expect(openFolder({ ...closed, shellsOpen: true }, "")).toEqual({ ...closed, query: "" });
    expect(openFolder({ ...closed, agentsOpen: true }, "")).toEqual({ ...closed, query: "" });
    expect(openFolder({ ...closed, modesOpen: true }, "")).toEqual({ ...closed, query: "" });
    expect(openFolder({ ...closed, query: "" }, "ai")).toEqual({ ...closed, query: "ai" });
  });
  it("closing one leaves the others as they were", () => {
    expect(openList({ ...closed, shellsOpen: true }, "shells", false)).toEqual(closed);
    expect(openList({ ...closed, modesOpen: true }, "modes", false)).toEqual(closed);
    expect(openList({ ...closed, query: "ai" }, "agents", false)).toEqual({ ...closed, query: "ai" });
    expect(openFolder({ ...closed, query: "ai" }, null)).toEqual(closed);
  });
});

describe("the Administrator chip's key", () => {
  const key = (p: Partial<Parameters<typeof adminKey>[0]>) => ({ code: "KeyA", altKey: true, ctrlKey: false, metaKey: false, shiftKey: false, ...p });
  it("the_admin_chip_toggles_with_alt_a_and_sends_elevated: Alt+A, by its physical key, and nothing else", () => {
    expect(adminKey(key({}))).toBe(true);
    expect(adminKey(key({ altKey: false }))).toBe(false);
    expect(adminKey(key({ ctrlKey: true }))).toBe(false);
    expect(adminKey(key({ shiftKey: true }))).toBe(false);
    expect(adminKey(key({ code: "KeyB" }))).toBe(false);
  });
  it("adminKeyClaimed: Alt+A is claimed only while the chip is enabled, so Option+A still types a letter elsewhere", () => {
    expect(adminKeyClaimed(key({}), false)).toBe(false);
    expect(adminKeyClaimed(key({}), true)).toBe(true);
    for (const enabled of [false, true]) {
      expect(adminKeyClaimed(key({ ctrlKey: true }), enabled)).toBe(false);
      expect(adminKeyClaimed(key({ shiftKey: true }), enabled)).toBe(false);
      // AltGr+A arrives as Ctrl+Alt on Windows.
      expect(adminKeyClaimed(key({ ctrlKey: true, altKey: true }), enabled)).toBe(false);
    }
  });
});

describe("the Name field's key", () => {
  const key = (p: Partial<Parameters<typeof nameKey>[0]> = {}) => ({ code: "KeyN", altKey: true, ctrlKey: false, metaKey: false, shiftKey: false, ...p });
  it("alt_n_is_the_name_key", () => {
    expect(nameKey(key())).toBe(true);
    expect(nameKey(key({ ctrlKey: true }))).toBe(false);
    expect(nameKey(key({ metaKey: true }))).toBe(false);
    expect(nameKey(key({ shiftKey: true }))).toBe(false);
    expect(nameKey(key({ altKey: false }))).toBe(false);
    expect(nameKey(key({ code: "KeyA" }))).toBe(false);
  });
  it("is left alone on a Mac, where Option+N is the dead key for a tilde", () => {
    expect(nameKeyClaimed(key(), "windows")).toBe(true);
    expect(nameKeyClaimed(key(), "linux")).toBe(true);
    expect(nameKeyClaimed(key(), "mac")).toBe(false);
  });
});

describe("launcherKeys: a held modifier is a shortcut, not a letter pick", () => {
  const press = (key: string, mods: Partial<{ altKey: boolean; ctrlKey: boolean; metaKey: boolean; shiftKey: boolean }> = {}) => ({ key, altKey: false, ctrlKey: false, metaKey: false, shiftKey: false, ...mods });
  it("a_chip_letter_ignores_alt_ctrl_and_meta", () => {
    // Alt+N moves to Name and Alt+A toggles Administrator: neither may also pick "NixOS" or "Antigravity" on the focused chip.
    expect(chipLetter(press("n"))).toBe("n");
    expect(chipLetter(press("N", { shiftKey: true }))).toBe("N");
    expect(chipLetter(press("n", { altKey: true }))).toBeNull();
    expect(chipLetter(press("a", { ctrlKey: true }))).toBeNull();
    expect(chipLetter(press("a", { metaKey: true }))).toBeNull();
  });
});

describe("launcherKeys: leaving a list closes it", () => {
  it("alt_n_and_esc_close_the_one_open_list", () => {
    // Alt+N from an open list goes to Name; left open, the list would take Name's Enter and arrows.
    expect(listToClose({ folderOpen: true, shellsOpen: false, agentsOpen: false, modesOpen: false })).toBe("folder");
    expect(listToClose({ folderOpen: false, shellsOpen: true, agentsOpen: false, modesOpen: false })).toBe("shells");
    expect(listToClose({ folderOpen: false, shellsOpen: false, agentsOpen: true, modesOpen: false })).toBe("agents");
    expect(listToClose({ folderOpen: false, shellsOpen: false, agentsOpen: false, modesOpen: true })).toBe("modes");
    expect(listToClose({ folderOpen: false, shellsOpen: false, agentsOpen: false, modesOpen: false })).toBeNull();
  });
});

describe("launcherKeys: Esc and a press on the dimmed window", () => {
  it("go back from the confirm view, close an open list first, and else close the launcher", () => {
    expect(escapeStep({ confirm: true, open: null })).toBe("back");
    expect(escapeStep({ confirm: false, open: "agents" })).toBe("agents");
    expect(escapeStep({ confirm: false, open: null })).toBe("close");
  });
});

describe("launcherKeys: a press on the dimmed window", () => {
  it("is Esc for the main button only; a right or middle press closes nothing", () => {
    let escaped = 0;
    let prevented = 0;
    const press = (button: number, busy = false) => backdropPress({ button, preventDefault: () => prevented++ }, busy, () => escaped++);
    press(2);
    press(1);
    expect(escaped).toBe(0);
    press(0);
    expect(escaped).toBe(1);
    expect(prevented).toBe(1);
  });
  it("closes nothing while a start is in flight: a stray press would hide where its failure is shown", () => {
    let escaped = 0;
    backdropPress({ button: 0, preventDefault: () => {} }, true, () => escaped++);
    expect(escaped).toBe(0);
  });
});

describe("launcherKeys: opening a chip's dropdown by key", () => {
  const press = (key: string, mods: Partial<{ altKey: boolean; ctrlKey: boolean; metaKey: boolean; shiftKey: boolean }> = {}) => ({ key, altKey: false, ctrlKey: false, metaKey: false, shiftKey: false, ...mods });
  it("alt_down_opens_a_closed_chip_and_a_bare_arrow_does_not", () => {
    // Enter and Space open a chip through its own click; Alt+Down is the one key a button does not turn into a click.
    expect(opensDropdown(press("ArrowDown", { altKey: true }), false)).toBe(true);
    expect(opensDropdown(press("ArrowDown"), false)).toBe(false);
    expect(opensDropdown(press("ArrowUp", { altKey: true }), false)).toBe(false);
    expect(opensDropdown(press("ArrowDown", { altKey: true, ctrlKey: true }), false)).toBe(false);
    expect(opensDropdown(press("ArrowDown", { altKey: true, shiftKey: true }), false)).toBe(false);
  });
  it("an_open_dropdown_is_not_opened_again", () => {
    expect(opensDropdown(press("ArrowDown", { altKey: true }), true)).toBe(false);
  });
});

describe("launcherKeys: a press outside the open dropdown", () => {
  const host = (inside: unknown[]) => ({ contains: (n: unknown) => inside.includes(n) });
  it("a_press_outside_the_dropdown_closes_it_and_a_press_in_it_does_not", () => {
    const chip = {};
    const option = {};
    const h = host([chip, option]);
    expect(pressOutside({}, h)).toBe(true);
    expect(pressOutside(chip, h)).toBe(false);
    expect(pressOutside(option, h)).toBe(false);
  });
  it("nothing_open_or_no_target_means_nothing_to_close", () => {
    expect(pressOutside({}, null)).toBe(false);
    expect(pressOutside(null, host([]))).toBe(false);
  });
});

describe("launcherKeys: Tab out of an open dropdown (#317 review)", () => {
  const host = (inside: unknown[]) => ({ contains: (n: unknown) => inside.includes(n) });
  const chip = {};
  const start = {};
  it("focus_that_moves_to_a_control_outside_the_open_dropdown_closes_it", () => {
    expect(focusLeftDrop(start, host([chip]))).toBe(true);
    expect(focusLeftDrop(chip, host([chip]))).toBe(false);
  });
  it("focus_that_goes_nowhere_known_closes_nothing", () => {
    expect(focusLeftDrop(null, host([chip]))).toBe(false);
    expect(focusLeftDrop(start, null)).toBe(false);
  });
  it("a_key_from_outside_the_open_dropdown_is_not_the_dropdown's: Enter on Start starts instead of picking a mode", () => {
    const h = host([chip]);
    expect(openFor("modes", chip, h)).toBe("modes");
    expect(openFor("modes", start, h)).toBeNull();
    expect(openFor(null, start, h)).toBeNull();
    expect(openFor("modes", chip, null)).toBe("modes");
  });
});

describe("launcherKeys: focus goes back to the chip when its dropdown closes", () => {
  it("returns_focus_to_the_chip_that_closed_when_focus_fell_to_the_page", () => {
    for (const list of ["folder", "shells", "agents", "modes"] as const) expect(focusReturn(list, null, true)).toBe(list);
  });
  it("leaves_focus_alone_when_it_is_somewhere_real_or_another_list_took_over_or_nothing_was_open", () => {
    expect(focusReturn("shells", null, false)).toBeNull();
    expect(focusReturn("shells", "agents", true)).toBeNull();
    expect(focusReturn(null, null, true)).toBeNull();
  });
});

describe("launcherKeys: the closing motion", () => {
  it("reduced_motion_closes_at_once_and_otherwise_waits_for_the_shrink", () => {
    expect(exitDelay(true)).toBe(0);
    expect(exitDelay(false)).toBe(EXIT_MS);
  });
  it("waits_exactly_the_exit_token", () => {
    const tokens = readFileSync(new URL("../../styles/tokens.css", import.meta.url), "utf8");
    expect(tokens).toContain(`--dur-exit: ${EXIT_MS}ms`);
  });
});

describe("launcherKeys: which dropdown is drawn, and whether it is shrinking back into its chip", () => {
  it("an_open_dropdown_is_drawn_open", () => {
    expect(menuPresence("shells", null, false)).toEqual({ shown: "shells", closing: false });
    expect(menuPresence("modes", "shells", false)).toEqual({ shown: "modes", closing: false });
  });
  it("a_dropdown_just_closed_stays_drawn_while_it_shrinks", () => {
    expect(menuPresence(null, "agents", false)).toEqual({ shown: "agents", closing: true });
    expect(menuPresence(null, "folder", false)).toEqual({ shown: "folder", closing: true });
  });
  it("reduced_motion_draws_a_closed_dropdown_no_longer", () => {
    expect(menuPresence(null, "agents", true)).toEqual({ shown: null, closing: false });
    expect(menuPresence("agents", null, true)).toEqual({ shown: "agents", closing: false });
  });
  it("nothing_open_and_nothing_left_is_nothing_drawn", () => {
    expect(menuPresence(null, null, false)).toEqual({ shown: null, closing: false });
  });
});

describe("launcherKeys: the sheet holding the focus", () => {
  it("hands it to the prompt, else to an enabled Start, once one is there; Start enabled later (a path check, a bypass ack) counts too", () => {
    expect(sheetHandoff({ onSheet: true, prompt: false, canStart: false })).toBeNull();
    expect(sheetHandoff({ onSheet: true, prompt: true, canStart: false })).toBe("prompt");
    expect(sheetHandoff({ onSheet: true, prompt: false, canStart: true })).toBe("start");
    expect(sheetHandoff({ onSheet: false, prompt: true, canStart: true })).toBeNull();
  });
  it("sends a press on a blank spot back to the control it left (typing would otherwise go nowhere), never focus from outside", () => {
    const prompt = { name: "prompt" };
    const sheet = { contains: (n: unknown) => n === prompt || n === sheet };
    expect(sheetRefocus(sheet, sheet, prompt)).toBe(prompt);
    // From the window behind, at the opening: the sheet keeps it while the lists load.
    expect(sheetRefocus(sheet, sheet, { name: "terminal" })).toBeNull();
    expect(sheetRefocus(sheet, sheet, null)).toBeNull();
    // Focus that landed on a control is no business of this.
    expect(sheetRefocus(prompt, sheet, null)).toBeNull();
  });
});

describe("launcherKeys: settleLists", () => {
  const open: OpenLists = { query: null, shellsOpen: false, agentsOpen: false, modesOpen: true };
  it("clears the mode list once the mode chip is gone, so it cannot reopen by itself with the next agent (#330 review)", () => {
    expect(settleLists(open, false).modesOpen).toBe(false);
  });
  it("keeps the mode list while the chip is there, and returns the same object when nothing changes", () => {
    expect(settleLists(open, true)).toBe(open);
    const closed = { ...open, modesOpen: false };
    expect(settleLists(closed, false)).toBe(closed);
  });
});

describe("launcherKeys: a letter typed on a chip", () => {
  const modes = ["Manual", "Plan", "Auto-edit", "Full auto", "Bypass"];
  it("a_letter_on_an_open_dropdown_moves_the_active_row_to_the_choice (#317)", () => {
    expect(letterPick(modes, 0, "p", true)).toMatchObject({ choose: 1, active: 1 });
    expect(letterPick(modes, 1, "b", true)).toMatchObject({ choose: 4, active: 4 });
  });
  it("a_letter_on_a_closed_chip_changes_the_choice_and_has_no_active_row_to_move", () => {
    expect(letterPick(modes, 0, "p", false)).toMatchObject({ choose: 1, active: null });
  });
  it("a_letter_on_an_open_dropdown_is_not_a_pick_so_focus_stays_in_the_list, one_on_a_closed_chip_is (#330 review)", () => {
    expect(letterPick(modes, 0, "p", true)?.pick).toBe(false);
    expect(letterPick(modes, 0, "p", false)?.pick).toBe(true);
  });
  it("a_key_that_matches_nothing_picks_nothing", () => {
    expect(letterPick(modes, 0, "z", true)).toBeNull();
    expect(letterPick(modes, 0, "Tab", true)).toBeNull();
  });
  it("a_repeated_letter_steps_to_the_next_match_from_the_current_choice", () => {
    expect(letterPick(["Auto-edit", "Full auto", "Auto"], 0, "a", true)).toMatchObject({ choose: 2, active: 2 });
  });
});

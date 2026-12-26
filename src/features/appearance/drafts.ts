import type { Appearance } from "../../generated/Appearance";

/** What a field shows while it is being edited, and why it was refused, if it was. */
export type Draft = { text: string; reason: string | null };

/** What the last Apply of the terminal font did: under way, stored (`failure` null), or refused with why. */
export type FontApply = { name: string; underWay: boolean; failure: string | null };

/** The terminal font chosen in the list and not yet applied (null until one is), and the last Apply. */
export type FontDraft = { choice: string | null; apply: FontApply | null };

export const NO_FONT: FontDraft = { choice: null, apply: null };

/** Chooses a font without saving it. What an earlier Apply did is dropped with another choice, unless it is still under way. */
export function chooseFont(draft: FontDraft, name: string): FontDraft {
  const { apply } = draft;
  return { choice: name, apply: apply && (apply.underWay || apply.name === name) ? apply : null };
}

/**
 * Saves the chosen font. `save` resolves with why it failed, or null. One Apply at a time; the choice stays either way. A
 * success is not reported once another font was chosen meanwhile, but a failure is.
 */
export function applyChosenFont(draft: FontDraft, appearance: Appearance, save: (next: Appearance) => Promise<string | null>, update: (change: (draft: FontDraft) => FontDraft) => void): void {
  const name = draft.choice;
  if (name === null || draft.apply?.underWay) return;
  update((d) => ({ ...d, apply: { name, underWay: true, failure: null } }));
  void save({ ...appearance, terminal_font: { ...appearance.terminal_font, family: name } }).then((failure) =>
    update((d) => ({ ...d, apply: failure === null && d.choice !== name ? null : { name, underWay: false, failure } })),
  );
}

/** The text fields of the dialog. */
export type Field = "size";

export type Drafts = {
  size: Draft;
};

/** The field text for settings that are saved: the size. */
export function draftsOf(a: Appearance): Drafts {
  return {
    size: { text: String(a.terminal_font.size), reason: null },
  };
}

/**
 * The field text after the settings changed (for one, they finished loading). Every field takes the saved value except
 * the one being typed in, so opening the dialog before the settings arrived never saves the empty defaults back.
 */
export function refill(prev: Drafts, a: Appearance, focused: Field | null): Drafts {
  const fresh = draftsOf(a);
  return {
    size: focused === "size" ? prev.size : fresh.size,
  };
}

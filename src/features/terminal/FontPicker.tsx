import { useEffect, useEffectEvent, useId, useRef, useState, type KeyboardEvent } from "react";
import { selectedProps } from "../../components/a11y/SelectedMark";
import type { InstalledFonts } from "../../generated/InstalledFonts";
import type { FontDraft } from "../appearance/drafts";
import { BUNDLED_FONT, filterFontRows, fontRows, fontStack, type FontRow } from "./terminalFont";
import "../settings/Settings.css";
import "./FontPicker.css";

export const SAMPLE_LINE = "0O 1lI {} => ~/src $ git status";

const READING = "Reading the installed fonts…";
const UNLISTED = "Installed fonts can't be listed here, so only Marshell's own are shown.";
const MISSING = `Not found on this PC. ${BUNDLED_FONT} is drawn instead.`;

/** What a key in the search box does. With nothing typed, Esc is left to the page, which closes. */
export function pickerKey(e: { key: string; isComposing?: boolean }, query: string): "next" | "previous" | "pick" | "clear" | null {
  if (e.isComposing) return null;
  if (e.key === "ArrowDown") return "next";
  if (e.key === "ArrowUp") return "previous";
  if (e.key === "Enter") return "pick";
  return e.key === "Escape" && query !== "" ? "clear" : null;
}

/** Brings a row into the list's own view. The page around the list stays where it is, unlike with `scrollIntoView`. */
export function scrollRowIntoList(list: { scrollTop: number; clientHeight: number }, row: { offsetTop: number; offsetHeight: number }) {
  const low = row.offsetTop + row.offsetHeight - list.clientHeight;
  list.scrollTop = Math.min(row.offsetTop, Math.max(list.scrollTop, low));
}

/**
 * The words beside Apply, and whether it is off. `inUse` is the saved font's row and `selected` the chosen one. "Applied" is
 * only said while the applied font is the saved one, so a font something else replaced is never claimed.
 */
function applyStatus(inUse: FontRow, selected: FontRow, apply: FontDraft["apply"]): { tone: "same" | "new" | "applying" | "applied" | "failed"; off: boolean; text: string } {
  if (apply?.underWay) return { tone: "applying", off: true, text: `Applying ${apply.name}…` };
  const same = selected === inUse;
  if (same && apply?.name === inUse.name) return { tone: "applied", off: true, text: `Applied. Your terminals use ${apply.name}.` };
  if (apply && apply.failure !== null) return { tone: "failed", off: same, text: `${apply.name} wasn't applied. ${apply.failure}` };
  if (same) return { tone: "same", off: true, text: `${inUse.name} is already ${inUse.missing ? "your saved font" : "in use"}.` };
  return { tone: "new", off: false, text: `${selected.name} isn't applied yet.` };
}

/**
 * The terminal font as a searchable list, each row drawn in its own font over a sample line. The arrows move through it and
 * Enter or a click chooses, which saves nothing; Apply does. `family` is the saved font, `draft` the choice and the last Apply.
 * `fonts` is null while the installed ones are read. `announce` says what only the page would otherwise show.
 */
export function FontPicker({ family, draft, fonts, onPick, onApply, announce, defaultQuery = "" }: { family: string | null; draft: FontDraft; fonts: InstalledFonts | null; onPick: (family: string) => void; onApply: () => void; announce?: (text: string) => void; defaultQuery?: string }) {
  const uid = useId();
  const inputId = `${uid}-search`;
  const listId = `${uid}-list`;
  const noteId = `${uid}-note`;
  const missingId = `${uid}-missing`;
  const statusId = `${uid}-status`;
  const [query, setQuery] = useState(defaultQuery);
  // The row the arrows are on, by name; null until they are used, and again after typing.
  const [cursor, setCursor] = useState<string | null>(null);
  const list = useRef<HTMLUListElement>(null);
  const root = useRef<HTMLDivElement>(null);

  const { rows, chosen: inUse } = fontRows(family, fonts);
  const selected = rows.find((r) => r.name === draft.choice) ?? inUse;
  const shown = filterFontRows(rows, query);
  const active = shown.find((r) => r.name === cursor) ?? (query.trim() === "" && shown.includes(selected) ? selected : shown[0]);
  const ids = new Map(rows.map((r, i) => [r.name, `${uid}-opt-${i}`]));

  const note = fonts === null ? READING : fonts.listed ? null : UNLISTED;
  const nothing = shown.length === 0 ? `No font matches “${query.trim()}”` : null;
  const describedBy = [note ? noteId : null, shown.some((r) => r.missing) ? missingId : null].filter(Boolean).join(" ");

  const say = useEffectEvent((text: string) => announce?.(text));
  useEffect(() => {
    if (nothing) say(nothing);
  }, [nothing]);
  // The line beside Apply is said once each time it changes to something the person did or got. The reason Apply is off is
  // read with the button.
  const status = applyStatus(inUse, selected, draft.apply);
  const outcome = status.tone === "same" || status.tone === "applying" ? null : status.text;
  useEffect(() => {
    if (outcome) say(outcome);
  }, [outcome]);
  /** The list and Apply together, as far as the window has room. */
  const showPicker = () => root.current?.scrollIntoView({ block: "nearest" });

  const bringIntoList = (row: FontRow) => {
    const element = document.getElementById(ids.get(row.name)!);
    if (list.current && element) scrollRowIntoList(list.current, element);
  };

  // The keys' row (the selected font, until the arrows move) is in view when the list first shows, when the installed fonts
  // arrive around it and when the query is cleared.
  const showActive = useEffectEvent(() => active && bringIntoList(active));
  const unfiltered = query.trim() === "";
  useEffect(() => {
    showActive();
  }, [fonts, unfiltered]);

  const pick = (row: FontRow) => {
    setCursor(row.name);
    onPick(row.name);
    showPicker();
  };

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    const action = pickerKey({ key: e.key, isComposing: e.nativeEvent.isComposing }, query);
    if (action === null) return;
    e.preventDefault();
    if (action === "clear") return setQuery("");
    if (!active) return;
    if (action === "pick") return pick(active);
    const next = shown[(shown.indexOf(active) + (action === "next" ? 1 : -1) + shown.length) % shown.length]!;
    setCursor(next.name);
    bringIntoList(next);
    // The keys are in use, so the page may move to show the list itself.
    showPicker();
  };

  return (
    <div ref={root} className="font-picker">
      <label className="field__label" htmlFor={inputId}>
        Terminal font
      </label>
      {note && (
        <p id={noteId} className="field__help">
          {note}
        </p>
      )}
      <input
        id={inputId}
        type="text"
        className="field__control font-picker__search"
        role="combobox"
        aria-autocomplete="list"
        aria-expanded={shown.length > 0}
        aria-controls={shown.length > 0 ? listId : undefined}
        aria-activedescendant={active ? ids.get(active.name) : undefined}
        aria-describedby={describedBy || undefined}
        placeholder="Search fonts"
        spellCheck={false}
        autoComplete="off"
        value={query}
        onChange={(e) => {
          setQuery(e.target.value);
          setCursor(null);
          if (list.current) list.current.scrollTop = 0;
        }}
        onKeyDown={onKeyDown}
      />
      {nothing ? (
        <p className="field__help">{nothing}</p>
      ) : (
        <ul
          ref={list}
          id={listId}
          className="font-picker__list"
          role="listbox"
          aria-label="Fonts"
          tabIndex={-1}
          // A press on a row keeps the keys in the search box. The list's own scrollbar is left to the pointer.
          onMouseDown={(e) => (e.target as Element).closest('[role="option"]') && e.preventDefault()}
        >
          {shown.map((row) => (
            <li
              key={row.name}
              id={ids.get(row.name)}
              role="option"
              {...selectedProps(row === selected, "selected", "font-picker__option")}
              data-active={row === active || undefined}
              data-missing={row.missing || undefined}
              aria-label={row.missing ? `${row.name}. Saved. ${MISSING}` : undefined}
              style={{ fontFamily: fontStack(row.name) }}
              onClick={() => pick(row)}
            >
              <span className="font-picker__head">
                <span className="font-picker__name">{row.name}</span>
                {/* A saved font that isn't installed is not the one drawn, so it is only called saved. */}
                {row === inUse && <span className="font-picker__tag">{row.missing ? "Saved" : "In use"}</span>}
              </span>
              {row.missing ? (
                <span id={missingId} className="font-picker__note">
                  {MISSING}
                </span>
              ) : (
                <span className="font-picker__sample" aria-hidden="true">
                  {SAMPLE_LINE}
                </span>
              )}
            </li>
          ))}
        </ul>
      )}
      <div className="font-picker__apply-row">
        {/* aria-disabled, not `disabled`: an Apply that turns off under the keyboard keeps it. */}
        <button type="button" className="settings__btn font-picker__apply" data-primary aria-disabled={status.off || undefined} aria-describedby={statusId} onClick={() => !status.off && onApply()}>
          Apply
        </button>
        <p id={statusId} className="font-picker__status" data-tone={status.tone}>
          {status.text}
        </p>
      </div>
    </div>
  );
}

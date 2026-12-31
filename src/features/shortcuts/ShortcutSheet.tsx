import { useId } from "react";
import { COMMANDS, NAV_COMMAND_IDS, shortcutLabel, TERMINAL_COPY, TERMINAL_PASTE, type Command, type Os } from "../../lib/keymap";
import { DEFAULT_NAV_MODIFIER, navModifierLabel, type NavModifier } from "../../lib/navigation/modifier";
import "./ShortcutSheet.css";

type Row = { key: string; label: string; keys: string; bound?: boolean };
type Group = { title: string; rows: Row[] };

const GROUPS: Array<Command["group"]> = ["Terminals", "In the terminal", "Window", "App"];
/** What the key cell says for a command the sheet lists with no key (`Command.onSheet`). */
const NOT_BOUND = "Not bound";
const isNav = (c: Command) => (NAV_COMMAND_IDS as readonly string[]).includes(c.id);

/**
 * The cheat sheet's rows, grouped. The navigation chords come first. With `runs`,
 * only the commands it says the window runs are listed, and a group left empty is dropped: a key that does nothing is not taught.
 * Copy and Paste are no commands: they say what those keys do in a terminal, so they are always there.
 */
export function sheetGroups(os: Os, nav: NavModifier = DEFAULT_NAV_MODIFIER, runs: (id: string) => boolean = () => true): Group[] {
  const mod = navModifierLabel(os, nav);
  const join = (key: string) => (os === "mac" ? `${mod}${key}` : `${mod}+${key}`);
  const row = (c: Command): Row => ({ key: c.id, label: c.label, keys: c.binding ? shortcutLabel(c.binding, os, nav) : NOT_BOUND, bound: c.binding !== undefined });
  const navigation: Group = {
    title: "Navigation",
    rows: [
      ...COMMANDS.filter((c) => isNav(c) && runs(c.id)).map(row),
      ...(runs("nav-next-pane") ? [{ key: "nav-arrows", label: "Move the cursor to the terminal, a list row or a control", keys: join("←↑↓→") }] : []),
    ],
  };
  const terminalKeys: Row[] = [
    { key: "terminal-copy", label: "Copy", keys: shortcutLabel(TERMINAL_COPY, os) },
    { key: "terminal-paste", label: "Paste", keys: shortcutLabel(TERMINAL_PASTE, os) },
  ];
  const rest = GROUPS.map((title): Group => {
    const rows = COMMANDS.filter((c) => c.group === title && (c.binding || c.onSheet) && !isNav(c) && runs(c.id)).map(row);
    return { title, rows: title === "In the terminal" ? [...rows, ...terminalKeys] : rows };
  });
  return [navigation, ...rest].filter((g) => g.rows.length > 0);
}

/**
 * The keyboard shortcuts for this system. Navigation is explained first because it is the one layer that is not a list of
 * commands: it works on a modifier you hold.
 */
export function ShortcutSheet({ os, nav = DEFAULT_NAV_MODIFIER, runs, titleId: givenId }: { os: Os; nav?: NavModifier; runs?: (id: string) => boolean; titleId?: string }) {
  const ownId = useId();
  const titleId = givenId ?? ownId;
  const mod = navModifierLabel(os, nav);
  return (
    <section className="shortcuts" aria-labelledby={titleId}>
      <h2 id={titleId} className="shortcuts__title">
        Keyboard shortcuts
      </h2>
      <p className="shortcuts__intro">
        Hold {mod}, then press Tab or an arrow key. Release to select. Plain Tab, Esc and the arrow keys always go to the program in the terminal.
      </p>
      {sheetGroups(os, nav, runs).map((g) => (
        <div key={g.title} className="shortcuts__group">
          <h3 className="shortcuts__heading">{g.title}</h3>
          <ul className="shortcuts__list">
            {g.rows.map((r) => (
              <li key={r.key} className="shortcuts__row">
                <span className="shortcuts__label">{r.label}</span>
                {r.bound === false ? <span className="shortcuts__keys shortcuts__keys--none">{r.keys}</span> : <kbd className="shortcuts__keys">{r.keys}</kbd>}
              </li>
            ))}
          </ul>
        </div>
      ))}
    </section>
  );
}

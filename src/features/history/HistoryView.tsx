import { Fragment, useEffect, useId, useRef, type KeyboardEvent, type ReactNode } from "react";
import type { Conversation } from "../../generated/Conversation";
import type { HistoryEntry } from "../../generated/HistoryEntry";
import type { Place } from "../../generated/Place";
import type { SearchHit } from "../../generated/SearchHit";
import { AgentMark } from "../../components/AgentMark/AgentMark";
import { Chip } from "../../components/Chip/Chip";
import { commandById, shortcutLabel, type Os } from "../../lib/keymap";
import { ConversationView, type ConversationViewProps } from "./ConversationView";
import { PINNED_GROUP, clientMark, filterOptions, historyAgentLabel, groupByProject, moveSelection, rowAgent, rowMeta, type KnownAgent } from "./historyState";
import { splitSnippet } from "./snippet";
import "./History.css";

export type When = "any" | "today" | "7d" | "30d";
export type FilterName = "agent" | "project" | "branch" | "model" | "tag" | "when" | "place";
/** An unset filter is left out. */
export type HistoryFilters = {
  agent?: string;
  project?: string;
  branch?: string;
  model?: string;
  tag?: string;
  when: When;
  /** Show the bookmarks as rows, one per bookmark, instead of the list. */
  bookmarked: boolean;
  /** Include archived conversations in the list and the search. */
  archived: boolean;
  /** Where the conversation ran. */
  place: "any" | Place;
  /** Include headless runs (`claude -p` and the like), which the list hides by default. */
  headless: boolean;
};
/** Which conversation, and for a search hit the turn it is in. */
export type OpenTarget = { agent: string; session_id: string; turn?: number };

export type HistoryViewProps = {
  entries: HistoryEntry[];
  /** The agents the core knows; undefined until they are read. An own agent's row, a hit's too, takes its name and mark from here (`rowAgent`). */
  agents?: KnownAgent[];
  filters: HistoryFilters;
  query: string;
  /** The search results, or with the Bookmarked filter on and no query the bookmarks, one hit per bookmark; null when the list is showing instead. */
  hits: SearchHit[] | null;
  /** A row's key: a session id in the list, `hitKey(hit)` among hits. */
  selectedId: string | null;
  /** The open conversation, "loading" while it is fetched, `{ error }` when it can't be shown, null when none is open. */
  conversation: Conversation | "loading" | { error: string } | null;
  /** The tab this conversation still runs in, if any does. The open conversation is asked itself, so it needn't be in `entries`. */
  liveTabFor: (e: Pick<HistoryEntry, "agent" | "session_id" | "tab_id">) => string | null;
  now: number;
  os: Os;
  onQuery: (q: string) => void;
  /** An empty value clears the filter. */
  onFilter: (name: FilterName, value: string) => void;
  onToggle: (name: "bookmarked" | "archived" | "headless", on: boolean) => void;
  onSelect: (key: string) => void;
  onOpen: (target: OpenTarget) => void;
  onResume: (target: { agent: string; session_id: string }) => void;
  onGoTo: (tab: string) => void;
  onEscape: () => void;
  /** The progress of the copy of outside conversations while it runs; shown under the filters. Spoken by `LiveHistory`, not here. */
  importLine?: string | null;
  /** The list's text when it has no rows, in place of the default for the state: a failed fetch says why here. */
  emptyText?: string;
  /** Sits at the top of the conversation pane and stays in view while it scrolls: a refusal, or the question before a web link opens. */
  banner?: ReactNode;
  /** A file or web link clicked in assistant text. */
  onLink?: ConversationViewProps["onLink"];
  /** Opens the History settings dialog; without it the header has no button. */
  onSettings?: () => void;
} & Partial<Pick<ConversationViewProps, "resumeWarning" | "onFork" | "onPatch" | "onBookmark" | "onExport" | "onCopyMarkdown" | "onCopyResume" | "onOpenOutside" | "onDelete" | "editor" | "onEditor" | "error" | "tab" | "onTab" | "playableTurns" | "onPlayFrom" | "recording">>;

export const EMPTY_LIST_COPY = "No conversations yet. Claude Code sessions you run in Marshell show up here when their first turn ends.";
export const noHitsCopy = (query: string) => `Nothing matches “${query}”.`;
/** `shortcut` is the label of the "Bookmark this point" key for the OS. */
export const noBookmarksCopy = (shortcut: string) => `No bookmarks yet. Press ${shortcut} in a Claude Code terminal, or bookmark a turn here.`;

/** A hit's row key: one session can match in several turns. */
export const hitKey = (h: Pick<SearchHit, "session_id" | "turn">) => `${h.session_id}:${h.turn}`;

const folderName = (cwd: string) => cwd.split(/[\\/]/).filter(Boolean).pop() ?? cwd;
const noop = () => {};
const UNTITLED = "Untitled conversation";

const PLACE_LABELS: ["any" | Place, string][] = [
  ["any", "Any"],
  ["marshell", "Marshell"],
  ["outside", "Outside Marshell"],
];

const WHEN_LABELS: [When, string][] = [
  ["any", "Any time"],
  ["today", "Today"],
  ["7d", "Last 7 days"],
  ["30d", "Last 30 days"],
];

type Row =
  | { key: string; kind: "entry"; entry: HistoryEntry }
  | { key: string; kind: "hit"; hit: SearchHit };

/** The options of a filter: what the list holds, plus the chosen value even when nothing holds it any more. */
const withCurrent = (list: string[], current: string | undefined) =>
  current && !list.includes(current) ? [...list, current].sort((a, b) => a.localeCompare(b)) : list;

function Snippet({ text }: { text: string }) {
  return (
    <span className="history__snippet" dir="auto">
      {splitSnippet(text).map((s, i) => (s.hit ? <mark key={i}>{s.text}</mark> : <Fragment key={i}>{s.text}</Fragment>))}
    </span>
  );
}

/** The History view: a search box, filters and a grouped listbox of conversations beside the open conversation. Presentational; `LiveHistory` feeds it. */
export function HistoryView(p: HistoryViewProps) {
  const uid = useId();
  const typed = p.query.trim() !== "";
  // Hits show for a search, and for the Bookmarked filter while nothing is typed.
  const searching = p.hits !== null && (typed || p.filters.bookmarked);
  const bookmarkLabel = shortcutLabel(commandById("bookmark")!.binding!, p.os);
  const searchRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const sideRef = useRef<HTMLDivElement>(null);
  const detailRef = useRef<HTMLDivElement>(null);
  const rootRef = useRef<HTMLElement>(null);

  const groups = searching ? [] : groupByProject(p.entries);
  const rows: Row[] = searching
    ? p.hits!.map((hit) => ({ key: hitKey(hit), kind: "hit", hit }))
    : groups.flatMap((g) => g.entries.map((entry): Row => ({ key: entry.session_id, kind: "entry", entry })));
  const keys = rows.map((r) => r.key);
  const domId = (key: string) => `${uid}-opt-${keys.indexOf(key)}`;
  const selected = rows.find((r) => r.key === p.selectedId);

  // Opening the view (Ctrl+Shift+Y, the menu, the palette) puts the cursor in the search box.
  useEffect(() => {
    searchRef.current?.focus();
    searchRef.current?.select();
  }, []);

  // In a narrow view the list is hidden while a conversation is open (and the conversation while none is): focus must follow,
  // or it falls to the page and Esc, which is handled here, never arrives.
  const open = p.conversation !== null;
  useEffect(() => {
    const root = rootRef.current;
    if (!root) return;
    if (open && sideRef.current?.getClientRects().length === 0) detailRef.current?.focus();
    if (!open && !root.contains(document.activeElement)) (listRef.current ?? searchRef.current)?.focus();
  }, [open]);

  useEffect(() => {
    if (p.selectedId === null) return;
    document.getElementById(domId(p.selectedId))?.scrollIntoView?.({ block: "nearest" });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [p.selectedId]);

  const openRow = (r: Row | undefined) => {
    if (!r) return;
    if (r.kind === "hit") p.onOpen({ agent: r.hit.agent, session_id: r.hit.session_id, turn: r.hit.turn });
    else p.onOpen({ agent: r.entry.agent, session_id: r.entry.session_id });
  };

  const onListKey = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "ArrowUp" || e.key === "ArrowDown" || e.key === "Home" || e.key === "End") {
      e.preventDefault();
      const next = moveSelection(keys, p.selectedId, e.key);
      if (next !== null) p.onSelect(next);
    } else if (e.key === "Enter") {
      e.preventDefault();
      openRow(selected);
    }
  };

  const onSearchKey = (e: KeyboardEvent<HTMLInputElement>) => {
    if ((e.key === "ArrowUp" || e.key === "ArrowDown") && keys.length > 0) {
      e.preventDefault();
      listRef.current?.focus();
      const next = moveSelection(keys, p.selectedId, e.key);
      if (next !== null) p.onSelect(next);
    }
  };

  const onRootKey = (e: KeyboardEvent<HTMLElement>) => {
    if (e.key !== "Escape" || e.defaultPrevented) return;
    e.preventDefault();
    p.onEscape();
  };

  const options = filterOptions(p.entries);
  const toggle = (name: "bookmarked" | "archived" | "headless", label: string) => (
    <label className="history__check">
      <input type="checkbox" checked={p.filters[name]} onChange={(e) => p.onToggle(name, e.target.checked)} />
      <span>{label}</span>
    </label>
  );
  const choose = (name: Exclude<FilterName, "when" | "place">, label: string, list: string[], display: (v: string) => string = (v) => v) => {
    const current = p.filters[name];
    return (
      <label className="history__filter">
        <span className="history__filter-label">{label}</span>
        <select className="history__select" value={current ?? ""} onChange={(e) => p.onFilter(name, e.target.value)}>
          <option value="">Any</option>
          {withCurrent(list, current).map((v) => (
            <option key={v} value={v} title={v}>
              {display(v)}
            </option>
          ))}
        </select>
      </label>
    );
  };

  const shown = p.conversation;
  const live = (c: Conversation) => (c.tab_id ? p.liveTabFor(c) : null);
  const shownConversation = typeof shown === "object" && shown !== null && "session_id" in shown ? shown : null;
  const scrollToTurn = selected?.kind === "hit" && shownConversation?.session_id === selected.hit.session_id ? selected.hit.turn : undefined;

  const searchHint = "Search conversations";

  return (
    <section ref={rootRef} className="history" aria-labelledby={`${uid}-title`} onKeyDown={onRootKey}>
      <div className="history__body" data-detail={open ? "open" : undefined}>
        <div ref={sideRef} className="history__side">
          <div className="history__head">
            <h2 className="history__title" id={`${uid}-title`}>
              History
            </h2>
            {p.onSettings && (
              <button type="button" className="conversation__action conversation__action--quiet" onClick={p.onSettings}>
                History settings
              </button>
            )}
            <input
              ref={searchRef}
              className="history__search"
              type="text"
              role="searchbox"
              aria-label="Search conversations"
              placeholder="Search conversations"
              title={searchHint}
              autoComplete="off"
              spellCheck={false}
              dir="auto"
              value={p.query}
              onChange={(e) => p.onQuery(e.target.value)}
              onKeyDown={onSearchKey}
            />
            <div className="history__filters">
              {choose("agent", "Agent", options.agents, historyAgentLabel)}
              {choose("project", "Project", options.projects, folderName)}
              {choose("branch", "Branch", options.branches)}
              {choose("model", "Model", options.models)}
              {choose("tag", "Tag", options.tags)}
              <label className="history__filter">
                <span className="history__filter-label">When</span>
                <select className="history__select" value={p.filters.when} onChange={(e) => p.onFilter("when", e.target.value)}>
                  {WHEN_LABELS.map(([v, label]) => (
                    <option key={v} value={v}>
                      {label}
                    </option>
                  ))}
                </select>
              </label>
              <label className="history__filter">
                <span className="history__filter-label">Where</span>
                <select className="history__select" value={p.filters.place} onChange={(e) => p.onFilter("place", e.target.value)}>
                  {PLACE_LABELS.map(([v, label]) => (
                    <option key={v} value={v}>
                      {label}
                    </option>
                  ))}
                </select>
              </label>
              {toggle("bookmarked", "Bookmarked")}
              {toggle("archived", "Show archived")}
              {toggle("headless", "Show headless runs")}
            </div>
            {p.importLine && <p className="history__meta history__import">{p.importLine}</p>}
          </div>

          {rows.length === 0 ? (
            <p className="history__empty">
              {p.emptyText ??
                (searching ? (typed ? noHitsCopy(p.query) : noBookmarksCopy(bookmarkLabel)) : EMPTY_LIST_COPY)}
            </p>
          ) : (
            <div
              ref={listRef}
              className="history__list"
              role="listbox"
              tabIndex={0}
              aria-label={searching ? (typed ? "Search results" : "Bookmarks") : "Conversations"}
              aria-activedescendant={selected ? domId(selected.key) : undefined}
              onKeyDown={onListKey}
            >
              {searching
                ? rows.map((r) =>
                    r.kind === "hit" ? (
                      <HitRow
                        key={r.key}
                        id={domId(r.key)}
                        hit={r.hit}
                        agents={p.agents}
                        selected={r.key === p.selectedId}
                        onPick={() => {
                          p.onSelect(r.key);
                          openRow(r);
                        }}
                      />
                    ) : null,
                  )
                : groups.map((g, gi) => (
                    <div key={g.project} role="group" aria-labelledby={`${uid}-group-${gi}`}>
                      <h3 className="history__project" id={`${uid}-group-${gi}`} title={g.project === PINNED_GROUP ? undefined : g.project} dir="auto">
                        {g.label}
                      </h3>
                      {g.entries.map((entry) => (
                        <div
                          key={entry.session_id}
                          id={domId(entry.session_id)}
                          role="option"
                          aria-selected={entry.session_id === p.selectedId}
                          className="history__row"
                          onClick={() => {
                            p.onSelect(entry.session_id);
                            p.onOpen({ agent: entry.agent, session_id: entry.session_id });
                          }}
                        >
                          <span className="history__row-title" dir="auto">
                            {entry.title || UNTITLED}
                          </span>
                          <RowMeta of={entry} agents={p.agents} text={rowMeta(entry, p.now)} />
                          {(entry.archived || entry.tags.length > 0 || clientMark(entry.client)) && (
                            <span className="history__chips">
                              {clientMark(entry.client) && <Chip>{clientMark(entry.client)}</Chip>}
                              {entry.archived && <Chip>Archived</Chip>}
                              {entry.tags.map((tag) => (
                                <Chip key={tag}>{tag}</Chip>
                              ))}
                            </span>
                          )}
                        </div>
                      ))}
                    </div>
                  ))}
            </div>
          )}
        </div>

        <div ref={detailRef} className="history__detail" role="region" aria-label="Conversation" tabIndex={0}>
          {/* Only a narrow view shows it (History.css): there the list is hidden while a conversation is open. With one open,
              `onEscape` closes it. */}
          {open && (
            <button type="button" className="history__back" onClick={p.onEscape}>
              Back to conversations
            </button>
          )}
          {p.banner && <div className="history__banner">{p.banner}</div>}
          {shown === null ? (
            <p className="history__empty">Choose a conversation to read it.</p>
          ) : shown === "loading" ? (
            <p className="history__empty">
              Loading conversation…
            </p>
          ) : "error" in shown ? (
            <p className="history__empty">
              {shown.error}
            </p>
          ) : (
            <ConversationView
              conversation={shown}
              scrollToTurn={scrollToTurn}
              liveTab={live(shown)}
              resumeWarning={p.resumeWarning}
              onResume={() => p.onResume({ agent: shown.agent, session_id: shown.session_id })}
              onGoTo={p.onGoTo}
              onLink={p.onLink}
              onFork={p.onFork ?? noop}
              onPatch={p.onPatch ?? noop}
              onBookmark={p.onBookmark ?? noop}
              onExport={p.onExport ?? noop}
              onCopyMarkdown={p.onCopyMarkdown ?? noop}
              onCopyResume={p.onCopyResume ?? noop}
              onOpenOutside={p.onOpenOutside ?? noop}
              onDelete={p.onDelete ?? noop}
              editor={p.editor ?? null}
              onEditor={p.onEditor ?? noop}
              error={p.error}
              tab={p.tab}
              onTab={p.onTab}
              playableTurns={p.playableTurns}
              onPlayFrom={p.onPlayFrom}
              recording={p.recording}
            />
          )}
        </div>
      </div>
    </section>
  );
}

/** A row's meta line, a conversation's or a hit's, led by the own agent the conversation ran as, if it ran as one. */
function RowMeta({ of, agents, text }: { of: HistoryEntry | SearchHit; agents: KnownAgent[] | undefined; text: string }) {
  const agent = rowAgent(of, agents);
  const meta = (
    <span className="history__meta" dir="auto">
      {text}
    </span>
  );
  if (agent === null) return meta;
  const mark = <AgentMark agent={agent.mark} size={12} />;
  return (
    <span className="history__row-line">
      <span className="history__agent">
        {/* An own agent's generic mark says nothing the name doesn't; a vendor's mark (the harness of a deleted one) is read out. */}
        {agent.mark === "generic" ? <span aria-hidden="true">{mark}</span> : mark}
        <span className="history__agent-name" dir="auto">
          {agent.name}
        </span>
      </span>{" "}
      {meta}
    </span>
  );
}

function HitRow({ id, hit, agents, selected, onPick }: { id: string; hit: SearchHit; agents: KnownAgent[] | undefined; selected: boolean; onPick: () => void }) {
  return (
    <div id={id} role="option" aria-selected={selected} className="history__row" onClick={onPick}>
      <span className="history__row-title" dir="auto">
        {hit.title || UNTITLED}
      </span>
      <Snippet text={hit.snippet} />
      <RowMeta of={hit} agents={agents} text={`${folderName(hit.cwd)} · turn ${hit.turn + 1}`} />
    </div>
  );
}

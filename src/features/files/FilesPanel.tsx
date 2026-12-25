import { type KeyboardEvent as ReactKeyboardEvent, type ReactNode, type Ref, useEffect, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { MenuItem } from "../../components/ContextMenu/menuKeys";
import { ContextMenu } from "../../components/ContextMenu/ContextMenu";
import type { TreePosition } from "../../generated/TreePosition";
import type { TreeState } from "../../generated/TreeState";
import type { TreeView } from "../../generated/TreeView";
import type { Os } from "../../lib/keymap";
import { useChangesSettings } from "../changes/changesSettings";
import { connectedToGithub } from "../changes/pullModel";
import { useGithub } from "../changes/useGithub";
import { focusPane } from "../pane/focusPane";
import { panelOfPath } from "../pane/panels";
import { HeaderSlot, toolsSlot } from "../preview/headerSlot";
import { cachedFileListNow, fileListFor, folderName } from "../preview/quickFiles";
import { listTree, searchFiles } from "./filesApi";
import { afterOpen, COLLAPSED, filterTakesKeyboard, followTarget, keyboardToFile, openHow, rowOpens, treeAfter } from "./filesActions";
import { FileTree } from "./FileTree";
import { FilesBusy } from "./FilesBusy";
import { filesWait, focusToFilter, listFailed, useShownAfter } from "./filesWait";
import { FilesBody } from "./FilesBody";
import { filterMode, LONG_NOTE, namesNote, searchNote, SHORT_NOTE } from "./filterText";
import { PathBar } from "./PathBar";
import { pathSegments } from "./pathSegments";
import { revealFile } from "./reveal";
import { SearchResults } from "./SearchResults";
import { TreeFilter } from "./TreeFilterBox";
import { filterRows } from "./treeFilter";
import { TREE } from "./treeLayout";
import { treeMenuItems, type TreeChoice } from "./treeMenu";
import { absoluteOf, type TreeMove, type TreeRow } from "./treeModel";
import { useSearch } from "./useSearch";
import { useTree, type TreeSource } from "./useTree";

/** What the window can ask of the panel. The panel is mounted while Files is on screen. */
export type FilesPanelHandle = {
  /** Shows or hides the tree (in the narrow layout, the tree that takes the file's place). Returns whether it shows now. */
  toggleTree(): boolean;
  collapseAll(): void;
  /** In the narrow layout, puts the file in front of the tree: an open the person asked for, whose keyboard is still in the tree. */
  showFile(): void;
};

export type FilesPanelProps = {
  session: string;
  /** The session's saved tree: its root and open folders. */
  saved: TreeState | undefined;
  /** The window's tree view: hidden, and its width. */
  treeView: TreeView;
  position: TreePosition;
  os: Os;
  /** The user's home folder, so a file under it and outside the project starts the path bar at `~`; null until it is known. */
  home?: string | null;
  /** Where the session is now (`placeKeyOf`): a change makes the tree read again at once. Null or absent when the window doesn't know. */
  place?: string | null;
  /** The path of the Files panel's selected tab, or null with no tab. */
  activePath: string | null;
  /** Where "Paste path into" goes: the session on screen, with the reason it can't take one. */
  pasteTo: { name: string; refused?: string } | null;
  /** The tab body: the kept tabs or the empty state. */
  file: ReactNode;
  onSaved(session: string, tree: TreeState): void;
  onTreeView(view: Partial<TreeView>): void;
  /** Opens a file of the tree (absolute path), as a preview tab unless `keep`. */
  onOpen(o: { path: string; line?: number; keep: boolean }): void;
  onPaste(path: string): void;
  /** Esc in the tree, the results or an empty filter: the keyboard goes back to the terminal. */
  onEscape(): void;
  announce(text: string): void;
  ref?: Ref<FilesPanelHandle>;
};

const BAR_ITEMS: MenuItem[] = [
  { id: "copy-path" satisfies TreeChoice, label: "Copy path" },
  { id: "copy-relative" satisfies TreeChoice, label: "Copy relative path" },
];

/** The path bar's menu: Copy relative path only for a file inside the project folder, as nothing else has one. */
export const barItems = (relative: string | null): MenuItem[] => (relative === null ? BAR_ITEMS.slice(0, 1) : BAR_ITEMS);

type Anchor = { x: number; y: number };

/**
 * The Files panel: the path bar over the open file, and the tree (or a search's results) with its filter box beside it, laid out
 * by `FilesBody`. The tree is the session's: its folders are read by `useTree` and saved with the session; whether it shows and its
 * width are the window's. Opening, pasting and the keyboard's hand-offs go to the window through the props.
 */
export function FilesPanel(p: FilesPanelProps) {
  const { session, treeView, os, activePath, announce } = p;
  const windows = os === "windows";
  const box = useRef<HTMLDivElement>(null);
  const filterBox = useRef<HTMLInputElement>(null);
  const pointer = useRef(false);
  const [size, setSize] = useState({ width: 800, rtl: false });
  const [overlay, setOverlay] = useState(activePath === null);
  const [text, setText] = useState("");
  const [focusedPath, setFocusedPath] = useState<string | null>(null);
  const [filterOpen, setFilterOpen] = useState<ReadonlySet<string>>(new Set());
  const [rowMenu, setRowMenu] = useState<{ row: TreeRow; anchor: Anchor; opener: HTMLElement } | null>(null);
  const [tools, setTools] = useState<HTMLElement | null>(null);
  const [barMenu, setBarMenu] = useState<{ anchor: Anchor; opener: HTMLElement } | null>(null);

  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    const measure = () => setSize((s) => {
      const next = { width: el.clientWidth, rtl: getComputedStyle(el).direction === "rtl" };
      return s.width === next.width && s.rtl === next.rtl ? s : next;
    });
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  const narrow = size.width < TREE.narrow;
  // The narrow tree follows the open file and the layout (`treeAfter`). Settled while rendering, not in an effect, so no frame is
  // drawn with a new file inert under the tree: what moves the keyboard to the file next finds it usable.
  const [seen, setSeen] = useState({ path: activePath, narrow });
  if (seen.path !== activePath || seen.narrow !== narrow) {
    const now = { path: activePath, narrow };
    setSeen(now);
    // Read while rendering: an open the person asked for has moved the keyboard out of the tree by now, a background one hasn't.
    const keyboardInTree = box.current?.querySelector(".files-body__tree")?.contains(document.activeElement) ?? false;
    setOverlay(treeAfter(overlay, seen, now, keyboardInTree));
  }
  const shown = !treeView.hidden && (!narrow || overlay);

  const source = useMemo<TreeSource>(() => ({ list: (asks, signal) => listTree(session, asks, signal) }), [session]);
  // `place` is where the core says the tab is now: the tree reads it again the moment it changes, and still polls for edits.
  const tree = useTree({ session, source, saved: p.saved, drawn: shown, place: p.place, onSaved: p.onSaved });
  // Whether the checkout's origin is on GitHub, by the Changes panel's own detection, for the filter box's placeholder.
  const { settings } = useChangesSettings();
  const github = useGithub(session, shown, null, settings?.pull_requests ?? false, p.place);
  const root = tree.root;

  const mode = filterMode(text);
  const search = useSearch({ tab: session, root, query: mode.kind === "search" ? mode.query : null, run: searchFiles });
  const [names, setNames] = useState<{ files: string[]; truncated: boolean; root: string } | "loading" | "error">(() => {
    // Starts from the cached list, so the first key after a mount does not blank the tree when the list is already there.
    const cached = cachedFileListNow(session, root);
    return cached ? { files: cached.files, truncated: cached.truncated, root: cached.root } : "loading";
  });
  const namesState = names === "loading" || names === "error" ? names : "ready";
  // When the tree's root moves (not when the mode flips) the old folder's rows are not the new one's: listed again.
  const rootSeen = useRef(root);
  useEffect(() => {
    if (rootSeen.current === root) return;
    rootSeen.current = root;
    setNames("loading");
  }, [root]);
  useEffect(() => {
    if (mode.kind !== "names") return;
    let live = true;
    // Listed again when the tree's root moves, so the rows are the new folder's.
    fileListFor(session, root).then(
      (l) => live && setNames({ files: l.files, truncated: l.truncated, root: l.root }),
      () => live && setNames("error"),
    );
    return () => {
      live = false;
    };
  }, [session, mode.kind, root]);
  const namesQuery = mode.kind === "names" ? mode.query : null;
  const filtered = useMemo(
    () => (namesQuery !== null && typeof names !== "string" ? { ...filterRows(names.files, namesQuery, filterOpen), listCut: names.truncated } : null),
    [namesQuery, names, filterOpen],
  );
  const rows = filtered ? filtered.rows : tree.rows;

  const selected = followTarget(root, activePath, windows);
  // The tree follows the open file: its folders open, its row is marked and comes into view.
  useEffect(() => {
    if (selected === null) return;
    tree.reveal(selected);
    setFocusedPath(selected);
  }, [selected]); // eslint-disable-line react-hooks/exhaustive-deps

  // A name list's rows are relative to the root they were listed under: the tree's, except for the moment after a `cd`.
  const base = filtered && typeof names !== "string" ? names.root : root;
  const abs = (rel: string) => (base === null ? rel : absoluteOf(base, rel, windows));
  const sepOf = (rel: string) => (windows ? rel.replace(/\//g, "\\") : rel);

  // The narrow tree makes the file inert, which drops the keyboard to the page when it was in the file: the filter box takes it instead.
  const filterWants = useRef(false);
  const openNarrowTree = () => {
    // A tool in the path bar counts as the file: the tools go with the file when the tree covers it.
    const at = document.activeElement;
    const focusInFile = (box.current?.querySelector(".files-body__file")?.contains(at) ?? false) || (tools?.contains(at) ?? false);
    filterWants.current = filterTakesKeyboard({ narrow, opening: true, focusInFile });
    setOverlay(true);
  };
  useLayoutEffect(() => {
    if (!shown || !filterWants.current) return;
    filterWants.current = false;
    filterBox.current?.focus();
  }, [shown]);

  const toggleTree = (): boolean => {
    if (narrow) {
      const next = treeView.hidden ? true : !overlay;
      if (treeView.hidden) p.onTreeView({ hidden: false });
      if (next && !shown) openNarrowTree();
      else setOverlay(next);
      return next;
    }
    p.onTreeView({ hidden: !treeView.hidden });
    return treeView.hidden;
  };
  const collapseAll = () => {
    tree.collapseAll();
    announce(COLLAPSED);
  };
  // Only the narrow layout reads this; the wide one draws the tree beside the file whatever it holds.
  const showFile = () => setOverlay(false);
  useImperativeHandle(p.ref, () => ({ toggleTree, collapseAll, showFile }));

  /** Opens the file at `path`, from a tree row, a menu or a search result. */
  const openAt = (path: string, how: "click" | "enter" | "double" | "space", line?: number) => {
    p.onOpen({ path, keep: keyboardToFile(how), ...(line === undefined ? {} : { line }) });
    // In the narrow layout the tree gives way to the file; Space leaves the keyboard on the path bar's tree button, not in the editor.
    // An HTML file opens in Browser: the keyboard goes there on Enter, and the tree stays.
    const after = afterOpen(how, { narrow, panel: panelOfPath(path) });
    if (after.close) setOverlay(false);
    if (after.focus === "tree-button") box.current?.querySelector<HTMLElement>("[data-tree-button]")?.focus();
    else if (after.focus !== null) focusPane(after.focus);
  };
  const openFile = (rel: string, how: "click" | "enter" | "double" | "space") => openAt(abs(rel), how);
  /** Opens a row of the tree. Only a file row opens: a link row is never opened, whichever way the open came. */
  const open = (rel: string, how: "click" | "enter" | "double" | "space") => {
    if (rowOpens(rows.find((r) => r.path === rel))) openFile(rel, how);
  };

  const move = (m: TreeMove) => {
    if (!m) return;
    if (m.type === "focus") {
      const r = rows[m.index];
      if (r) setFocusedPath(r.path);
    } else if (m.type === "expand" || m.type === "collapse") {
      if (filtered) {
        setFilterOpen((s) => {
          const next = new Set(s);
          if (m.type === "expand") next.add(m.path);
          else next.delete(m.path);
          return next;
        });
      } else if (m.type === "expand") tree.expand(m.path);
      else tree.collapse(m.path);
    } else if (m.type === "open") {
      open(m.path, openHow(m.keep, pointer.current));
    } else if (m.type === "filter") {
      filterBox.current?.focus();
      filterBox.current?.select();
    }
  };

  const copy = (value: string, said: string, failed: string) => void navigator.clipboard.writeText(value).then(() => announce(said), () => announce(failed));
  const copyPath = (path: string) => copy(path, "Copied the path.", "Couldn't copy the path.");
  const copyRelative = (rel: string) => copy(sepOf(rel), "Copied the relative path.", "Couldn't copy the relative path.");

  const runRowMenu = (id: string) => {
    const m = rowMenu;
    setRowMenu(null);
    if (!m) return;
    m.opener.focus();
    const choice = id as TreeChoice;
    const path = abs(m.row.path);
    if (choice === "open") open(m.row.path, "enter");
    else if (choice === "paste") p.onPaste(path);
    else if (choice === "copy-path") copyPath(path);
    else if (choice === "copy-relative") copyRelative(m.row.path);
    else if (choice === "reveal") void revealFile(path, announce);
  };
  const runBarMenu = (id: string) => {
    const m = barMenu;
    setBarMenu(null);
    if (!m) return;
    m.opener.focus();
    const target = activePath ?? root;
    if (target === null) return;
    if (id === "copy-path") copyPath(target);
    else if (id === "copy-relative" && selected !== null) copyRelative(selected);
  };

  const revealFolder = (folder: string) => {
    if (treeView.hidden) p.onTreeView({ hidden: false });
    if (narrow && !shown) openNarrowTree();
    if (folder !== "") {
      tree.reveal(folder);
      setFocusedPath(folder);
    }
  };

  // Esc in the tree or the results: the keyboard goes back to the terminal. In the narrow layout FilesBody closes the tree first.
  const onTreeKey = (e: ReactKeyboardEvent<HTMLElement>) => {
    if (e.key !== "Escape" || e.defaultPrevented || narrow) return;
    e.preventDefault();
    e.stopPropagation();
    p.onEscape();
  };
  // Esc in a box with text clears it and only that: FilesBody's Esc (the narrow tree closing) is for the other cases.
  const onFilterKey = (e: ReactKeyboardEvent<HTMLElement>) => {
    if (e.key === "Escape" && text !== "") e.stopPropagation();
  };
  const toRows = () => box.current?.querySelector<HTMLElement>('[role="tree"] [role="treeitem"][tabindex="0"]')?.focus();

  // What Files waits for: the old note and the old rows are gone at once, the ring comes after 150 ms.
  const searchBusy = search.busy && tree.noFolder === null;
  const wait = filesWait({ mode, names: namesState, searchBusy });
  const ringShown = useShownAfter(wait !== null);
  const focusInTree = useRef(false);
  const waited = useRef(false);
  // React removes the focused row before any effect runs, so the ref (not `document.activeElement`) says focus was in the rows.
  useLayoutEffect(() => {
    const waitBegan = wait !== null && !waited.current;
    waited.current = wait !== null;
    if (focusToFilter({ waitBegan, focusWasInTree: focusInTree.current })) {
      filterBox.current?.focus();
      focusInTree.current = false;
    }
  }, [wait !== null]); // eslint-disable-line react-hooks/exhaustive-deps

  // Under the filter box: what the filter or search says, else the core's note that the launch folder shows because the directory is gone.
  const note =
    (wait !== null
      ? null
      : mode.kind === "short"
        ? SHORT_NOTE
        : mode.kind === "long"
          ? LONG_NOTE
          : mode.kind === "search"
            ? searchNote(search.reply, mode.query, search.failed)
            : mode.kind === "names" && namesState === "error"
              ? listFailed(root === null ? null : folderName(root))
              : filtered
                ? namesNote({ matches: filtered.matches, capped: filtered.capped, listCut: filtered.listCut }, namesQuery ?? "")
                : null) ??
    (wait === null && tree.noFolder === null ? (tree.failed ? listFailed(root === null ? null : folderName(root)) : tree.note) : null);

  const filter = (
    <div onKeyDown={onFilterKey}>
      <TreeFilter value={text} github={connectedToGithub(github.reply)} onChange={setText} onEscape={() => !narrow && p.onEscape()} onDown={toRows} inputRef={filterBox} />
      {note && (
        <p className="file-tree__none" style={{ paddingBlock: "var(--space-2)", paddingInline: "var(--space-3)" }}>
          {note}
        </p>
      )}
    </div>
  );

  const reply = search.reply;
  const body =
    wait !== null ? (
      <div className="files-wait" aria-busy="true">
        {ringShown && <FilesBusy text={wait} />}
      </div>
    ) : mode.kind === "search" && tree.noFolder === null ? (
      reply ? (
        <SearchResults
          reply={reply}
          rtl={size.rtl}
          // A result's path is relative to the root it was found under, which a `cd` can have moved since.
          onOpen={(path, line, keep) => openAt(absoluteOf(reply.root, path, windows), openHow(keep, pointer.current), line)}
          onFilter={() => filterBox.current?.focus()}
          announce={announce}
          keyboardHere={() => box.current?.contains(document.activeElement) ?? false}
        />
      ) : null
    ) : (
      <FileTree
        rows={rows}
        rootName={root === null ? "" : folderName(root)}
        noFolder={tree.noFolder}
        selectedPath={selected}
        focusedPath={focusedPath}
        rtl={size.rtl}
        onMove={move}
        onFocusRow={setFocusedPath}
        onMenu={(row, anchor, opener) => setRowMenu({ row, anchor, opener })}
        onDoubleOpen={(path) => open(path, "double")}
      />
    );
  const treeNode = (
    <div
      style={{ display: "contents" }}
      onClickCapture={() => (pointer.current = true)}
      onKeyDownCapture={() => (pointer.current = false)}
      onKeyDown={onTreeKey}
      onFocusCapture={() => (focusInTree.current = true)}
      onBlurCapture={(e) => {
        // A row removed with focus on it blurs with nothing to receive it and is gone from the page: that is not focus leaving.
        const to = e.relatedTarget as Node | null;
        if (to !== null ? !e.currentTarget.contains(to) : (e.target as Node).isConnected) focusInTree.current = false;
      }}
    >
      {body}
    </div>
  );

  const segments = pathSegments(root, activePath, { windows, home: p.home ?? null });
  const pathBar = (
    <PathBar
      segments={segments}
      windows={windows}
      treeShown={shown}
      onReveal={revealFolder}
      onCollapseAll={collapseAll}
      onToggleTree={toggleTree}
      onMenu={(anchor, opener) => setBarMenu({ anchor, opener })}
      toolsRef={setTools}
    />
  );
  const position: TreePosition = p.position;
  return (
    <HeaderSlot value={toolsSlot(tools, narrow && shown)}>
      <div ref={box} className="files-panel" style={{ display: "grid", blockSize: "100%", minInlineSize: 0, minBlockSize: 0 }}>
        <FilesBody
          tree={treeNode}
          filter={filter}
          file={p.file}
          pathBar={pathBar}
          shown={!treeView.hidden}
          position={position}
          width={treeView.width}
          panelWidth={size.width}
          rtl={size.rtl}
          overlayOpen={overlay}
          onWidth={(w) => p.onTreeView({ width: w })}
          onOverlay={(next) => {
            setOverlay(next);
            // The tree that had the keyboard is gone: it goes to the file.
            if (!next) focusPane("files");
          }}
        />
        {rowMenu && (
          <ContextMenu
            label={`Menu for ${rowMenu.row.name}`}
            items={treeMenuItems(rowMenu.row, { pasteTo: p.pasteTo, os })}
            anchor={rowMenu.anchor}
            onRun={runRowMenu}
            onClose={({ refocus }) => {
              const m = rowMenu;
              setRowMenu(null);
              if (refocus) m.opener.focus();
            }}
          />
        )}
        {barMenu && (
          <ContextMenu
            label="Path menu"
            items={barItems(selected)}
            anchor={barMenu.anchor}
            onRun={runBarMenu}
            onClose={({ refocus }) => {
              const m = barMenu;
              setBarMenu(null);
              if (refocus) m.opener.focus();
            }}
          />
        )}
      </div>
    </HeaderSlot>
  );
}

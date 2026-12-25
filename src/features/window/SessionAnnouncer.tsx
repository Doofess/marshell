import { useEffect, useRef } from "react";
import { Announcer, useAnnouncer } from "../../components/a11y/Announcer";
import { ANNOUNCE_INTERVAL_MS, type AnnounceMode, type Announcer as Voice } from "../../components/a11y/announce-policy";
import type { RowModel } from "../sidebar/types";
import { announcementStep, coveredByNotice, laneAnnouncement, statusSentence, type Announced, type Notice, type SayInTurn } from "./announce";

/**
 * The window's single live region (built on the shared Announcer). It is empty on the first render, so nothing is read out
 * as the window opens, and it says something only when focus moves, or the focused session starts waiting, stops or ends.
 * The prompt lines in the panes are plain text; this is the one place anything is announced. `statusRequest` is a counter
 * the "Read the focused session's status" command bumps; each bump reads the focused session's state aloud.
 * `sayRef` is filled with a way to say a sentence in its turn (`SayInTurn`), past the toast and the notice.
 */
export function SessionAnnouncer({ row, mode = "needs-you", statusRequest = 0, needsYou, notice, sayRef }: { row: RowModel | null; mode?: AnnounceMode; statusRequest?: number; needsYou?: number; notice?: Notice | null; sayRef?: { current: SayInTurn | null } }) {
  const { announcer, message } = useAnnouncer();
  /** What the announcer was last given and is holding until its interval ends: it can't be asked for it. */
  const held = useRef<Parameters<Voice["say"]> | null>(null);
  const say: Voice["say"] = (text, opts) => {
    announcer.say(text, opts);
    held.current = announcer.pendingDelay() === null ? null : [text, opts];
  };
  useEffect(() => {
    if (!sayRef) return;
    const waiting = new Map<string, { text: string; turn: () => boolean }>();
    /** When the announcer last started a message. */
    let started = Number.NEGATIVE_INFINITY;
    let timer: ReturnType<typeof setTimeout> | undefined;
    // Guard: the announcer holds one message and the latest wins, so what waits here is handed over only where it starts
    // at once. It never takes the held place of a sentence that answers the person, and none takes its own (#548).
    const next = () => {
      clearTimeout(timer);
      const [first] = waiting;
      if (!first) return;
      announcer.flush();
      const wait = announcer.pendingDelay() ?? started + ANNOUNCE_INTERVAL_MS - Date.now();
      if (wait > 0) {
        timer = setTimeout(next, wait);
        return;
      }
      const [key, { text, turn }] = first;
      waiting.delete(key);
      // Words just said aren't said again: the announcer drops them.
      if (turn()) say(text);
      next();
    };
    /** For a press that asked for it: assertive, so it starts now, and said though it was just said. */
    const atOnce = (text: string) => {
      const other = announcer.pendingDelay() === null ? null : held.current;
      say(text, { priority: "assertive", repeat: true });
      // Guard: an assertive message makes the announcer drop what it holds, so it is given that again (#548).
      if (other) say(...other);
    };
    const off = announcer.subscribe(() => (started = Date.now()));
    sayRef.current = (key, text, turn, now) => {
      if (now) {
        waiting.delete(key);
        if (turn()) atOnce(text);
      } else waiting.set(key, { text, turn });
      next();
    };
    return () => {
      off();
      clearTimeout(timer);
      sayRef.current = null;
    };
  }, [announcer, sayRef]);
  const said = useRef<Announced | null>(null);
  const heardNotice = useRef(notice?.id);
  useEffect(() => {
    const step = announcementStep(said.current, row, mode);
    said.current = step.said;
    if (step.text && !coveredByNotice(notice, heardNotice.current)) say(step.text);
  }, [row?.id, row?.status, row?.name, mode]); // eslint-disable-line react-hooks/exhaustive-deps -- the row's other fields never change what is said
  // A request arriving in a session that is not focused still needs you: say how many now do.
  const lane = useRef<number | null>(null);
  useEffect(() => {
    if (needsYou === undefined) return;
    const text = laneAnnouncement(lane.current, needsYou);
    lane.current = needsYou;
    if (text && mode !== "on-request") say(text);
  }, [needsYou]); // eslint-disable-line react-hooks/exhaustive-deps
  const lastRequest = useRef(statusRequest);
  useEffect(() => {
    if (statusRequest === lastRequest.current) return;
    lastRequest.current = statusRequest;
    say(statusSentence(row), { repeat: true });
  }, [statusRequest]); // eslint-disable-line react-hooks/exhaustive-deps
  // A receipt shown on screen ("Closed Shell 1.") is also said here, so it needs no live region of its own.
  useEffect(() => {
    heardNotice.current = notice?.id;
    if (notice) say(notice.text, { repeat: true });
  }, [notice?.id]); // eslint-disable-line react-hooks/exhaustive-deps -- a new id is a new notice
  return <Announcer message={message} className="window__announcer" data-session-announcer />;
}

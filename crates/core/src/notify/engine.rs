//! The rules for when a banner, a sound or a taskbar flash is wanted. Pure: it is handed snapshots, the
//! open permission holds, the settings, the time of day and an `Instant`, and returns what to tell the
//! user. Nothing here reads a clock or sleeps, so the tests drive time by hand.

use super::copy::{self, Kind, Who};
use super::{Banner, NotifyRequest, SoundKind};
use crate::registry::ReportedWaits;
use stackade_protocol::api::{
    Attention, CommandState, LiveState, NotifyChannel, NotifySettings, QuietHours, SessionInfo, SessionState,
    SessionsSnapshot, UiView,
};
use stackade_protocol::hook::PermissionView;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// A Done is only worth a banner for a tab that has been out of sight for longer than this.
const DONE_MIN_BACKGROUND: Duration = Duration::from_secs(30);
/// Events of one category that follow the first within this window fold into one banner.
const BATCH_WINDOW: Duration = Duration::from_secs(3);
/// A category plays at most one sound in this time.
const SOUND_GAP: Duration = Duration::from_secs(3);
/// A wait that came while the window wasn't in front, with the window not visited for this long, gets one reminder.
const ESCALATE_AFTER: Duration = Duration::from_secs(60);
/// How long a wait that the harness reported is held back for the words of its hook, and at most one look more. In every
/// recording (2026-12-30 and 31, #796) Claude Code's request came 62 to 75 ms after its report, and the slowest hook of
/// any report 186 ms after it. Codex CLI's comes 24 to 42 ms before its report, and Antigravity's status line, which has no
/// words, 53 to 254 ms after it.
const WORDS_COME_LATE: Duration = Duration::from_millis(500);
/// The last waits of a tab that were told, by their times: one that shows again is not told again.
const MAX_TOLD: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Cat {
    NeedsYou,
    Done,
    Error,
    /// A recognised harness's process exited, whatever its exit code. It has the switches and the sound of Done.
    Stopped,
}

impl Cat {
    fn sound(self) -> SoundKind {
        match self {
            Cat::NeedsYou => SoundKind::NeedsYou,
            Cat::Done | Cat::Stopped => SoundKind::Done,
            Cat::Error => SoundKind::Error,
        }
    }

    /// The kind of banner, and of what folds into one.
    fn kind(self) -> Kind {
        match self {
            Cat::NeedsYou => Kind::NeedsYou,
            Cat::Done => Kind::Done,
            Cat::Error => Kind::Error,
            Cat::Stopped => Kind::Stopped,
        }
    }
}

/// What a tab was last seen to be doing, for telling a new event from the same one seen again.
struct Live {
    state: LiveState,
    phrase: String,
    since_ms: u64,
    /// Its Done is one that background work brought (`LiveStatus::woken`).
    woken: bool,
}

/// One wait for the user: a permission request, a question or terminal attention.
struct Wait {
    permission: bool,
    terminal: bool,
    /// The harness's own prompt, beside a live status (`follow`).
    prompt: bool,
    /// The time it was first seen with, by which it is known, and the one its row has now.
    since_ms: u64,
    row_ms: u64,
    /// The holds seen for this wait. A hold not in here is another request.
    rids: HashSet<String>,
    /// Since when it is held back for its hook's words (`WORDS_COME_LATE`). None once it is told.
    held: Option<Instant>,
    /// It wasn't told, as the window was in front. Another call of its terminal program after that still is (#810).
    dropped: bool,
    /// When that program last called, as of the last look (`ReportedWaits::called`).
    called_ms: Option<u64>,
}

impl Wait {
    /// Whether `entry` is of this wait.
    fn is_of(&self, entry: &Entry) -> bool {
        self.terminal == entry.terminal && self.since_ms == entry.since_ms
    }
}

struct Tab {
    who: Who,
    muted: bool,
    live: Option<Live>,
    wait: Option<Wait>,
    /// The times of the last waits that were told, as their rows had them (`MAX_TOLD`). With requests open beside each
    /// other, one that was told shows again once another one's prompt is over (`registry::joined`).
    told: Vec<u64>,
    /// `ReportedWaits::closed` at the last look: as that wait is back, it goes on with the reminder it had.
    closed: Option<u64>,
    done_since: Option<u64>,
    error_since: Option<u64>,
    /// `ReportedWaits::passed` at the last look.
    passed: Option<u64>,
    /// The row was Running a recognised harness at the last look, so its end is a stop. StackADE shows no status for
    /// one, so this is all the engine follows of it.
    recognised: bool,
    /// The recognised harness the row was launched as was running at the last look (not typed into its shell).
    launched: bool,
    /// A recognised harness left the foreground of the shell while a command still ran: a stop once the prompt is back.
    pending_stop: bool,
    /// The recognised harness stopped, and the row has not started again: what a collected stopped notice checks.
    stopped: bool,
    /// When the engine first saw the tab (or started): how long it has been out of sight, with no view.
    born: Instant,
    /// The last moment the tab was in view (window focused, tab visible).
    last_seen: Option<Instant>,
}

impl Tab {
    fn new(born: Instant) -> Tab {
        Tab {
            who: Who {
                tab_id: String::new(),
                name: String::new(),
                project: String::new(),
                folder: String::new(),
                harness: None,
            },
            muted: false,
            live: None,
            wait: None,
            told: Vec::new(),
            closed: None,
            done_since: None,
            error_since: None,
            passed: None,
            recognised: false,
            launched: false,
            pending_stop: false,
            stopped: false,
            born,
            last_seen: None,
        }
    }

    /// The turn that ended at `since_ms`, which something else took off the row before it said so (`ReportedWaits::passed`),
    /// to tell in the name the row had. None where a look came between and handled it, and where background work brought it
    /// (`woken`, #472). Antigravity's has no recap.
    fn passed_done(&mut self, since_ms: u64, woken: bool, muted: bool) -> Option<Event> {
        if self.done_since.replace(since_ms) == Some(since_ms) || woken {
            return None;
        }
        Some(Event {
            cat: Cat::Done,
            entry: Entry {
                who: self.who.clone(),
                terminal: false,
                since_ms,
                phrase: String::new(),
                recap: None,
                risky: false,
                muted,
            },
            again: false,
            came_ms: Some(since_ms),
        })
    }

    /// The row has no live status or attention to follow (an ended process, or none reported).
    fn clear(&mut self) {
        self.live = None;
        self.wait = None;
        self.done_since = None;
        self.error_since = None;
    }
}

/// What an event is about, kept so a batch can be worded and checked later.
#[derive(Clone)]
struct Entry {
    who: Who,
    /// Whose wait it is and its `since_ms`, which tell this event from another of the same tab.
    terminal: bool,
    since_ms: u64,
    phrase: String,
    recap: Option<String>,
    risky: bool,
    muted: bool,
}

struct Event {
    cat: Cat,
    entry: Entry,
    /// It was told before and shows again: it only gets its reminder.
    again: bool,
    /// When it came: the entry's time, or the last call's of a terminal program that called again. None where it came as
    /// the engine saw it: a stop, another request on a wait.
    came_ms: Option<u64>,
}

/// Events of one category since the first went out, until the window ends.
#[derive(Default)]
struct Window {
    until: Option<Instant>,
    entries: Vec<Entry>,
}

struct Escalation {
    armed: Instant,
    who: Who,
    terminal: bool,
    since_ms: u64,
    risky: bool,
}

impl Escalation {
    /// Whether the wait it reminds of is the one `tab` has now.
    fn is_of(&self, tab: &Tab) -> bool {
        let wait = tab.wait.as_ref();
        wait.is_some_and(|w| w.terminal == self.terminal && w.since_ms == self.since_ms)
    }
}

pub struct Engine {
    started: Instant,
    seeded: bool,
    view: UiView,
    /// When the window was last seen in front: in epoch milliseconds, as the rows' times are, and on the clock that nobody
    /// sets (`note_front`).
    front: Option<(u64, Instant)>,
    tabs: HashMap<String, Tab>,
    windows: HashMap<Cat, Window>,
    last_sound: HashMap<Cat, Instant>,
    escalations: HashMap<String, Escalation>,
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

impl Engine {
    pub fn new() -> Engine {
        Self::starting_at(Instant::now())
    }

    /// An engine that started at `started`. With no view ever reported, every tab has been out of sight since then.
    pub fn starting_at(started: Instant) -> Engine {
        Engine {
            started,
            seeded: false,
            view: UiView {
                window_focused: false,
                visible_tabs: Vec::new(),
                main_tab: None,
                selected_tab: None,
            },
            front: None,
            tabs: HashMap::new(),
            windows: HashMap::new(),
            last_sound: HashMap::new(),
            escalations: HashMap::new(),
        }
    }

    /// The UI reported what it shows. The old view held until now, so tabs it showed count as seen up to now.
    pub fn set_view(&mut self, view: UiView, now: Instant) {
        self.note_seen(now);
        self.view = view;
        self.note_seen(now);
    }

    /// Records that the window, if the view has it in front, was so at `now`, which is `wall_ms` by the clock that dates the
    /// rows. Some of what came by then the engine only sees later: a wait held for its words, or a Done the registry held
    /// back. Call it at each look, in front or not.
    ///
    /// Guard: that clock reads earlier than the window was in front only once it was set back. Until it caught up,
    /// everything new would count as from then and say nothing, so that time is put as long ago as it was. Otherwise it
    /// stays as read, to the millisecond, also when the clock is set forward.
    pub fn note_front(&mut self, wall_ms: u64, now: Instant) {
        if self.view.window_focused {
            self.front = Some((wall_ms, now));
        } else if let Some((front_ms, at)) = &mut self.front
            && wall_ms < *front_ms
        {
            *front_ms = wall_ms.saturating_sub(now.saturating_duration_since(*at).as_millis() as u64);
        }
    }

    /// Looks at a snapshot of the sessions. The first look only records, so a restart replays nothing.
    /// `launched_exited` names the Running rows whose launched harness has returned to its shell
    /// (`Registry::harness_running` reads false): the snapshot's rows don't carry that. `own_hooks` names, for each row
    /// launched as an own agent whose program is a supported harness's (a preset that runs Claude Code), that harness,
    /// whose status the row shows (`Registry::own_agent_hooks`): the snapshot's rows carry only the own agent. `waits` was
    /// read with `snap` (`Registry::snapshot_to_tell`).
    #[allow(clippy::too_many_arguments)]
    pub fn observe(
        &mut self,
        snap: &SessionsSnapshot,
        waits: &ReportedWaits,
        holds: &[PermissionView],
        launched_exited: &HashSet<String>,
        own_hooks: &HashMap<String, String>,
        settings: &NotifySettings,
        minute_of_day: u16,
        now: Instant,
    ) -> Vec<NotifyRequest> {
        self.note_seen(now);
        let seeding = !self.seeded;
        self.seeded = true;
        let open: HashSet<&str> = snap.sessions.iter().map(|s| s.tab_id.as_str()).collect();
        self.tabs.retain(|id, _| open.contains(id.as_str()));
        let born = if seeding { self.started } else { now };
        let mut events = Vec::new();
        for info in &snap.sessions {
            let known = self.tabs.contains_key(&info.tab_id);
            let tab = self.tabs.entry(info.tab_id.clone()).or_insert_with(|| Tab::new(born));
            // Before the row's new name: what took that turn off the row may have given it back to the shell.
            let passed = waits.passed.get(&info.tab_id).copied();
            if known && passed != tab.passed {
                let woken = waits.passed_woken.contains(&info.tab_id);
                events.extend(passed.and_then(|since_ms| tab.passed_done(since_ms, woken, info.muted)));
            }
            tab.passed = passed;
            tab.who = Who::among(info, &snap.sessions);
            if let Some(hooks) = own_hooks.get(&info.tab_id) {
                tab.who.harness = Some(hooks.clone());
            }
            tab.muted = info.muted;
            let look = Look {
                launched_exited: launched_exited.contains(&info.tab_id),
                wordless: waits.wordless.contains(&info.tab_id),
                again: waits.again.contains(&info.tab_id),
                plan: waits.plans.get(&info.tab_id).copied(),
                call: waits.calls.get(&info.tab_id),
                called_ms: waits.called.get(&info.tab_id).copied(),
                terminal_alerts: settings.terminal_alerts,
                seeding,
                now,
            };
            follow(tab, info, holds, &look, &mut events);
            tab.closed = waits.closed.get(&info.tab_id).copied();
        }
        // A wait that ended, or was replaced by another, has nothing left to remind about, unless it may be back.
        let tabs = &self.tabs;
        self.escalations.retain(|id, e| {
            let tab = tabs.get(id);
            tab.is_some_and(|tab| e.is_of(tab) || (!e.terminal && tab.closed == Some(e.since_ms)))
        });
        let mut out = Vec::new();
        // Windows that ended before these events started are over; these start new ones.
        self.flush(settings, minute_of_day, now, &mut out);
        for event in events {
            self.emit(event, settings, minute_of_day, now, &mut out);
        }
        out
    }

    /// Time passing: ends batch windows and sends an escalation that is due.
    pub fn tick(&mut self, settings: &NotifySettings, minute_of_day: u16, now: Instant) -> Vec<NotifyRequest> {
        self.note_seen(now);
        let mut out = Vec::new();
        self.flush(settings, minute_of_day, now, &mut out);
        self.escalate(settings, minute_of_day, now, &mut out);
        out
    }

    /// A pause drops deferred deliveries too, without losing the reminders of the waits.
    pub(super) fn discard_pending(&mut self) {
        self.windows.clear();
    }

    /// With the window in front, tabs in view count as seen at `now`. Whatever was waiting to be told is not told once the
    /// person has been in the window, whichever tab it showed (#810): no reminder, no banner of what was collected, and
    /// no stop for a harness that left the front and whose prompt isn't back yet. The whole batch window goes, since
    /// `flush` takes its first entry as told already, and the waits after it count as not told (`Wait::dropped`).
    fn note_seen(&mut self, now: Instant) {
        if !self.view.window_focused {
            return;
        }
        self.escalations.clear();
        if let Some(window) = self.windows.remove(&Cat::NeedsYou) {
            for entry in window.entries.iter().skip(1) {
                self.drop_in_front(entry);
            }
        }
        self.windows.clear();
        for tab in self.tabs.values_mut() {
            tab.pending_stop = false;
        }
        for id in &self.view.visible_tabs {
            if let Some(tab) = self.tabs.get_mut(id) {
                tab.last_seen = Some(now);
            }
        }
    }

    /// `entry`'s wait isn't told, as the window is or was in front (`Wait::dropped`).
    fn drop_in_front(&mut self, entry: &Entry) {
        let wait = self.tabs.get_mut(&entry.who.tab_id).and_then(|tab| tab.wait.as_mut());
        if let Some(wait) = wait.filter(|wait| wait.is_of(entry)) {
            wait.dropped = true;
        }
    }

    /// Whether the tab has been out of sight for more than `DONE_MIN_BACKGROUND`.
    fn in_background_long(&self, tab: &str, now: Instant) -> bool {
        let since = self
            .tabs
            .get(tab)
            .map_or(self.started, |t| t.last_seen.unwrap_or(t.born));
        now.saturating_duration_since(since) > DONE_MIN_BACKGROUND
    }

    /// One sound per category per `SOUND_GAP`. Records the sound when it allows one.
    fn sound_ok(&mut self, cat: Cat, now: Instant) -> bool {
        if let Some(last) = self.last_sound.get(&cat)
            && now.saturating_duration_since(*last) < SOUND_GAP
        {
            return false;
        }
        self.last_sound.insert(cat, now);
        true
    }

    /// The request for one thing to tell: the banner if its switch is on, the sound if its switch is
    /// on and neither quiet hours nor the limit hold it back, the flash for needs-you unless quiet.
    fn request(
        &mut self,
        cat: Cat,
        sound: SoundKind,
        channel: NotifyChannel,
        banner: Option<Banner>,
        quiet: bool,
        now: Instant,
    ) -> Option<NotifyRequest> {
        let banner = banner.filter(|_| channel.banner);
        let sound = (channel.sound && !quiet && self.sound_ok(cat, now)).then_some(sound);
        let flash = cat == Cat::NeedsYou && !quiet;
        (banner.is_some() || sound.is_some() || flash).then_some(NotifyRequest { banner, sound, flash })
    }

    fn emit(
        &mut self,
        event: Event,
        settings: &NotifySettings,
        minute: u16,
        now: Instant,
        out: &mut Vec<NotifyRequest>,
    ) {
        let Event {
            cat,
            entry,
            again,
            came_ms,
        } = event;
        let channel = channel_of(settings, cat);
        if entry.muted || (entry.terminal && !settings.terminal_alerts) || !(channel.banner || channel.sound) {
            return;
        }
        // Nothing that came with the window in front is told, then or once it is left (the owner, #810), also where the
        // engine only sees it now.
        let came_in_front = came_ms.is_some_and(|came| self.front.is_some_and(|(front_ms, _)| came <= front_ms));
        if self.view.window_focused || came_in_front {
            if cat == Cat::NeedsYou && !again {
                self.drop_in_front(&entry);
            }
            return;
        }
        if cat == Cat::NeedsYou {
            // Reset by a newer wait, and dropped when the window is visited or the wait ends.
            self.escalations.insert(
                entry.who.tab_id.clone(),
                Escalation {
                    armed: now,
                    who: entry.who.clone(),
                    terminal: entry.terminal,
                    since_ms: entry.since_ms,
                    risky: entry.risky,
                },
            );
        }
        if again {
            return;
        }
        let quiet = in_quiet_hours(&settings.quiet_hours, minute);
        if cat == Cat::Done && !self.in_background_long(&entry.who.tab_id, now) {
            return;
        }
        let window = self.windows.entry(cat).or_default();
        if window.until.is_some_and(|until| now < until) {
            window.entries.push(entry);
            return;
        }
        window.until = Some(now + BATCH_WINDOW);
        window.entries = vec![entry.clone()];
        out.extend(self.request(
            cat,
            cat.sound(),
            channel,
            Some(banner_of(cat.kind(), &entry)),
            quiet,
            now,
        ));
    }

    /// Ends the windows that are over. The collected events whose tab is still in that state go out as one banner.
    fn flush(&mut self, settings: &NotifySettings, minute: u16, now: Instant, out: &mut Vec<NotifyRequest>) {
        for cat in [Cat::NeedsYou, Cat::Done, Cat::Error, Cat::Stopped] {
            let Some(window) = self.windows.get_mut(&cat) else {
                continue;
            };
            if window.until.is_none_or(|until| now < until) {
                continue;
            }
            window.until = None;
            let entries = std::mem::take(&mut window.entries);
            let channel = channel_of(settings, cat);
            if !(channel.banner || channel.sound) {
                continue;
            }
            let ok: Vec<bool> = entries
                .iter()
                .map(|e| (!e.terminal || settings.terminal_alerts) && self.still(cat, e))
                .collect();
            // The first went out when it happened: nothing goes out unless a later one is still waiting.
            if !ok.iter().skip(1).any(|ok| *ok) {
                continue;
            }
            let mut live: Vec<&Entry> = Vec::new();
            for (entry, _) in entries.iter().zip(&ok).filter(|(_, ok)| **ok) {
                match live.iter_mut().find(|e| e.who.tab_id == entry.who.tab_id) {
                    Some(slot) => *slot = entry,
                    None => live.push(entry),
                }
            }
            let banner = match live.as_slice() {
                [one] => banner_of(cat.kind(), one),
                many => copy::batch(
                    cat.kind(),
                    &many.iter().map(|e| (e.who.clone(), e.risky)).collect::<Vec<_>>(),
                ),
            };
            let quiet = in_quiet_hours(&settings.quiet_hours, minute);
            out.extend(self.request(cat, cat.sound(), channel, Some(banner), quiet, now));
        }
    }

    /// Whether the tab of a collected event is still in the state that made it.
    fn still(&self, cat: Cat, entry: &Entry) -> bool {
        let Some(tab) = self.tabs.get(&entry.who.tab_id).filter(|t| !t.muted) else {
            return false;
        };
        // A stopped harness has no live status to compare: its row only has to not have started again.
        if cat == Cat::Stopped {
            return tab.stopped;
        }
        let Some(live) = tab.live.as_ref() else {
            return false;
        };
        match cat {
            Cat::NeedsYou => tab.wait.as_ref().is_some_and(|wait| wait.is_of(entry)),
            // Guard: the person's Done is always told (#472). Background work may have the tab busy again, or have ended a
            // turn after it, which says nothing itself. Only a newer Done of the person's stands in its place.
            Cat::Done => live.state != LiveState::Done || live.woken || live.since_ms == entry.since_ms,
            Cat::Error => live.state == LiveState::Error && live.since_ms == entry.since_ms,
            Cat::Stopped => false,
        }
    }

    /// Sends the reminders that are due. None is left while the window is in front (`note_seen`).
    fn escalate(&mut self, settings: &NotifySettings, minute: u16, now: Instant, out: &mut Vec<NotifyRequest>) {
        let mut due: Vec<String> = self
            .escalations
            .iter()
            .filter(|(_, e)| now.saturating_duration_since(e.armed) >= ESCALATE_AFTER)
            // One that may be back says nothing until it is.
            .filter(|(id, e)| self.tabs.get(*id).is_none_or(|tab| e.is_of(tab)))
            .map(|(id, _)| id.clone())
            .collect();
        due.sort();
        for id in due {
            let Some(e) = self.escalations.remove(&id) else {
                continue;
            };
            let channel = settings.needs_you;
            if self.tabs.get(&id).is_none_or(|t| t.muted)
                || (e.terminal && !settings.terminal_alerts)
                || !(channel.banner || channel.sound)
            {
                continue;
            }
            let minutes = (now.saturating_duration_since(e.armed).as_secs_f64() / 60.0)
                .round()
                .max(1.0) as u64;
            // What the row says now: a hook's words may have come after the wait was told. A terminal program's own message
            // isn't read as StackADE's words.
            let live = self.tabs.get(&id).and_then(|t| t.live.as_ref());
            let phrase = live.filter(|_| !e.terminal).map_or("", |live| &live.phrase);
            let banner = copy::escalation(&e.who, minutes, phrase, e.risky);
            let quiet = in_quiet_hours(&settings.quiet_hours, minute);
            out.extend(self.request(Cat::NeedsYou, SoundKind::Escalation, channel, Some(banner), quiet, now));
        }
    }
}

fn channel_of(settings: &NotifySettings, cat: Cat) -> NotifyChannel {
    match cat {
        Cat::NeedsYou => settings.needs_you,
        Cat::Done => settings.done,
        Cat::Error => settings.error,
        Cat::Stopped => settings.done,
    }
}

fn banner_of(kind: Kind, entry: &Entry) -> Banner {
    match kind {
        Kind::NeedsYou => copy::needs_you(&entry.who, &entry.phrase, entry.risky),
        Kind::Done => copy::done(&entry.who, entry.recap.as_deref()),
        Kind::Error => copy::error(&entry.who, &entry.phrase),
        Kind::Stopped => copy::stopped(&entry.who),
    }
}

fn is_recognised(agent: Option<&str>) -> bool {
    agent.is_some_and(|agent| crate::agents::recognised::get(agent).is_some())
}

/// The row runs the recognised harness it was launched as, which has not returned to its shell (`launched_exited`).
fn runs_launched(info: &SessionInfo, launched_exited: bool) -> bool {
    info.state == SessionState::Running && !launched_exited && is_recognised(info.agent.as_deref())
}

/// The row runs a recognised harness typed into its shell, which is in front.
fn runs_typed(info: &SessionInfo) -> bool {
    info.state == SessionState::Running && is_recognised(info.foreground.as_ref().and_then(|f| f.agent.as_deref()))
}

/// Tells when a recognised harness stops, whatever its exit code. StackADE reads no status of one, so the stop is all
/// there is to follow: the process of a row launched as the harness exits (the row is Exited), or the one typed into a
/// shell leaves the foreground with the shell back at its prompt. A restart, a resume or a close ends a process too, and
/// none of them is a stop: they leave the row Running with the prompt not yet drawn, or take the row away.
///
/// A harness launched from the launcher runs inside a shell that stays when it exits, so its row never turns Exited
/// (the shell has no integration to tell a prompt by, either). The launch line's end mark says when it returned to the
/// shell: `launched_exited`, which is `Registry::harness_running` reading false for this row.
fn follow_recognised(tab: &mut Tab, info: &SessionInfo, launched_exited: bool, seeding: bool, events: &mut Vec<Event>) {
    let launched_was = std::mem::replace(&mut tab.launched, runs_launched(info, launched_exited));
    let was = std::mem::replace(&mut tab.recognised, tab.launched || runs_typed(info));
    // The launched harness returned to its shell: the end mark is the stop, with no prompt to wait for.
    let launched_end = launched_was && !tab.launched && launched_exited && info.state == SessionState::Running;
    let after = was || tab.pending_stop;
    let stopped = match info.state {
        SessionState::Exited { .. } => after,
        // The foreground may go a look before the prompt mark arrives: it waits for the prompt while a command still
        // runs, and is dropped by anything else (a restart leaves no command state, the harness may be back in front).
        SessionState::Running if tab.recognised => false,
        SessionState::Running => launched_end || (after && matches!(info.command, CommandState::Prompt { .. })),
        SessionState::Ended => false,
    };
    tab.pending_stop = info.state == SessionState::Running
        && !tab.recognised
        && !launched_end
        && after
        && matches!(info.command, CommandState::Running);
    // Only a harness running again takes the stop back. A Running row at its prompt, looked at every 250 ms, is the
    // harness still stopped: clearing it there lost the stop of one that came second in a batch window.
    if tab.recognised {
        tab.stopped = false;
    }
    if stopped && !seeding {
        tab.stopped = true;
        events.push(Event {
            cat: Cat::Stopped,
            entry: Entry {
                who: tab.who.clone(),
                terminal: false,
                since_ms: 0,
                phrase: String::new(),
                recap: None,
                risky: false,
                muted: tab.muted,
            },
            again: false,
            came_ms: None,
        });
    }
}

/// What `follow` needs beside a row.
struct Look<'a> {
    launched_exited: bool,
    wordless: bool,
    again: bool,
    /// The row's Done is an end that waited as a plan to start, since then.
    plan: Option<u64>,
    /// The call that nobody saw behind the end of the command that the row says (`ReportedWaits::calls`).
    call: Option<&'a Attention>,
    /// When a terminal program last called in the row.
    called_ms: Option<u64>,
    /// Terminal programs' alerts are told.
    terminal_alerts: bool,
    seeding: bool,
    now: Instant,
}

/// Updates one tab from its row and pushes the events the difference makes.
fn follow(tab: &mut Tab, info: &SessionInfo, holds: &[PermissionView], look: &Look, events: &mut Vec<Event>) {
    let Look {
        launched_exited,
        terminal_alerts,
        seeding,
        ..
    } = *look;
    follow_recognised(tab, info, launched_exited, seeding, events);
    // That a command ended is the row's to say and never told (the owner, #800). The call behind it is told as ever.
    let attention = match &info.attention {
        Some(attention) if attention.ended => look.call,
        attention => attention.as_ref(),
    };
    // The harness's own prompt (`Attention::limited`, which its status line alone reports) waits beside the live status
    // its hooks keep, unless that already says Needs you. A terminal program's bell beside a live status says nothing
    // here: Claude Code and Codex CLI tell their wait in the status, and one prompt is one notification.
    let prompt = attention.filter(|attention| {
        attention.limited
            && info
                .live
                .as_ref()
                .is_some_and(|s| !matches!(s.state, LiveState::NeedsPermission | LiveState::NeedsQuestion))
    });
    let waits = |attention: &Attention, since_ms: u64| Live {
        state: LiveState::NeedsQuestion,
        phrase: attention
            .message
            .clone()
            .unwrap_or_else(|| "Wants your attention".into()),
        since_ms,
        woken: false,
    };
    // The harness's own word, in its status or as `Attention::asked_for`, is no terminal program's alert, unless it is about
    // a bell that was told as one (`Reports::attention` keeps its time): that is one wait, and one notification.
    let bell_told = |since_ms: u64| {
        let told = |w: &Wait| w.terminal && w.row_ms == since_ms;
        terminal_alerts && tab.wait.as_ref().is_some_and(told)
    };
    let (mut status, terminal) = match (&info.state, &info.live, attention) {
        (SessionState::Running, Some(status), _) => match prompt {
            Some(prompt) => (waits(prompt, prompt.since_ms), false),
            None => (
                Live {
                    state: status.state,
                    phrase: status.phrase.clone(),
                    since_ms: status.since_ms,
                    woken: status.woken,
                },
                bell_told(status.since_ms),
            ),
        },
        (SessionState::Running, None, Some(attention)) => (
            waits(attention, attention.since_ms),
            attention.asked_for.is_none() || bell_told(attention.since_ms),
        ),
        _ => {
            tab.clear();
            return;
        }
    };
    if info.live.is_none() {
        tab.done_since = None;
        tab.error_since = None;
    }
    // One wait is told in several ways: a report in the output, a hook, and Antigravity's status line, each with its own
    // state and words. The row keeps the time of the first (`registry::joined`), so that, and not the state, makes it one.
    //
    // A key that may have answered the harness's own prompt, or a hook event, takes the attention, and the next status line
    // that still says the prompt raises it again with a new time, or a report does. Where no look came in between, it is
    // the same wait, so it keeps the time it was first seen with and isn't told twice.
    let row_ms = status.since_ms;
    let same = matches!(status.state, LiveState::NeedsPermission | LiveState::NeedsQuestion)
        && tab
            .wait
            .as_ref()
            .is_some_and(|w| w.terminal == terminal && (w.prompt || w.row_ms == row_ms));
    if let Some(wait) = tab.wait.as_ref().filter(|_| same) {
        status.since_ms = wait.since_ms;
    }
    let (who, muted) = (tab.who.clone(), tab.muted);
    let entry = |risky: bool| Entry {
        who: who.clone(),
        terminal,
        since_ms: status.since_ms,
        phrase: status.phrase.clone(),
        recap: info
            .live
            .as_ref()
            .and_then(|s| s.recap.as_ref())
            .map(|r| r.text.clone()),
        risky,
        muted,
    };
    match status.state {
        LiveState::NeedsPermission | LiveState::NeedsQuestion => {
            let permission = status.state == LiveState::NeedsPermission;
            let mine: Vec<&PermissionView> = if permission {
                holds.iter().filter(|h| h.tab == info.tab_id).collect()
            } else {
                Vec::new()
            };
            // One that was told and shows again.
            let again = !same && look.again && tab.told.contains(&row_ms);
            if !same {
                tab.wait = Some(Wait {
                    permission,
                    terminal,
                    prompt: false,
                    since_ms: status.since_ms,
                    row_ms,
                    rids: HashSet::new(),
                    // A wait found at the first look was told in a run before this one.
                    held: (!seeding && !again).then_some(look.now),
                    dropped: false,
                    called_ms: None,
                });
            }
            let wait = tab.wait.as_mut().expect("the wait was just set");
            let was_permission = std::mem::replace(&mut wait.permission, permission);
            wait.prompt = prompt.is_some();
            wait.row_ms = row_ms;
            let fresh: Vec<&&PermissionView> = mine.iter().filter(|h| !wait.rids.contains(&h.rid)).collect();
            let risky = fresh.iter().any(|h| h.risk.is_some());
            let second = same && was_permission && !fresh.is_empty();
            wait.rids.extend(fresh.iter().map(|h| h.rid.clone()));
            // A new wait is told once it has its hook's words, or none came in time.
            let due = |since: &mut Instant| look.now.saturating_duration_since(*since) >= WORDS_COME_LATE;
            let told = wait.held.take_if(|since| !look.wordless || due(since)).is_some();
            // A plan that an Esc took off the row for a moment has its reminder already, or had it.
            let back = again && tab.closed == Some(row_ms);
            // The program called again on a wait that wasn't told, as the window was in front: it is told as a first call would
            // be. Guard: only such a wait, and once, or a program that calls every few seconds would notify as often.
            let called_ms = look.called_ms.filter(|_| terminal);
            let called = std::mem::replace(&mut wait.called_ms, called_ms) != called_ms;
            let retold = called && std::mem::take(&mut wait.dropped);
            if told || second || retold || (again && !back && !seeding) {
                let came_ms = status.since_ms.max(called_ms.unwrap_or(0));
                events.push(Event {
                    cat: Cat::NeedsYou,
                    entry: entry(risky),
                    again: again && !second,
                    came_ms: (told || again || retold).then_some(came_ms),
                });
            }
            // A bell that isn't told (its switch is off) can still turn out to be the harness's own wait.
            if told && (terminal_alerts || !terminal) {
                if tab.told.len() == MAX_TOLD {
                    tab.told.remove(0);
                }
                tab.told.push(row_ms);
            }
        }
        _ => tab.wait = None,
    }
    // The end of a turn that was told as the plan it left to start (#798): the row says Done once that plan is closed.
    let told_as_plan = look.plan.is_some_and(|since_ms| tab.told.contains(&since_ms));
    match status.state {
        LiveState::Done if tab.done_since != Some(status.since_ms) => {
            tab.done_since = Some(status.since_ms);
            // One that background work brought is never told (#472). Its time is kept all the same, as handled.
            if !(seeding || told_as_plan || status.woken) {
                events.push(Event {
                    cat: Cat::Done,
                    entry: entry(false),
                    again: false,
                    came_ms: Some(status.since_ms),
                });
            }
        }
        LiveState::Error if tab.error_since != Some(status.since_ms) => {
            tab.error_since = Some(status.since_ms);
            if !seeding {
                events.push(Event {
                    cat: Cat::Error,
                    entry: entry(false),
                    again: false,
                    came_ms: Some(status.since_ms),
                });
            }
        }
        _ => {}
    }
    tab.live = Some(status);
}

/// "HH:MM" as minutes since midnight.
fn parse_clock(text: &str) -> Option<u16> {
    let (h, m) = text.trim().split_once(':')?;
    let (h, m): (u16, u16) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

/// Whether `minute` (since local midnight) is inside the quiet hours: from start up to, not including,
/// end, wrapping past midnight when start is after end. Equal times, or a time that cannot be read, mean none.
pub fn in_quiet_hours(quiet: &QuietHours, minute: u16) -> bool {
    if !quiet.enabled {
        return false;
    }
    let (Some(start), Some(end)) = (parse_clock(&quiet.start), parse_clock(&quiet.end)) else {
        return false;
    };
    match start.cmp(&end) {
        std::cmp::Ordering::Equal => false,
        std::cmp::Ordering::Less => start <= minute && minute < end,
        std::cmp::Ordering::Greater => minute >= start || minute < end,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notify::{BannerAction, NotifyRequest, SoundKind};
    use stackade_protocol::api::{
        AskedFor, Attention, CommandState, LiveState, LiveStatus, NotifyChannel, NotifySettings, QuietHours,
        SessionInfo, SessionState, SessionsSnapshot, UiView,
    };
    use stackade_protocol::hook::{PermissionDetail, PermissionView};
    use std::time::{Duration, Instant};

    const NOON: u16 = 12 * 60;

    fn live(state: LiveState, phrase: &str, since_ms: u64) -> LiveStatus {
        LiveStatus {
            state,
            phrase: phrase.into(),
            detail: None,
            since_ms,
            recap: None,
            model: None,
            effort: None,
            context_pct: None,
            five_hour_pct: None,
            five_hour_resets_at: None,
            seven_day_pct: None,
            subagents: 0,
            woken: false,
        }
    }

    /// An open Claude row; tab `t<number>`, named `s<number>`.
    fn row(number: u32, live: Option<LiveStatus>) -> SessionInfo {
        SessionInfo {
            tab_id: format!("t{number}"),
            name: format!("s{number}"),
            agent: Some("claude".into()),
            harness: Some("claude".into()),
            profile_id: "p".into(),
            cwd: String::new(),
            current_dir: None,
            ssh: None,
            project: "C:/work/app".into(),
            current_project: None,
            subfolder: String::new(),
            mode: None,
            state: SessionState::Running,
            command: CommandState::Unknown,
            paused: false,
            foreground: None,
            live,
            activity: None,
            status_note: None,
            muted: false,
            elevated: false,
            attention: None,
            stuck: None,
            preset: None,
            ports: Vec::new(),
            script: None,
            setup: None,
            references: None,
            turns: Default::default(),
            generation: None,
        }
    }

    fn idle(number: u32) -> SessionInfo {
        row(number, Some(live(LiveState::Idle, "", 1)))
    }

    fn perm(number: u32, since: u64) -> SessionInfo {
        row(
            number,
            Some(live(LiveState::NeedsPermission, "Wants to Run Bash", since)),
        )
    }

    fn question(number: u32, since: u64) -> SessionInfo {
        row(number, Some(live(LiveState::NeedsQuestion, "Has a Question", since)))
    }

    fn attention(number: u32, since_ms: u64, message: Option<&str>) -> SessionInfo {
        let mut info = row(number, None);
        info.attention = Some(Attention {
            message: message.map(String::from),
            since_ms,
            limited: false,
            asked_for: None,
            ended: false,
        });
        info
    }

    fn done(number: u32, since: u64) -> SessionInfo {
        row(number, Some(live(LiveState::Done, "Done", since)))
    }

    fn working(number: u32, since: u64) -> SessionInfo {
        row(number, Some(live(LiveState::Working, "Thinking", since)))
    }

    fn hold(number: u32, rid: &str, risk: Option<&str>) -> PermissionView {
        PermissionView {
            rid: rid.into(),
            tab: format!("t{number}"),
            agent: "claude".into(),
            at_ms: 0,
            detail: PermissionDetail::Bash {
                command: "npm test".into(),
                cwd: None,
            },
            risk: risk.map(String::from),
            always_rule: None,
            deadline_ms: None,
        }
    }

    fn snap(rows: Vec<SessionInfo>) -> SessionsSnapshot {
        SessionsSnapshot {
            sessions: rows,
            closed: Vec::new(),
            shell_panel: None,
            conversations: Vec::new(),
        }
    }

    struct H {
        e: Engine,
        base: Instant,
        settings: NotifySettings,
        minute: u16,
        waits: ReportedWaits,
    }

    impl H {
        fn new() -> H {
            let base = Instant::now();
            H {
                e: Engine::starting_at(base),
                base,
                settings: NotifySettings::default(),
                minute: NOON,
                waits: ReportedWaits::default(),
            }
        }

        fn at(&self, secs: f64) -> Instant {
            self.base + Duration::from_secs_f64(secs)
        }

        fn obs(&mut self, secs: f64, rows: Vec<SessionInfo>, holds: &[PermissionView]) -> Vec<NotifyRequest> {
            let now = self.at(secs);
            self.e.observe(
                &snap(rows),
                &self.waits,
                holds,
                &HashSet::new(),
                &HashMap::new(),
                &self.settings,
                self.minute,
                now,
            )
        }

        fn tick(&mut self, secs: f64) -> Vec<NotifyRequest> {
            let now = self.at(secs);
            self.e.tick(&self.settings, self.minute, now)
        }

        /// Leaves the window, which was in front, at `secs`: `wall_ms` by the clock that dates the rows, as the
        /// notifier records it (`poll`).
        fn leave(&mut self, secs: f64, wall_ms: u64) {
            let now = self.at(secs);
            self.e.note_front(wall_ms, now);
            self.view(secs, false, &[]);
        }

        fn view(&mut self, secs: f64, focused: bool, tabs: &[&str]) {
            let now = self.at(secs);
            self.e.set_view(
                UiView {
                    window_focused: focused,
                    visible_tabs: tabs.iter().map(|t| t.to_string()).collect(),
                    main_tab: None,
                    selected_tab: None,
                },
                now,
            );
        }
    }

    fn only(mut got: Vec<NotifyRequest>) -> NotifyRequest {
        assert_eq!(got.len(), 1, "expected one request, got {got:?}");
        got.remove(0)
    }

    fn banner(req: &NotifyRequest) -> &crate::notify::Banner {
        req.banner.as_ref().expect("a banner")
    }

    /// #798: the end of a turn that left a plan is told as that plan, in the reminder too, and not as Done once the plan is
    /// closed, whatever time that Done has and whatever the row said between. Which Done it is the registry says: every
    /// other one is told, with no Working before it too, and so is one whose plan was never told.
    #[test]
    fn a_turn_told_as_its_plan_is_not_told_as_done() {
        for between in [None, Some(idle(1)), Some(working(1, 6))] {
            for (plan, told) in [(Some(5), false), (None, true), (Some(4), true)] {
                let why = format!("{between:?}, the end that waited since {plan:?}");
                let mut h = H::new();
                h.obs(0.0, vec![working(1, 1)], &[]);
                let waits = row(1, Some(live(LiveState::NeedsPermission, "Has a Plan to Start", 5)));
                let first = only(h.obs(100.0, vec![waits], &[]));
                assert_eq!(banner(&first).body, "Has a Plan to Start");
                let reminder = only(h.tick(165.0));
                assert_eq!(banner(&reminder).body, "s1 has waited 1 min for you to start its plan");
                if let Some(between) = &between {
                    assert!(h.obs(170.0, vec![between.clone()], &[]).is_empty(), "{why}");
                }
                h.waits.plans = plan.map(|since_ms| ("t1".into(), since_ms)).into_iter().collect();
                let sounds: Vec<_> = h.obs(180.0, vec![done(1, 7)], &[]).iter().map(|t| t.sound).collect();
                assert_eq!(sounds, vec![Some(SoundKind::Done); usize::from(told)], "{why}");
                assert!(h.obs(190.0, vec![done(1, 7)], &[]).is_empty(), "{why}: once");
            }
        }
    }

    #[test]
    fn the_first_look_replays_nothing() {
        let mut h = H::new();
        assert!(
            h.obs(
                0.0,
                vec![perm(1, 10), question(2, 10), done(3, 10)],
                &[hold(1, "r1", None)]
            )
            .is_empty()
        );
        assert!(
            h.obs(
                1.0,
                vec![perm(1, 10), question(2, 10), done(3, 10)],
                &[hold(1, "r1", None)]
            )
            .is_empty()
        );
        assert!(h.tick(70.0).is_empty());
        // Only a new wait is an event.
        assert!(
            h.obs(71.0, vec![working(1, 11), question(2, 10), done(3, 10)], &[])
                .is_empty()
        );
        assert_eq!(
            h.obs(
                72.0,
                vec![perm(1, 12), question(2, 10), done(3, 10)],
                &[hold(1, "r2", None)]
            )
            .len(),
            1
        );
    }

    #[test]
    fn a_permission_request_asks_for_a_banner_a_sound_and_a_flash() {
        let mut h = H::new();
        h.obs(0.0, vec![idle(1)], &[]);
        let req = only(h.obs(1.0, vec![perm(1, 5)], &[hold(1, "r1", None)]));
        let b = banner(&req);
        assert_eq!(b.title, "s1 needs you");
        assert_eq!(b.body, "Wants to Run Bash");
        assert_eq!(b.meta, "app · s1");
        assert_eq!(b.action, BannerAction::Open);
        assert_eq!(b.tab_id.as_deref(), Some("t1"));
        assert_eq!(req.sound, Some(SoundKind::NeedsYou));
        assert!(req.flash);
        // The same wait seen again says nothing more.
        assert!(h.obs(2.0, vec![perm(1, 5)], &[hold(1, "r1", None)]).is_empty());
    }

    #[test]
    fn a_repeated_name_adds_its_folder_to_the_meta_line() {
        let two = |n: u32| {
            let mut r = perm(n, 5);
            r.name = "pwsh".into();
            r.project = "C:/work/billing".into();
            r.subfolder = if n == 2 { "src/api".into() } else { String::new() };
            r
        };
        let idle_of = |n: u32| {
            let mut r = idle(n);
            r.name = "pwsh".into();
            r.project = "C:/work/billing".into();
            r.subfolder = if n == 2 { "src/api".into() } else { String::new() };
            r
        };
        let mut h = H::new();
        h.obs(0.0, vec![idle_of(1), idle_of(2)], &[]);
        let req = only(h.obs(1.0, vec![idle_of(1), two(2)], &[hold(2, "r1", None)]));
        assert_eq!(banner(&req).meta, "billing · pwsh (src/api)");
        let mut h = H::new();
        h.obs(0.0, vec![idle_of(1), idle_of(2)], &[]);
        let req = only(h.obs(1.0, vec![two(1), idle_of(2)], &[hold(1, "r1", None)]));
        assert_eq!(banner(&req).meta, "billing · pwsh");
    }

    #[test]
    fn a_question_is_an_event_too() {
        let mut h = H::new();
        h.obs(0.0, vec![idle(1)], &[]);
        let req = only(h.obs(1.0, vec![question(1, 5)], &[]));
        assert_eq!(banner(&req).body, "Has a Question");
        assert_eq!(req.sound, Some(SoundKind::NeedsYou));
    }

    #[test]
    fn attention_raises_needs_you_with_its_message() {
        let mut h = H::new();
        h.obs(0.0, vec![row(1, None)], &[]);
        let req = only(h.obs(1.0, vec![attention(1, 5, Some("Build needs input"))], &[]));
        let b = banner(&req);
        assert_eq!(b.title, "s1 needs you");
        assert_eq!(b.body, "Build needs input");
        assert_eq!(b.meta, "app · s1");
        assert_eq!(b.action, BannerAction::Open);
        assert_eq!(b.tab_id.as_deref(), Some("t1"));
        assert_eq!(req.sound, Some(SoundKind::NeedsYou));
        assert!(req.flash);
        let reminder = only(h.tick(61.0));
        assert_eq!(banner(&reminder).body, "s1 has waited 1 min for an answer");
        assert_eq!(reminder.sound, Some(SoundKind::Escalation));
        assert!(h.tick(200.0).is_empty());
    }

    /// A shell row that says that its command ended (#800).
    fn ended(number: u32, since_ms: u64) -> SessionInfo {
        let mut info = attention(number, since_ms, Some("Command Finished"));
        info.attention.as_mut().unwrap().ended = true;
        info
    }

    #[test]
    fn a_commands_end_makes_no_banner_sound_flash_or_reminder() {
        let mut h = H::new();
        h.obs(0.0, vec![row(1, None), row(2, None)], &[]);
        assert!(h.obs(30.0, vec![ended(1, 5), row(2, None)], &[]).is_empty());
        assert!(h.tick(34.0).is_empty());
        assert!(h.tick(120.0).is_empty());
        // Nor does it join another tab's banner.
        assert_eq!(
            only(h.obs(130.0, vec![ended(1, 5), attention(2, 6, None)], &[]))
                .banner
                .unwrap()
                .title,
            "s2 needs you"
        );
        assert!(h.obs(131.0, vec![ended(1, 7), attention(2, 6, None)], &[]).is_empty());
        assert!(h.tick(134.0).is_empty());
        // Its row calls after it: that is told.
        assert_eq!(
            h.obs(140.0, vec![attention(1, 8, None), attention(2, 6, None)], &[])
                .len(),
            1
        );
    }

    /// The call that a command made before it ended is told as it was before #800: once, though the end took its place on
    /// the row before the notifier looked, with its reminder until somebody visits the window.
    #[test]
    fn a_call_behind_a_commands_end_is_told_as_ever() {
        for looked_between in [true, false] {
            let mut h = H::new();
            h.obs(0.0, vec![row(1, None)], &[]);
            let call = attention(1, 5, Some("Approval needed"));
            let mut told = Vec::new();
            if looked_between {
                told.extend(h.obs(1.0, vec![call.clone()], &[]));
            }
            h.waits.calls.insert("t1".into(), call.attention.clone().unwrap());
            told.extend(h.obs(1.2, vec![ended(1, 9)], &[]));
            let req = only(told);
            assert_eq!(banner(&req).body, "Approval needed", "looked between: {looked_between}");
            assert!(req.flash && req.sound.is_some());
            assert!(h.tick(4.5).is_empty());
            // The next command starts, and the row says the call again.
            h.waits.calls.clear();
            assert!(h.obs(20.0, vec![call.clone()], &[]).is_empty());
            h.waits.calls.insert("t1".into(), call.attention.unwrap());
            assert!(h.obs(21.0, vec![ended(1, 15)], &[]).is_empty());
            assert_eq!(only(h.tick(62.0)).sound, Some(SoundKind::Escalation));
        }
        // Seen beside the selected tab, it leaves no reminder.
        let mut h = H::new();
        h.obs(0.0, vec![row(1, None)], &[]);
        assert_eq!(h.obs(1.0, vec![attention(1, 5, None)], &[]).len(), 1);
        assert!(h.obs(2.0, vec![ended(1, 9)], &[]).is_empty());
        assert!(h.tick(70.0).is_empty());
    }

    #[test]
    fn attention_without_message_says_wants_your_attention() {
        let mut h = H::new();
        h.obs(0.0, vec![row(1, None)], &[]);
        let req = only(h.obs(1.0, vec![attention(1, 5, None)], &[]));
        assert_eq!(banner(&req).body, "Wants your attention");
        assert_eq!(req.sound, Some(SoundKind::NeedsYou));
    }

    #[test]
    fn attention_is_silent_when_terminal_alerts_off() {
        let mut h = H::new();
        h.settings.terminal_alerts = false;
        h.obs(0.0, vec![row(1, None), idle(2)], &[]);
        assert!(h.obs(1.0, vec![attention(1, 5, None), idle(2)], &[]).is_empty());
        h.settings.terminal_alerts = true;
        assert!(h.obs(2.0, vec![attention(1, 5, None), idle(2)], &[]).is_empty());
        assert!(h.tick(70.0).is_empty());
        // The wait was tracked while off: only a new since_ms is a new event.
        assert_eq!(h.obs(71.0, vec![attention(1, 6, None), idle(2)], &[]).len(), 1);
        h.settings.terminal_alerts = false;
        let req = only(h.obs(75.0, vec![attention(1, 6, None), question(2, 7)], &[]));
        assert_eq!(banner(&req).title, "s2 needs you");
        assert_eq!(req.sound, Some(SoundKind::NeedsYou));
        assert!(h.tick(131.0).is_empty());
        // A switch turned off before a batch flush removes only terminal entries.
        for hook_first in [false, true] {
            let mut h = H::new();
            h.obs(0.0, vec![row(1, None), idle(2)], &[]);
            let first = if hook_first {
                vec![row(1, None), question(2, 7)]
            } else {
                vec![attention(1, 5, None), idle(2)]
            };
            assert_eq!(h.obs(1.0, first, &[]).len(), 1);
            assert!(h.obs(2.0, vec![attention(1, 5, None), question(2, 7)], &[]).is_empty());
            h.settings.terminal_alerts = false;
            let batch = h.tick(4.0);
            if hook_first {
                assert!(batch.is_empty());
            } else {
                let req = only(batch);
                assert_eq!(banner(&req).title, "s2 needs you");
                assert_eq!(req.sound, Some(SoundKind::NeedsYou));
            }
        }
    }

    #[test]
    fn attention_flood_is_one_banner() {
        let mut h = H::new();
        h.obs(0.0, vec![row(1, None)], &[]);
        assert_eq!(h.obs(1.0, vec![attention(1, 5, None)], &[]).len(), 1);
        for secs in [1.1, 2.0, 3.0, 4.0, 10.0, 30.0] {
            assert!(h.obs(secs, vec![attention(1, 5, Some("More bells"))], &[]).is_empty());
            assert!(h.tick(secs).is_empty());
        }
    }

    #[test]
    fn new_attention_after_clear_is_a_new_wait() {
        let mut h = H::new();
        h.obs(0.0, vec![row(1, None)], &[]);
        assert_eq!(h.obs(1.0, vec![attention(1, 5, None)], &[]).len(), 1);
        assert!(h.obs(2.0, vec![row(1, None)], &[]).is_empty());
        assert!(h.tick(61.0).is_empty());
        let req = only(h.obs(70.0, vec![attention(1, 6, Some("Next question"))], &[]));
        assert_eq!(banner(&req).body, "Next question");
        assert_eq!(req.sound, Some(SoundKind::NeedsYou));
    }

    #[test]
    fn attention_on_visible_tab_in_focused_window_is_not_announced() {
        let mut h = H::new();
        h.obs(0.0, vec![row(1, None)], &[]);
        h.view(0.5, true, &["t1"]);
        assert!(h.obs(1.0, vec![attention(1, 5, None)], &[]).is_empty());
        h.view(2.0, false, &["t1"]);
        assert!(h.obs(3.0, vec![attention(1, 5, None)], &[]).is_empty());
        assert!(h.tick(70.0).is_empty());
    }

    #[test]
    fn attention_is_ignored_on_a_hooked_row() {
        let mut h = H::new();
        h.obs(0.0, vec![working(1, 1)], &[]);
        let mut info = attention(1, 5, Some("Build needs input"));
        info.live = working(1, 1).live;
        assert!(h.obs(1.0, vec![info], &[]).is_empty());
        assert!(h.tick(70.0).is_empty());
    }

    /// `attention` that the harness reported itself (#795).
    fn asked(number: u32, since_ms: u64) -> SessionInfo {
        let mut info = attention(number, since_ms, Some("Needs Permission"));
        info.attention.as_mut().unwrap().asked_for = Some(AskedFor::Permission);
        info
    }

    #[test]
    fn a_harnesss_reported_wait_is_told_once_whatever_terminal_alerts_say() {
        for alerts in [true, false] {
            let mut h = H::new();
            h.settings.terminal_alerts = alerts;
            h.obs(0.0, vec![row(1, None)], &[]);
            let req = only(h.obs(1.0, vec![asked(1, 5)], &[]));
            assert_eq!(banner(&req).body, "Needs Permission");
            assert!(h.obs(9.0, vec![asked(1, 5)], &[]).is_empty());
            assert!(h.tick(10.0).is_empty());
            // The one reminder, which says nothing of a command.
            let reminder = only(h.tick(62.0));
            assert_eq!(banner(&reminder).body, "s1 has waited 1 min for permission");
            h.obs(63.0, vec![row(1, None)], &[]);
            assert_eq!(h.obs(70.0, vec![asked(1, 70)], &[]).len(), 1, "a wait of its own");
        }
    }

    /// Codex CLI rings as it asks: the bell and the report are one wait, by the time they share.
    #[test]
    fn a_bell_that_the_report_explains_is_one_notification() {
        for (alerts, told_first) in [(true, 1), (false, 0)] {
            let mut h = H::new();
            h.settings.terminal_alerts = alerts;
            h.obs(0.0, vec![row(1, None)], &[]);
            assert_eq!(h.obs(1.0, vec![attention(1, 5, None)], &[]).len(), told_first);
            assert_eq!(h.obs(1.1, vec![asked(1, 5)], &[]).len(), 1 - told_first);
            assert!(h.tick(20.0).is_empty());
            assert_eq!(h.tick(70.0).len(), 1, "its reminder");
        }
        // A bell from another time says nothing of it.
        let mut h = H::new();
        h.obs(0.0, vec![row(1, None)], &[]);
        assert_eq!(h.obs(1.0, vec![attention(1, 5, None)], &[]).len(), 1);
        assert_eq!(h.obs(9.0, vec![asked(1, 8)], &[]).len(), 1);
    }

    /// `row` with the harness's own prompt showing beside its live status.
    fn own_prompt(mut row: SessionInfo, since_ms: u64) -> SessionInfo {
        row.attention = Some(Attention {
            message: Some("Waiting for You in the Terminal".into()),
            since_ms,
            limited: true,
            asked_for: None,
            ended: false,
        });
        row
    }

    #[test]
    fn a_harnesss_own_prompt_is_not_a_terminal_programs_alert() {
        let mut h = H::new();
        h.settings.terminal_alerts = false;
        h.obs(0.0, vec![working(1, 1)], &[]);
        let req = only(h.obs(1.0, vec![own_prompt(working(1, 1), 5)], &[]));
        assert_eq!(banner(&req).body, "Waiting for You in the Terminal");
    }

    #[test]
    fn a_harnesss_own_prompt_beside_a_needs_you_status_is_one_notification() {
        let mut h = H::new();
        h.obs(0.0, vec![idle(1), idle(2)], &[]);
        assert_eq!(h.obs(1.0, vec![question(1, 5), idle(2)], &[]).len(), 1);
        assert!(
            h.obs(10.0, vec![own_prompt(question(1, 5), 7), idle(2)], &[])
                .is_empty()
        );
        let held = [hold(2, "r1", None)];
        assert_eq!(h.obs(20.0, vec![question(1, 5), perm(2, 9)], &held).len(), 1);
        assert!(
            h.obs(30.0, vec![question(1, 5), own_prompt(perm(2, 9), 11)], &held)
                .is_empty()
        );
    }

    /// #796: a hook, a status line and a report in the output tell of one wait in any order, and each has its own way of
    /// saying it. The row keeps the wait's time, and that makes it one: one notification, one reminder, and a second wait
    /// after it is told.
    #[test]
    fn one_wait_told_in_another_way_is_one_notification_and_one_reminder() {
        let reported = |number: u32, since_ms: u64| {
            let mut row = own_prompt(row(number, None), since_ms);
            row.attention = row.attention.map(|a| Attention {
                limited: false,
                asked_for: Some(AskedFor::Permission),
                ..a
            });
            row
        };
        let cases: [(&str, Vec<SessionInfo>); 5] = [
            ("a report, then a hook", vec![reported(1, 5), perm(1, 5)]),
            ("a question, then a permission", vec![question(1, 5), perm(1, 5)]),
            ("a permission, then a question", vec![perm(1, 5), question(1, 5)]),
            (
                "a status line, then a report",
                vec![own_prompt(working(1, 1), 5), perm(1, 5)],
            ),
            (
                "a status line raised again, then a report",
                vec![own_prompt(working(1, 1), 5), own_prompt(working(1, 1), 7), perm(1, 7)],
            ),
        ];
        for (why, said) in cases {
            let mut h = H::new();
            h.obs(0.0, vec![working(1, 1)], &[]);
            let last = said.last().unwrap().clone();
            let mut told = 0;
            for (n, row) in said.into_iter().enumerate() {
                told += h.obs(1.0 + n as f64, vec![row], &[]).len();
            }
            told += h.tick(10.0).len();
            assert_eq!(told, 1, "{why}");
            assert!(h.obs(20.0, vec![last.clone()], &[]).is_empty(), "{why}");
            assert_eq!(h.tick(70.0).len(), 1, "{why}: the reminder");
            assert!(h.tick(200.0).is_empty(), "{why}");
            assert!(h.obs(201.0, vec![working(1, 9)], &[]).is_empty(), "{why}");
            assert_eq!(h.obs(210.0, vec![perm(1, 11)], &[]).len(), 1, "{why}: the next one");
        }
    }

    /// #796: a wait that only a report told of is held back for its hook's words: told with them as they come, without them
    /// after half a second, and not at all where it was over by then. A tab without hooks is never held.
    #[test]
    fn a_reported_wait_is_told_once_in_its_hooks_words_or_soon_without_them() {
        let bare = |since: u64| row(1, Some(live(LiveState::NeedsPermission, "Needs Permission", since)));
        let mut h = H::new();
        h.obs(0.0, vec![working(1, 1)], &[]);
        h.waits.wordless.insert("t1".into());
        assert!(h.obs(1.0, vec![bare(5)], &[]).is_empty());
        assert!(h.obs(1.07, vec![bare(5)], &[]).is_empty());
        h.waits.wordless.clear();
        let req = only(h.obs(1.08, vec![perm(1, 5)], &[]));
        assert_eq!(banner(&req).body, "Wants to Run Bash");
        assert!(h.obs(1.6, vec![perm(1, 5)], &[]).is_empty());
        assert!(h.tick(10.0).is_empty());
        // No hook comes.
        h.obs(20.0, vec![working(1, 6)], &[]);
        h.waits.wordless.insert("t1".into());
        assert!(h.obs(21.0, vec![bare(7)], &[]).is_empty());
        assert!(h.obs(21.49, vec![bare(7)], &[]).is_empty());
        let req = only(h.obs(21.5, vec![bare(7)], &[]));
        assert_eq!(banner(&req).body, "Needs Permission");
        h.waits.wordless.clear();
        assert!(
            h.obs(21.6, vec![perm(1, 7)], &[]).is_empty(),
            "words that came too late"
        );
        // Answered at once, and no reminder either.
        h.obs(30.0, vec![working(1, 8)], &[]);
        h.waits.wordless.insert("t1".into());
        assert!(h.obs(31.0, vec![bare(9)], &[]).is_empty());
        h.waits.wordless.clear();
        assert!(h.obs(31.3, vec![working(1, 10)], &[]).is_empty());
        assert!(h.tick(120.0).is_empty());
    }

    /// #799: a finished turn that something took off the row is told once, also where a look fell between the two.
    #[test]
    fn a_passed_done_is_told_once_whenever_the_look_falls() {
        for seen_as_done in [true, false] {
            let mut h = H::new();
            h.obs(0.0, vec![working(1, 1)], &[]);
            h.waits.passed.insert("t1".into(), 5);
            let first = if seen_as_done { done(1, 5) } else { working(1, 6) };
            let mut told = h.obs(60.0, vec![first], &[]).len();
            // What came at once is told together a moment later.
            told += h.tick(70.0).len();
            told += h.obs(71.0, vec![working(1, 6)], &[]).len();
            assert_eq!(told, 1, "seen as Done: {seen_as_done}");
            h.waits.passed.insert("t1".into(), 8);
            assert_eq!(h.obs(80.0, vec![working(1, 9)], &[]).len(), 1, "the next one");
        }
    }

    /// A Done that background work brought (`LiveStatus::woken`).
    fn woken(number: u32, since: u64) -> SessionInfo {
        let mut info = done(number, since);
        info.live.as_mut().expect("a Done is live").woken = true;
        info
    }

    /// #472: a person's Done in one tab and one that background work brought in another, at once: only the person's is
    /// told, whichever the notifier comes to first, and no banner folds the other in later.
    #[test]
    fn a_woken_done_beside_a_persons_done_says_nothing() {
        for person in [1, 2] {
            let mut h = H::new();
            h.obs(0.0, vec![working(1, 1), working(2, 1)], &[]);
            let rows = [1, 2].map(|n| if n == person { done(n, 5) } else { woken(n, 5) });
            let req = only(h.obs(60.0, rows.to_vec(), &[]));
            assert_eq!(banner(&req).title, format!("s{person} is done"));
            assert_eq!((req.sound, req.flash), (Some(SoundKind::Done), false));
            assert!(h.tick(70.0).is_empty(), "no banner of both");
        }
    }

    /// #472: only the person's own Dones fold into a banner, and one that waits there is still told where background work
    /// finished a turn in its tab before the window ended.
    #[test]
    fn a_banner_of_dones_has_the_persons_alone_and_keeps_one_that_a_woken_done_followed() {
        let mut h = H::new();
        h.obs(0.0, vec![working(1, 1), working(2, 1), working(3, 1)], &[]);
        let first = vec![done(1, 5), working(2, 1), working(3, 1)];
        assert_eq!(h.obs(60.0, first, &[]).len(), 1);
        let others = vec![done(1, 5), done(2, 6), woken(3, 6)];
        assert!(h.obs(61.0, others, &[]).is_empty());
        assert!(h.obs(62.0, vec![done(1, 5), woken(2, 7), woken(3, 6)], &[]).is_empty());
        let req = only(h.tick(64.0));
        assert_eq!(banner(&req).title, "2 terminals are done");
        assert_eq!(banner(&req).body, "app · s1 and app · s2");
    }

    /// #472: a person's Done that waits for its banner is told also where its tab is busy again by then: background work
    /// may have woken it, and that turn's own Done says nothing, so this is the only telling.
    #[test]
    fn a_collected_done_is_told_where_its_tab_is_busy_again_when_the_window_ends() {
        for busy in [working(2, 7), question(2, 7)] {
            let mut h = H::new();
            h.obs(0.0, vec![working(1, 1), working(2, 1)], &[]);
            assert_eq!(h.obs(60.0, vec![done(1, 5), working(2, 1)], &[]).len(), 1);
            assert!(h.obs(61.0, vec![done(1, 5), done(2, 6)], &[]).is_empty());
            h.obs(62.0, vec![done(1, 5), busy], &[]);
            let req = only(h.tick(64.0));
            assert_eq!(banner(&req).title, "2 terminals are done");
            assert_eq!(banner(&req).body, "app · s1 and app · s2");
            assert!(h.obs(70.0, vec![done(1, 5), woken(2, 8)], &[]).is_empty());
        }
    }

    /// #472: one answer, one telling. A newer Done of the person's is told in place of the one that waited, and a visit to
    /// the window leaves it untold.
    #[test]
    fn a_collected_done_gives_way_to_a_newer_one_and_to_a_visit() {
        let collected = || {
            let mut h = H::new();
            h.obs(0.0, vec![working(1, 1), working(2, 1)], &[]);
            assert_eq!(h.obs(60.0, vec![done(1, 5), working(2, 1)], &[]).len(), 1);
            assert!(h.obs(61.0, vec![done(1, 5), done(2, 6)], &[]).is_empty());
            h
        };
        let mut h = collected();
        let req = only(h.obs(64.0, vec![done(1, 5), done(2, 8)], &[]));
        assert_eq!(banner(&req).title, "s2 is done");

        let mut h = collected();
        h.view(62.0, true, &[]);
        h.leave(63.0, 100);
        assert!(h.obs(63.5, vec![done(1, 5), working(2, 101)], &[]).is_empty());
        assert!(h.tick(64.0).is_empty());
    }

    /// #472: a Done that background work brought is handled once: the next looks, a visit to the window and a pause say
    /// nothing of it. The person's next turn is told as ever.
    #[test]
    fn a_woken_done_is_never_told_later_and_a_persons_turn_after_it_is() {
        let mut h = H::new();
        h.obs(0.0, vec![working(1, 1)], &[]);
        assert!(h.obs(60.0, vec![woken(1, 5)], &[]).is_empty());
        assert!(h.obs(61.0, vec![woken(1, 5)], &[]).is_empty());
        h.view(62.0, true, &[]);
        h.leave(63.0, 3);
        h.e.discard_pending();
        assert!(h.obs(120.0, vec![woken(1, 5)], &[]).is_empty());
        // Its time is kept as handled, however the row brings it back.
        assert!(h.obs(121.0, vec![done(1, 5)], &[]).is_empty());
        assert!(h.tick(200.0).is_empty());
        assert!(h.obs(210.0, vec![working(1, 200)], &[]).is_empty());
        let req = only(h.obs(220.0, vec![done(1, 210)], &[]));
        assert_eq!(banner(&req).title, "s1 is done");
        assert_eq!(req.sound, Some(SoundKind::Done));
    }

    /// #472: one that something took off the row before a look saw it (`ReportedWaits::passed_woken`) says nothing either,
    /// whether the look saw it as Done or not.
    #[test]
    fn a_passed_woken_done_is_not_told() {
        for seen_as_done in [true, false] {
            let mut h = H::new();
            h.obs(0.0, vec![working(1, 1)], &[]);
            h.waits.passed.insert("t1".into(), 5);
            h.waits.passed_woken.insert("t1".into());
            let first = if seen_as_done { woken(1, 5) } else { working(1, 6) };
            assert!(h.obs(60.0, vec![first], &[]).is_empty(), "seen as Done: {seen_as_done}");
            assert!(h.obs(71.0, vec![woken(1, 5)], &[]).is_empty(), "later: {seen_as_done}");
            assert!(h.tick(80.0).is_empty());
            // The person's next one, passed too, is told.
            h.waits.passed.insert("t1".into(), 8);
            h.waits.passed_woken.clear();
            assert_eq!(h.obs(90.0, vec![working(1, 9)], &[]).len(), 1);
        }
    }

    /// #796: of two requests open at once the second, told as it came, shows again once the first one's prompt is over.
    #[test]
    fn a_wait_that_shows_again_is_reminded_of_and_not_told_again() {
        let mut h = H::new();
        h.obs(0.0, vec![working(1, 1)], &[]);
        assert_eq!(h.obs(1.0, vec![perm(1, 5)], &[]).len(), 1);
        assert_eq!(h.obs(10.0, vec![perm(1, 6)], &[]).len(), 1);
        assert!(h.obs(20.0, vec![working(1, 7)], &[]).is_empty());
        h.waits.again.insert("t1".into());
        assert!(h.obs(21.0, vec![perm(1, 6)], &[]).is_empty());
        let reminder = only(h.tick(82.0));
        assert_eq!(reminder.sound, Some(SoundKind::Escalation));
        // Another request that only came within the same millisecond is told.
        h.waits.again.clear();
        assert!(h.obs(90.0, vec![working(1, 8)], &[]).is_empty());
        assert_eq!(h.obs(91.0, vec![perm(1, 6)], &[]).len(), 1);
    }

    #[test]
    fn a_done_told_before_a_harnesss_own_prompt_is_not_told_again_after_it() {
        let mut h = H::new();
        h.obs(0.0, vec![working(1, 1)], &[]);
        assert_eq!(h.obs(40.0, vec![done(1, 5)], &[]).len(), 1);
        assert_eq!(h.obs(50.0, vec![own_prompt(done(1, 5), 7)], &[]).len(), 1);
        assert!(h.obs(60.0, vec![done(1, 5)], &[]).is_empty());
    }

    #[test]
    fn a_risky_request_gets_review_and_never_shows_the_command() {
        let mut h = H::new();
        h.obs(0.0, vec![idle(1), idle(2)], &[]);
        let req = only(h.obs(1.0, vec![perm(1, 5), idle(2)], &[hold(1, "r1", Some("Deletes files"))]));
        let b = banner(&req);
        assert_eq!(b.action, BannerAction::Review);
        assert_eq!(b.body, "Needs a careful look.");
        assert!(!b.body.contains("npm test"));
    }

    #[test]
    fn a_second_request_on_one_tab_inside_one_interval_is_a_second_event() {
        let mut h = H::new();
        h.obs(0.0, vec![idle(1)], &[]);
        assert_eq!(h.obs(1.0, vec![perm(1, 5)], &[hold(1, "r1", None)]).len(), 1);
        // Same state, same since: only the open hold set tells them apart. Inside the batch window it is collected.
        assert!(
            h.obs(2.0, vec![perm(1, 5)], &[hold(1, "r1", None), hold(1, "r2", None)])
                .is_empty()
        );
        let req = only(h.tick(4.5));
        assert_eq!(banner(&req).title, "s1 needs you");
    }

    #[test]
    fn a_permission_that_becomes_a_question_is_a_second_event() {
        let mut h = H::new();
        h.obs(0.0, vec![idle(1)], &[]);
        assert_eq!(h.obs(1.0, vec![perm(1, 5)], &[hold(1, "r1", None)]).len(), 1);
        let req = only(h.obs(10.0, vec![question(1, 6)], &[]));
        assert_eq!(banner(&req).body, "Has a Question");
    }

    #[test]
    fn idle_working_and_ended_are_not_events() {
        let mut h = H::new();
        h.obs(0.0, vec![idle(1)], &[]);
        for (i, state) in [LiveState::Working, LiveState::Idle, LiveState::Ended]
            .into_iter()
            .enumerate()
        {
            let rows = vec![row(1, Some(live(state, "x", 10 + i as u64)))];
            assert!(h.obs(10.0 + i as f64 * 10.0, rows, &[]).is_empty());
        }
        let mut stopped = idle(1);
        stopped.state = SessionState::Exited { code: 0 };
        assert!(h.obs(60.0, vec![stopped], &[]).is_empty());
    }

    #[test]
    fn a_muted_tab_makes_no_event() {
        let mut h = H::new();
        h.obs(0.0, vec![idle(1)], &[]);
        let mut muted = perm(1, 5);
        muted.muted = true;
        assert!(h.obs(1.0, vec![muted], &[hold(1, "r1", None)]).is_empty());
        assert!(h.tick(70.0).is_empty());
    }

    #[test]
    fn a_category_with_both_switches_off_makes_no_event() {
        let mut h = H::new();
        let off = NotifyChannel {
            banner: false,
            sound: false,
        };
        h.settings.needs_you = off;
        h.obs(0.0, vec![idle(1)], &[]);
        assert!(h.obs(1.0, vec![question(1, 5)], &[]).is_empty());
        // Nor an escalation for it later.
        assert!(h.tick(70.0).is_empty());
    }

    #[test]
    fn each_switch_gates_its_own_part() {
        let mut h = H::new();
        h.settings.needs_you = NotifyChannel {
            banner: false,
            sound: true,
        };
        h.obs(0.0, vec![idle(1), idle(2)], &[]);
        let req = only(h.obs(1.0, vec![question(1, 5), idle(2)], &[]));
        assert_eq!(
            (req.banner, req.sound, req.flash),
            (None, Some(SoundKind::NeedsYou), true)
        );
        h.settings.needs_you = NotifyChannel {
            banner: true,
            sound: false,
        };
        let req = only(h.obs(10.0, vec![question(1, 5), question(2, 6)], &[]));
        assert_eq!(banner(&req).title, "s2 needs you");
        assert_eq!(req.sound, None);
    }

    #[test]
    fn a_window_in_focus_notifies_nothing_and_replays_nothing_later() {
        let mut h = H::new();
        h.obs(0.0, vec![idle(1), idle(2)], &[]);
        h.view(0.5, true, &["t1"]);
        assert!(h.obs(1.0, vec![question(1, 5), idle(2)], &[]).is_empty());
        // A tab in the window but not in view is still the window in focus.
        assert!(h.obs(2.0, vec![question(1, 5), question(2, 6)], &[]).is_empty());
        assert!(h.tick(70.0).is_empty());
        // Leaving the window tells neither, at once or a minute later: the one in view or not.
        h.view(80.0, false, &["t1"]);
        assert!(h.tick(81.0).is_empty());
        assert!(h.obs(83.0, vec![question(1, 5), question(2, 6)], &[]).is_empty());
        assert!(h.tick(200.0).is_empty());
    }

    #[test]
    fn an_unfocused_window_notifies_even_for_a_visible_tab() {
        let mut h = H::new();
        h.obs(0.0, vec![idle(1)], &[]);
        h.view(1.0, false, &["t1"]);
        assert_eq!(h.obs(2.0, vec![question(1, 5)], &[]).len(), 1);
    }

    #[test]
    fn done_waits_for_thirty_seconds_in_the_background() {
        let mut h = H::new();
        h.obs(0.0, vec![working(1, 1), working(2, 1)], &[]);
        // No view has ever been reported: everything is in the background since the engine started.
        assert!(h.obs(29.0, vec![done(1, 5), working(2, 1)], &[]).is_empty());
        let req = only(h.obs(31.0, vec![done(1, 5), done(2, 6)], &[]));
        assert_eq!(banner(&req).title, "s2 is done");
        assert_eq!(banner(&req).body, "Done");
        assert_eq!(req.sound, Some(SoundKind::Done));
        assert!(!req.flash);
        // The Done that was too early is not replayed once the thirty seconds pass.
        assert!(h.tick(50.0).is_empty());
    }

    #[test]
    fn done_counts_the_time_since_the_tab_was_last_in_view() {
        let mut h = H::new();
        h.obs(0.0, vec![working(1, 1)], &[]);
        h.view(1.0, true, &["t1"]);
        h.view(100.0, false, &["t1"]);
        assert!(h.obs(120.0, vec![done(1, 5)], &[]).is_empty());
        h.obs(121.0, vec![working(1, 6)], &[]);
        let req = only(h.obs(131.0, vec![done(1, 7)], &[]));
        assert_eq!(banner(&req).title, "s1 is done");
    }

    #[test]
    fn done_shows_the_recap_and_fires_once_per_finish() {
        let mut h = H::new();
        h.obs(0.0, vec![working(1, 1)], &[]);
        let mut finished = done(1, 5);
        finished.live.as_mut().unwrap().recap = Some(stackade_protocol::api::Recap {
            text: "Fixed the build.".into(),
            at_ms: 5,
        });
        let req = only(h.obs(40.0, vec![finished.clone()], &[]));
        assert_eq!(banner(&req).body, "Fixed the build.");
        assert!(h.obs(41.0, vec![finished], &[]).is_empty());
        h.obs(50.0, vec![working(1, 6)], &[]);
        assert_eq!(h.obs(90.0, vec![done(1, 7)], &[]).len(), 1);
    }

    #[test]
    fn an_error_is_an_event_with_its_own_sound() {
        let mut h = H::new();
        h.obs(0.0, vec![working(1, 1)], &[]);
        // The row's Title Case line reads in sentence case inside the banner's sentence (the owner's ruling on #460).
        let failed = row(1, Some(live(LiveState::Error, "Rate Limit Reached", 5)));
        let req = only(h.obs(1.0, vec![failed.clone()], &[]));
        assert_eq!(banner(&req).title, "s1 stopped");
        assert_eq!(banner(&req).body, "Stopped: rate limit reached.");
        assert_eq!(req.sound, Some(SoundKind::Error));
        assert!(!req.flash);
        assert!(h.obs(2.0, vec![failed], &[]).is_empty());
    }

    /// A tab launched as an own agent whose program is Claude Code's (a preset) shows Claude Code's status under the own
    /// agent's harness (#420): its error banner reads Claude Code's line as a row launched as Claude Code does.
    #[test]
    fn an_own_agent_running_claude_codes_program_has_its_error_line_recased() {
        let own = |live: LiveStatus| {
            let mut r = row(1, Some(live));
            r.agent = Some("stand-in".into());
            r.harness = Some("stand-in".into());
            r
        };
        let hooks: HashMap<String, String> = [("t1".to_string(), "claude".to_string())].into();
        let mut h = H::new();
        let mut obs = |secs: f64, row: SessionInfo| {
            let now = h.at(secs);
            h.e.observe(
                &snap(vec![row]),
                &ReportedWaits::default(),
                &[],
                &HashSet::new(),
                &hooks,
                &h.settings,
                h.minute,
                now,
            )
        };
        obs(0.0, own(live(LiveState::Working, "Thinking", 1)));
        let req = only(obs(1.0, own(live(LiveState::Error, "Server Error", 5))));
        assert_eq!(banner(&req).body, "Stopped: server error.");
    }

    /// A turn that goes on with `running` subagents at work.
    fn subagents(number: u32, running: u32) -> SessionInfo {
        let mut l = live(LiveState::Working, "Thinking", 1);
        l.subagents = running;
        row(number, Some(l))
    }

    /// #472: a finished subagent tells nothing: no sound, no banner, no flash.
    #[test]
    fn a_finished_subagent_says_nothing() {
        let mut h = H::new();
        h.obs(0.0, vec![subagents(1, 2)], &[]);
        assert!(h.obs(60.0, vec![subagents(1, 1)], &[]).is_empty());
        assert!(h.obs(70.0, vec![subagents(1, 0)], &[]).is_empty());
        assert!(h.tick(80.0).is_empty());
    }

    /// #472: beside a Done that background work brought, the person's own wait (a subagent's permission or question among
    /// them) with its reminder, an error and a stopped harness are told as ever. Only a Done is ever marked.
    #[test]
    fn a_wait_an_error_and_a_stop_are_told_beside_a_woken_done() {
        let mut h = H::new();
        h.obs(0.0, vec![working(1, 1), working(2, 1)], &[]);
        assert!(h.obs(40.0, vec![woken(1, 5), working(2, 1)], &[]).is_empty());
        let mut asks = perm(1, 50);
        asks.live.as_mut().expect("a wait is live").woken = true;
        let req = only(h.obs(50.0, vec![asks, working(2, 1)], &[hold(1, "r1", None)]));
        assert_eq!((req.sound, req.flash), (Some(SoundKind::NeedsYou), true));
        assert!(req.banner.is_some());
        assert_eq!(only(h.tick(111.0)).sound, Some(SoundKind::Escalation));
        let req = only(h.obs(120.0, vec![question(1, 60), working(2, 1)], &[]));
        assert_eq!(req.sound, Some(SoundKind::NeedsYou));
        let failed = row(2, Some(live(LiveState::Error, "Server Error", 70)));
        let req = only(h.obs(130.0, vec![question(1, 60), failed], &[]));
        assert_eq!(req.sound, Some(SoundKind::Error));

        let mut h = H::new();
        h.obs(
            0.0,
            vec![typed(Some("grok"), CommandState::Running), working(2, 1)],
            &[],
        );
        let rows = vec![typed(None, prompt(Some(0))), woken(2, 5)];
        let req = only(h.obs(40.0, rows, &[]));
        assert_eq!(banner(&req).title, "app · s1 stopped");
    }

    fn three_idle() -> Vec<SessionInfo> {
        vec![idle(3), idle(5), idle(7)]
    }

    #[test]
    fn the_first_event_goes_out_at_once_and_the_next_ones_become_one_banner() {
        let mut h = H::new();
        h.obs(0.0, three_idle(), &[]);
        assert_eq!(h.obs(1.0, vec![question(3, 5), idle(5), idle(7)], &[]).len(), 1);
        assert!(
            h.obs(1.5, vec![question(3, 5), question(5, 6), idle(7)], &[])
                .is_empty()
        );
        assert!(
            h.obs(2.5, vec![question(3, 5), question(5, 6), question(7, 7)], &[])
                .is_empty()
        );
        assert!(h.tick(3.9).is_empty());
        let req = only(h.tick(4.0));
        let b = banner(&req);
        assert_eq!(b.title, "3 terminals need you");
        assert_eq!(b.body, "app · s3, app · s5 and app · s7");
        assert_eq!(b.meta, "3 terminals");
        assert_eq!(b.action, BannerAction::Open);
        assert_eq!(b.tab_id, None);
        assert!(req.flash);
        // The window is over: nothing more, and the next event is a first one again.
        assert!(h.tick(5.0).is_empty());
    }

    #[test]
    fn a_batch_drops_the_sessions_that_stopped_needing_you() {
        let mut h = H::new();
        h.obs(0.0, three_idle(), &[]);
        h.obs(1.0, vec![question(3, 5), idle(5), idle(7)], &[]);
        h.obs(1.5, vec![question(3, 5), question(5, 6), idle(7)], &[]);
        h.obs(2.0, vec![question(3, 5), question(5, 6), question(7, 7)], &[]);
        h.obs(3.0, vec![question(3, 5), working(5, 8), question(7, 7)], &[]);
        let req = only(h.tick(4.0));
        assert_eq!(banner(&req).title, "2 terminals need you");
        assert_eq!(banner(&req).body, "app · s3 and app · s7");
    }

    #[test]
    fn a_batch_with_nobody_left_sends_nothing() {
        let mut h = H::new();
        h.obs(0.0, three_idle(), &[]);
        h.obs(1.0, vec![question(3, 5), idle(5), idle(7)], &[]);
        h.obs(2.0, vec![question(3, 5), question(5, 6), idle(7)], &[]);
        h.obs(3.0, vec![question(3, 5), working(5, 8), idle(7)], &[]);
        assert!(h.tick(4.0).is_empty());
    }

    #[test]
    fn a_batch_with_a_risky_request_says_review() {
        let mut h = H::new();
        h.obs(0.0, three_idle(), &[]);
        h.obs(1.0, vec![question(3, 5), idle(5), idle(7)], &[]);
        h.obs(
            2.0,
            vec![question(3, 5), perm(5, 6), idle(7)],
            &[hold(5, "r", Some("Deletes files"))],
        );
        let req = only(h.tick(4.0));
        assert_eq!(banner(&req).action, BannerAction::Review);
    }

    #[test]
    fn categories_batch_apart() {
        let mut h = H::new();
        h.obs(0.0, vec![idle(1), working(2, 1)], &[]);
        assert_eq!(h.obs(40.0, vec![question(1, 5), working(2, 1)], &[]).len(), 1);
        // A Done inside the needs-you window is a first event of its own category.
        assert_eq!(h.obs(41.0, vec![question(1, 5), done(2, 6)], &[]).len(), 1);
    }

    #[test]
    fn sounds_follow_a_limit_of_one_per_three_seconds_per_category() {
        let mut h = H::new();
        h.obs(0.0, three_idle(), &[]);
        h.obs(1.0, vec![question(3, 5), idle(5), idle(7)], &[]);
        h.obs(2.0, vec![question(3, 5), question(5, 6), idle(7)], &[]);
        // The batch at 4.0 sounds (3 s since the first) ...
        assert_eq!(only(h.tick(4.0)).sound, Some(SoundKind::NeedsYou));
        // ... so a new first event at 5.0 gets its banner and no sound.
        let req = only(h.obs(5.0, vec![question(3, 5), question(5, 6), question(7, 7)], &[]));
        assert_eq!(banner(&req).title, "s7 needs you");
        assert_eq!(req.sound, None);
        assert!(req.flash);
    }

    #[test]
    fn quiet_hours_hold_back_the_sound_and_the_flash_but_not_the_banner() {
        let mut h = H::new();
        h.settings.quiet_hours = QuietHours {
            enabled: true,
            start: "22:00".into(),
            end: "08:00".into(),
        };
        h.minute = 23 * 60;
        h.obs(0.0, vec![idle(1)], &[]);
        let req = only(h.obs(1.0, vec![question(1, 5)], &[]));
        assert!(req.banner.is_some());
        assert_eq!((req.sound, req.flash), (None, false));
    }

    #[test]
    fn quiet_hours_table() {
        let q = |start: &str, end: &str| QuietHours {
            enabled: true,
            start: start.into(),
            end: end.into(),
        };
        let at = |h: u16, m: u16| h * 60 + m;
        let night = q("22:00", "08:00");
        assert!(!in_quiet_hours(&night, at(21, 59)));
        assert!(in_quiet_hours(&night, at(22, 0)));
        assert!(in_quiet_hours(&night, at(3, 0)));
        assert!(in_quiet_hours(&night, at(7, 59)));
        assert!(!in_quiet_hours(&night, at(8, 0)));
        let day = q("09:00", "17:00");
        assert!(!in_quiet_hours(&day, at(8, 59)));
        assert!(in_quiet_hours(&day, at(9, 0)));
        assert!(in_quiet_hours(&day, at(16, 59)));
        assert!(!in_quiet_hours(&day, at(17, 0)));
        let same = q("10:00", "10:00");
        for m in [at(0, 0), at(10, 0), at(15, 0)] {
            assert!(!in_quiet_hours(&same, m));
        }
        let off = QuietHours {
            enabled: false,
            ..night.clone()
        };
        assert!(!in_quiet_hours(&off, at(23, 0)));
        assert!(!in_quiet_hours(&q("late", "08:00"), at(23, 0)));
    }

    #[test]
    fn a_wait_that_lasts_a_minute_escalates_once() {
        let mut h = H::new();
        h.obs(0.0, vec![idle(1), idle(2)], &[]);
        h.obs(1.0, vec![perm(1, 5), idle(2)], &[hold(1, "r1", None)]);
        assert!(h.tick(60.9).is_empty());
        let req = only(h.tick(61.0));
        let b = banner(&req);
        assert_eq!(b.title, "s1 needs you");
        assert_eq!(b.body, "s1 has waited 1 min to run a command");
        assert_eq!(b.tab_id.as_deref(), Some("t1"));
        assert_eq!(req.sound, Some(SoundKind::Escalation));
        assert!(req.flash);
        assert!(h.tick(200.0).is_empty());
        // A question reads "for an answer".
        h.obs(300.0, vec![question(1, 9), idle(2)], &[]);
        assert_eq!(banner(&only(h.tick(361.0))).body, "s1 has waited 1 min for an answer");
    }

    /// #797: the reminder reads the row as it is then, also where the hook's words came after the wait was told, and never
    /// a terminal program's own message.
    #[test]
    fn an_escalation_names_what_the_row_asks_for_by_then() {
        let asks = |phrase: &str| row(1, Some(live(LiveState::NeedsPermission, phrase, 5)));
        let mut h = H::new();
        h.obs(0.0, vec![idle(1)], &[]);
        h.obs(1.0, vec![asks("Needs Permission")], &[]);
        h.obs(3.0, vec![asks("Has a Plan to Approve")], &[]);
        assert_eq!(
            banner(&only(h.tick(61.0))).body,
            "s1 has waited 1 min for you to approve its plan"
        );
        let mut h = H::new();
        h.obs(0.0, vec![row(1, None)], &[]);
        h.obs(1.0, vec![attention(1, 5, Some("Wants to Run Bash"))], &[]);
        assert_eq!(banner(&only(h.tick(61.0))).body, "s1 has waited 1 min for an answer");
    }

    #[test]
    fn an_escalation_for_a_risky_request_says_review_and_hides_the_command() {
        let mut h = H::new();
        h.obs(0.0, vec![idle(1)], &[]);
        h.obs(1.0, vec![perm(1, 5)], &[hold(1, "r1", Some("Deletes files"))]);
        let req = only(h.tick(61.0));
        assert_eq!(banner(&req).action, BannerAction::Review);
        assert!(!banner(&req).body.contains("npm test"));
    }

    #[test]
    fn a_tab_seen_in_between_does_not_escalate() {
        let mut h = H::new();
        h.obs(0.0, vec![idle(1)], &[]);
        h.obs(1.0, vec![question(1, 5)], &[]);
        h.view(30.0, true, &["t1"]);
        h.view(31.0, false, &["t1"]);
        assert!(h.tick(61.0).is_empty());
        assert!(h.tick(300.0).is_empty());
    }

    /// #810: being in the window is enough, whichever tab it shows.
    #[test]
    fn a_visit_with_another_tab_in_view_drops_the_reminder() {
        let mut h = H::new();
        h.obs(0.0, vec![idle(1), idle(2)], &[]);
        h.obs(1.0, vec![question(1, 5), idle(2)], &[]);
        h.view(30.0, true, &["t2"]);
        h.view(31.0, false, &["t2"]);
        assert!(h.tick(61.0).is_empty());
        assert!(h.tick(300.0).is_empty());
    }

    /// The main area draws t1 but it isn't at its last line, or a view covers it: `visible_tabs` leaves it out.
    fn view_covered(h: &mut H, secs: f64, focused: bool) {
        let now = h.at(secs);
        h.e.set_view(
            UiView {
                window_focused: focused,
                visible_tabs: Vec::new(),
                main_tab: Some("t1".into()),
                selected_tab: None,
            },
            now,
        );
    }

    #[test]
    fn time_covered_or_scrolled_up_in_a_focused_window_counts_as_out_of_sight_for_done() {
        let mut h = H::new();
        h.obs(0.0, vec![working(1, 1)], &[]);
        view_covered(&mut h, 1.0, true);
        view_covered(&mut h, 40.0, false);
        let req = only(h.obs(41.0, vec![done(1, 5)], &[]));
        assert_eq!(banner(&req).title, "s1 is done");
        // The same window with t1 at its last line saw it: no banner within the 30 s.
        let mut h = H::new();
        h.obs(0.0, vec![working(1, 1)], &[]);
        h.view(1.0, true, &["t1"]);
        h.view(40.0, false, &["t1"]);
        assert!(h.obs(41.0, vec![done(1, 5)], &[]).is_empty());
    }

    #[test]
    fn a_visit_to_a_covered_tab_drops_its_reminder() {
        let mut h = H::new();
        h.obs(0.0, vec![idle(1)], &[]);
        h.obs(1.0, vec![question(1, 5)], &[]);
        view_covered(&mut h, 30.0, true);
        view_covered(&mut h, 31.0, false);
        assert!(h.tick(61.0).is_empty());
    }

    /// #810: a reminder that came due while the window was in front isn't kept for when it is left.
    #[test]
    fn a_reminder_due_while_the_window_is_in_front_never_goes_out() {
        let mut h = H::new();
        h.obs(0.0, vec![idle(1), idle(2)], &[]);
        h.obs(1.0, vec![question(1, 5), idle(2)], &[]);
        h.view(30.0, true, &["t2"]);
        assert!(h.tick(61.0).is_empty());
        h.view(70.0, false, &["t2"]);
        assert!(h.tick(70.1).is_empty());
        assert!(h.tick(200.0).is_empty());
    }

    /// #810: what was collected for one banner isn't told to a person who has been in the window since, and what comes
    /// after they leave is told at once, not lost in the batch that was dropped.
    #[test]
    fn a_visit_drops_a_batch_and_what_comes_after_is_told() {
        let mut h = H::new();
        h.obs(0.0, three_idle(), &[]);
        h.obs(1.0, vec![question(3, 5), idle(5), idle(7)], &[]);
        h.obs(1.5, vec![question(3, 5), question(5, 6), idle(7)], &[]);
        h.view(2.0, true, &[]);
        h.view(2.5, false, &[]);
        let req = only(h.obs(3.0, vec![question(3, 5), question(5, 6), question(7, 7)], &[]));
        assert_eq!(banner(&req).title, "s7 needs you");
        assert!(h.tick(4.5).is_empty());
    }

    /// Tab 1's terminal program, which called first at `first`, calls again at `again`.
    fn calls_again(h: &mut H, secs: f64, first: u64, again: u64) -> Vec<NotifyRequest> {
        h.waits.called.insert("t1".into(), again);
        h.obs(secs, vec![attention(1, first, None), idle(2)], &[])
    }

    /// #810: a wait that was told isn't told again by its program's next call, also after a visit to the window, which drops
    /// its reminder for good.
    #[test]
    fn a_told_wait_says_nothing_when_its_program_calls_again_after_a_visit() {
        let mut h = H::new();
        h.obs(0.0, vec![row(1, None), idle(2)], &[]);
        assert_eq!(calls_again(&mut h, 1.0, 1_000, 1_000).len(), 1);
        assert!(calls_again(&mut h, 5.0, 1_000, 5_000).is_empty());
        h.view(10.0, true, &["t2"]);
        h.leave(11.0, 11_000);
        for secs in [12, 20, 90] {
            assert!(calls_again(&mut h, secs as f64, 1_000, secs * 1_000).is_empty());
            assert!(h.tick(secs as f64).is_empty());
        }
    }

    /// #810: a wait that was collected for a banner which a visit dropped wasn't told, so its program's next call is. The
    /// one that the batch began with was.
    #[test]
    fn a_call_after_a_visit_that_dropped_its_batch_is_told() {
        for first_in_batch in [false, true] {
            let mut h = H::new();
            h.obs(0.0, vec![row(1, None), idle(2)], &[]);
            if !first_in_batch {
                assert_eq!(h.obs(1.0, vec![row(1, None), question(2, 900)], &[]).len(), 1);
            }
            let told = calls_again(&mut h, 1.5, 1_500, 1_500).len();
            assert_eq!(told, usize::from(first_in_batch));
            h.view(2.0, true, &["t2"]);
            h.leave(2.5, 2_500);
            // The call before the visit isn't told after it.
            assert!(calls_again(&mut h, 3.0, 1_500, 2_400).is_empty());
            let told = calls_again(&mut h, 4.0, 1_500, 4_000).len();
            assert_eq!(told, usize::from(!first_in_batch));
            assert!(calls_again(&mut h, 9.0, 1_500, 9_000).is_empty());
        }
    }

    /// #810: another call on a wait that wasn't told follows the rules of a first one: none on a muted tab, nor later for
    /// a call that came while it was.
    #[test]
    fn another_call_on_a_muted_tab_is_not_told_then_or_later() {
        let mut h = H::new();
        h.obs(0.0, vec![row(1, None)], &[]);
        h.view(0.5, true, &[]);
        assert!(h.obs(1.0, vec![attention(1, 1_000, None)], &[]).is_empty());
        h.leave(2.0, 2_000);
        h.waits.called.insert("t1".into(), 3_000);
        let mut muted = attention(1, 1_000, None);
        muted.muted = true;
        assert!(h.obs(3.0, vec![muted], &[]).is_empty());
        assert!(h.obs(4.0, vec![attention(1, 1_000, None)], &[]).is_empty());
        assert!(h.tick(70.0).is_empty());
    }

    /// #810: a wait that came with the window in front and is only told after it was left, as it is held for its hook's
    /// words, says nothing. One that comes after is told as ever.
    #[test]
    fn a_wait_held_for_its_words_says_nothing_once_the_window_is_left() {
        let bare = |since: u64| row(1, Some(live(LiveState::NeedsPermission, "Needs Permission", since)));
        let mut h = H::new();
        h.obs(0.0, vec![working(1, 1)], &[]);
        h.view(0.5, true, &[]);
        h.waits.wordless.insert("t1".into());
        assert!(h.obs(1.0, vec![bare(1_000)], &[]).is_empty());
        h.leave(1.2, 1_200);
        assert!(h.obs(1.6, vec![bare(1_000)], &[]).is_empty());
        assert!(h.tick(70.0).is_empty());
        h.waits.wordless.clear();
        h.obs(80.0, vec![working(1, 80_000)], &[]);
        assert_eq!(h.obs(81.0, vec![perm(1, 81_000)], &[]).len(), 1);
        assert_eq!(h.tick(141.0).len(), 1, "its reminder");
    }

    /// #810: the registry holds a Stop back before the row reads Done, and tells one that something else took off the row
    /// at once. Its time is the Stop's: the window was in front then, so neither says anything.
    #[test]
    fn a_done_held_back_says_nothing_once_the_window_is_left() {
        let mut h = H::new();
        h.obs(0.0, vec![working(1, 1), working(2, 1)], &[]);
        h.view(40.0, true, &["t1"]);
        // t2's turn ends here, out of view, and the row still reads Working.
        h.leave(41.0, 41_000);
        assert!(h.obs(42.5, vec![working(1, 1), done(2, 40_500)], &[]).is_empty());
        h.waits.passed.insert("t2".into(), 40_800);
        assert!(h.obs(43.0, vec![working(1, 1), working(2, 41_500)], &[]).is_empty());
        // A turn that ends after the window was left is told.
        assert_eq!(h.obs(80.0, vec![working(1, 1), done(2, 80_000)], &[]).len(), 1);
    }

    /// #810: of two requests open at once one shows again after the first one's end. It came while the window was in front,
    /// so it gets no reminder after it is left.
    #[test]
    fn a_wait_that_shows_again_after_the_window_is_left_gets_no_reminder() {
        let mut h = H::new();
        h.obs(0.0, vec![working(1, 1)], &[]);
        h.view(1.0, true, &["t1"]);
        assert!(h.obs(2.0, vec![perm(1, 2_000)], &[]).is_empty());
        assert!(h.obs(3.0, vec![working(1, 3_000)], &[]).is_empty());
        h.leave(4.0, 4_000);
        h.waits.again.insert("t1".into());
        assert!(h.obs(5.0, vec![perm(1, 2_000)], &[]).is_empty());
        assert!(h.tick(70.0).is_empty());
    }

    /// #810: a harness that left the front of its shell while the window was in front stopped then, whenever the prompt
    /// comes back.
    #[test]
    fn a_harness_that_stopped_in_front_says_nothing_when_its_prompt_comes_back() {
        let mut h = H::new();
        h.obs(0.0, vec![typed(Some("grok"), CommandState::Running)], &[]);
        h.view(1.0, true, &["t1"]);
        assert!(h.obs(2.0, vec![typed(None, CommandState::Running)], &[]).is_empty());
        h.leave(3.0, 3_000);
        assert!(h.obs(20.0, vec![typed(None, prompt(Some(0)))], &[]).is_empty());
        assert!(h.tick(70.0).is_empty());
    }

    #[test]
    fn a_wait_that_ended_does_not_escalate() {
        let mut h = H::new();
        h.obs(0.0, vec![idle(1)], &[]);
        h.obs(1.0, vec![question(1, 5)], &[]);
        h.obs(30.0, vec![working(1, 6)], &[]);
        assert!(h.tick(61.0).is_empty());
    }

    #[test]
    fn a_new_wait_resets_the_escalation() {
        let mut h = H::new();
        h.obs(0.0, vec![idle(1)], &[]);
        h.obs(1.0, vec![perm(1, 5)], &[hold(1, "r1", None)]);
        h.obs(40.0, vec![perm(1, 5)], &[hold(1, "r2", None)]);
        assert!(h.tick(61.0).is_empty());
        let req = only(h.tick(100.0));
        assert_eq!(banner(&req).body, "s1 has waited 1 min to run a command");
    }

    #[test]
    fn an_escalation_in_quiet_hours_keeps_its_banner_only() {
        let mut h = H::new();
        h.settings.quiet_hours = QuietHours {
            enabled: true,
            start: "22:00".into(),
            end: "08:00".into(),
        };
        h.minute = 3 * 60;
        h.obs(0.0, vec![idle(1)], &[]);
        h.obs(1.0, vec![question(1, 5)], &[]);
        let req = only(h.tick(61.0));
        assert!(req.banner.is_some());
        assert_eq!((req.sound, req.flash), (None, false));
    }

    /// #715: no request is held, so a permission is told at once, and once.
    #[test]
    fn a_permission_with_no_hold_is_told_at_once() {
        let mut h = H::new();
        h.obs(0.0, vec![idle(1)], &[]);
        let req = only(h.obs(1.0, vec![perm(1, 5)], &[]));
        assert_eq!(banner(&req).body, "Wants to Run Bash");
        assert!(h.obs(1.2, vec![perm(1, 5)], &[]).is_empty());
        assert!(h.tick(2.0).is_empty());
        assert!(h.tick(5.0).is_empty());
    }

    /// #715: a request that comes after an answer StackADE never heard of has a new time, and is told as its own.
    #[test]
    fn a_later_permission_is_told_again() {
        let mut h = H::new();
        h.obs(0.0, vec![idle(1)], &[]);
        only(h.obs(1.0, vec![perm(1, 5)], &[]));
        let req = only(h.obs(10.0, vec![perm(1, 9_000)], &[]));
        assert_eq!(banner(&req).body, "Wants to Run Bash");
    }

    /// An open row that runs a recognised harness (Grok), which has no live status.
    fn grok(number: u32) -> SessionInfo {
        let mut info = row(number, None);
        info.agent = Some("grok".into());
        info
    }

    fn exited(mut info: SessionInfo, code: i32) -> SessionInfo {
        info.state = SessionState::Exited { code };
        info
    }

    #[test]
    fn a_recognised_harness_that_exits_raises_one_stopped_notice_named_by_its_label() {
        let mut h = H::new();
        h.obs(0.0, vec![grok(1)], &[]);
        let req = only(h.obs(1.0, vec![exited(grok(1), 0)], &[]));
        let b = banner(&req);
        assert_eq!(b.title, "app · s1 stopped");
        assert_eq!(b.body, "Stopped running.");
        assert_eq!(b.meta, "app · s1");
        assert_eq!(b.action, BannerAction::Open);
        assert_eq!(b.tab_id.as_deref(), Some("t1"));
        assert_eq!(req.sound, Some(SoundKind::Done));
        assert!(!req.flash);
        // The same exit seen again says nothing more.
        assert!(h.obs(2.0, vec![exited(grok(1), 0)], &[]).is_empty());
        assert!(h.tick(10.0).is_empty());
    }

    #[test]
    fn a_failure_stops_it_the_same_as_a_clean_exit() {
        for code in [1, 130, -1, -1073741510] {
            let mut h = H::new();
            h.obs(0.0, vec![grok(1)], &[]);
            let req = only(h.obs(1.0, vec![exited(grok(1), code)], &[]));
            assert_eq!(banner(&req).title, "app · s1 stopped", "exit code {code}");
            assert_eq!(req.sound, Some(SoundKind::Done));
        }
    }

    #[test]
    fn a_stop_that_was_already_there_or_is_not_a_recognised_harnesss_is_silent() {
        let mut h = H::new();
        // Seen Exited at the first look: it stopped in an earlier run.
        assert!(h.obs(0.0, vec![exited(grok(1), 0)], &[]).is_empty());
        assert!(h.obs(1.0, vec![exited(grok(1), 0)], &[]).is_empty());
        // An Ended row (restored from layout.json) never ran in this one.
        let mut ended = grok(2);
        ended.state = SessionState::Ended;
        h.obs(2.0, vec![ended.clone(), grok(3)], &[]);
        assert!(h.obs(3.0, vec![ended.clone(), grok(3)], &[]).is_empty());
        // A supported harness's exit is not told here, and neither is a plain shell's.
        let mut shell = row(4, None);
        shell.agent = None;
        h.obs(4.0, vec![row(5, None), shell.clone()], &[]);
        assert!(
            h.obs(5.0, vec![exited(row(5, None), 1), exited(shell, 1)], &[])
                .is_empty()
        );
        assert!(h.tick(70.0).is_empty());
    }

    #[test]
    fn the_stopped_notice_follows_the_usual_rules() {
        // None while the window is in focus: the terminal is seen.
        let mut h = H::new();
        h.obs(0.0, vec![grok(1)], &[]);
        h.view(0.5, true, &["t1"]);
        assert!(h.obs(1.0, vec![exited(grok(1), 0)], &[]).is_empty());
        h.view(2.0, false, &["t1"]);
        assert!(h.tick(10.0).is_empty());
        // None for a muted terminal.
        let mut h = H::new();
        let mut muted = grok(1);
        muted.muted = true;
        h.obs(0.0, vec![muted.clone()], &[]);
        assert!(h.obs(1.0, vec![exited(muted, 0)], &[]).is_empty());
        // The banner and sound switches are Done's: with both off, nothing; with the sound off, the banner alone.
        let mut h = H::new();
        h.settings.done = NotifyChannel {
            banner: false,
            sound: false,
        };
        h.obs(0.0, vec![grok(1), grok(2)], &[]);
        assert!(h.obs(1.0, vec![exited(grok(1), 0), grok(2)], &[]).is_empty());
        h.settings.done = NotifyChannel {
            banner: true,
            sound: false,
        };
        let req = only(h.obs(10.0, vec![exited(grok(1), 0), exited(grok(2), 0)], &[]));
        assert_eq!(banner(&req).title, "app · s2 stopped");
        assert_eq!(req.sound, None);
        // Quiet hours hold back the sound, not the banner.
        let mut h = H::new();
        h.settings.quiet_hours = QuietHours {
            enabled: true,
            start: "11:00".into(),
            end: "13:00".into(),
        };
        h.obs(0.0, vec![grok(1)], &[]);
        let req = only(h.obs(1.0, vec![exited(grok(1), 0)], &[]));
        assert!(req.banner.is_some());
        assert_eq!(req.sound, None);
    }

    #[test]
    fn a_stop_is_told_without_waiting_for_the_thirty_seconds_done_waits() {
        let mut h = H::new();
        h.obs(0.0, vec![grok(1)], &[]);
        h.view(1.0, true, &["t1"]);
        h.view(5.0, false, &["t1"]);
        assert_eq!(h.obs(6.0, vec![exited(grok(1), 0)], &[]).len(), 1);
    }

    #[test]
    fn stops_inside_one_window_are_one_banner_and_a_restart_in_between_drops_one() {
        let all_stopped = || vec![exited(grok(1), 0), exited(grok(2), 1), exited(grok(3), 0)];
        let mut h = H::new();
        h.obs(0.0, vec![grok(1), grok(2), grok(3)], &[]);
        let first = only(h.obs(1.0, vec![exited(grok(1), 0), grok(2), grok(3)], &[]));
        assert_eq!(banner(&first).title, "app · s1 stopped");
        assert!(h.obs(1.5, all_stopped(), &[]).is_empty());
        let batch = only(h.tick(4.5));
        assert_eq!(banner(&batch).title, "3 terminals stopped");
        assert_eq!(banner(&batch).body, "app · s1, app · s2 and app · s3");
        assert_eq!(banner(&batch).tab_id, None);
        assert_eq!(batch.sound, Some(SoundKind::Done));
        // The third is started again before the window ends: it is no longer one of those that stopped.
        let mut h = H::new();
        h.obs(0.0, vec![grok(1), grok(2), grok(3)], &[]);
        h.obs(1.0, vec![exited(grok(1), 0), grok(2), grok(3)], &[]);
        h.obs(1.5, all_stopped(), &[]);
        h.obs(2.0, vec![exited(grok(1), 0), exited(grok(2), 1), grok(3)], &[]);
        let batch = only(h.tick(4.5));
        assert_eq!(banner(&batch).title, "2 terminals stopped");
        assert_eq!(banner(&batch).body, "app · s1 and app · s2");
    }

    #[test]
    fn a_restarted_harness_that_exits_again_is_stopped_again() {
        let mut h = H::new();
        h.obs(0.0, vec![grok(1)], &[]);
        assert_eq!(h.obs(1.0, vec![exited(grok(1), 0)], &[]).len(), 1);
        h.obs(2.0, vec![grok(1)], &[]);
        assert_eq!(h.obs(10.0, vec![exited(grok(1), 2)], &[]).len(), 1);
    }

    /// A shell row with Grok typed into it: in front, running, or back at the prompt.
    fn typed(foreground: Option<&str>, command: CommandState) -> SessionInfo {
        typed_n(1, foreground, command)
    }

    fn typed_n(number: u32, foreground: Option<&str>, command: CommandState) -> SessionInfo {
        let mut info = row(number, None);
        info.agent = None;
        info.command = command;
        info.foreground = foreground.map(|agent| stackade_protocol::api::Foreground {
            program: agent.into(),
            command_line: None,
            agent: Some(agent.into()),
        });
        info
    }

    /// The shell at its prompt, after a command that ended with `last_exit`.
    fn prompt(last_exit: Option<i32>) -> CommandState {
        CommandState::Prompt {
            last_exit,
            number: None,
        }
    }

    #[test]
    fn a_harness_typed_into_a_shell_is_stopped_when_the_prompt_is_back() {
        let mut h = H::new();
        h.obs(0.0, vec![typed(None, prompt(None))], &[]);
        h.obs(1.0, vec![typed(Some("grok"), CommandState::Running)], &[]);
        assert!(
            h.obs(2.0, vec![typed(Some("grok"), CommandState::Running)], &[])
                .is_empty()
        );
        let req = only(h.obs(3.0, vec![typed(None, prompt(Some(130)))], &[]));
        assert_eq!(banner(&req).title, "app · s1 stopped");
        assert!(h.obs(4.0, vec![typed(None, prompt(None))], &[]).is_empty());
    }

    #[test]
    fn a_launched_harness_that_returns_to_its_shell_is_stopped_once_with_the_row_still_running() {
        let gone: HashSet<String> = ["t1".to_string()].into();
        let mut h = H::new();
        let look = |h: &mut H, secs: f64, exited: &HashSet<String>| {
            let now = h.at(secs);
            h.e.observe(
                &snap(vec![grok(1)]),
                &ReportedWaits::default(),
                &[],
                exited,
                &HashMap::new(),
                &h.settings,
                h.minute,
                now,
            )
        };
        look(&mut h, 0.0, &HashSet::new());
        assert!(look(&mut h, 1.0, &HashSet::new()).is_empty());
        let req = only(look(&mut h, 2.0, &gone));
        assert_eq!(banner(&req).title, "app · s1 stopped");
        // Seen again, it says nothing more, and neither does the shell ending later.
        assert!(look(&mut h, 3.0, &gone).is_empty());
        assert!(h.tick(10.0).is_empty());
        assert!(h.obs(11.0, vec![exited(grok(1), 0)], &[]).is_empty());
        // A restart starts it again, and its end is a stop again.
        look(&mut h, 12.0, &HashSet::new());
        assert_eq!(look(&mut h, 13.0, &gone).len(), 1);
        // One already returned at the first look stopped in an earlier run.
        let mut h = H::new();
        assert!(look(&mut h, 0.0, &gone).is_empty());
        assert!(look(&mut h, 1.0, &gone).is_empty());
    }

    #[test]
    fn a_typed_harnesss_stop_that_comes_second_in_a_window_still_goes_out_in_the_batch() {
        let prompt = || prompt(Some(0));
        let running = || typed_n(2, Some("grok"), CommandState::Running);
        let mut h = H::new();
        h.obs(
            0.0,
            vec![
                typed_n(1, Some("grok"), CommandState::Running),
                typed_n(2, Some("grok"), CommandState::Running),
            ],
            &[],
        );
        let first = only(h.obs(1.0, vec![typed_n(1, None, prompt()), running()], &[]));
        assert_eq!(banner(&first).title, "app · s1 stopped");
        // The second one's prompt is back inside the window, and the notifier looks every 250 ms after that.
        assert!(
            h.obs(1.5, vec![typed_n(1, None, prompt()), typed_n(2, None, prompt())], &[])
                .is_empty()
        );
        assert!(
            h.obs(2.0, vec![typed_n(1, None, prompt()), typed_n(2, None, prompt())], &[])
                .is_empty()
        );
        let batch = only(h.tick(4.5));
        assert_eq!(banner(&batch).title, "2 terminals stopped");
        assert_eq!(banner(&batch).body, "app · s1 and app · s2");
    }

    #[test]
    fn a_foreground_that_goes_before_the_prompt_is_a_stop_once_the_prompt_is_back() {
        let at_prompt = || typed(None, prompt(Some(0)));
        let mut h = H::new();
        h.obs(0.0, vec![typed(Some("grok"), CommandState::Running)], &[]);
        // The watcher read the process tree before the shell drew its prompt.
        assert!(h.obs(1.0, vec![typed(None, CommandState::Running)], &[]).is_empty());
        assert!(h.obs(2.0, vec![typed(None, CommandState::Running)], &[]).is_empty());
        let req = only(h.obs(3.0, vec![at_prompt()], &[]));
        assert_eq!(banner(&req).title, "app · s1 stopped");
        assert!(h.obs(4.0, vec![at_prompt()], &[]).is_empty());
        // A restart in between starts over: no integration reported, so no prompt to wait for.
        let mut h = H::new();
        h.obs(0.0, vec![typed(Some("grok"), CommandState::Running)], &[]);
        h.obs(1.0, vec![typed(None, CommandState::Running)], &[]);
        h.obs(2.0, vec![typed(None, CommandState::Unknown)], &[]);
        assert!(h.obs(3.0, vec![at_prompt()], &[]).is_empty());
        // The harness back in front before the prompt: it never stopped.
        let mut h = H::new();
        h.obs(0.0, vec![typed(Some("grok"), CommandState::Running)], &[]);
        h.obs(1.0, vec![typed(None, CommandState::Running)], &[]);
        h.obs(2.0, vec![typed(Some("grok"), CommandState::Running)], &[]);
        assert!(h.obs(3.0, vec![typed(None, CommandState::Running)], &[]).is_empty());
    }

    #[test]
    fn a_foreground_that_goes_without_the_prompt_is_not_a_stop() {
        // A restart or a lost reading clears the foreground, with the shell not at its prompt.
        for command in [CommandState::Unknown, CommandState::Running] {
            let mut h = H::new();
            h.obs(0.0, vec![typed(Some("grok"), CommandState::Running)], &[]);
            assert!(h.obs(1.0, vec![typed(None, command)], &[]).is_empty());
        }
        // Another harness's program, or a supported one, in front does not start a stop.
        let mut h = H::new();
        h.obs(0.0, vec![typed(Some("claude"), CommandState::Running)], &[]);
        assert!(h.obs(1.0, vec![typed(None, prompt(Some(0)))], &[]).is_empty());
    }

    #[test]
    fn a_tab_that_goes_away_is_forgotten() {
        let mut h = H::new();
        h.obs(0.0, vec![idle(1), idle(2)], &[]);
        h.obs(1.0, vec![question(1, 5), idle(2)], &[]);
        assert!(h.obs(2.0, vec![idle(2)], &[]).is_empty());
        assert!(h.tick(61.0).is_empty());
    }
}

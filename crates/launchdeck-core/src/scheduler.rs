//! The scheduler (DESIGN §3, §4.2; docs/specs/scheduler.md §5, §6): a
//! min-heap of due times, the rules for times that were missed, and the
//! thread that sleeps until the next one.
//!
//! [`Planner`] is the whole of the logic and never reads a clock: every call
//! is given the time, so tests drive it without sleeping. [`Scheduler`] is
//! the thread around it. It waits on a condition variable until the next due
//! time or a message, reads the clock again on every wake, and reports what
//! happened as [`Event`]s; it runs nothing itself.
//!
//! The thread also owns [`Runs`]: what a fired trigger becomes (a run, a
//! wait, a retry), since retries are timed here and nowhere else.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};

use crate::jobs::{CatchUp, Jobs, Trigger};
use crate::runs::{RetryDelays, RunEvent, RunOutcome, Runs, TriggerKind};
use crate::schedule::Schedule;

/// A due time reached this late or less is simply fired late. Later than
/// this, the PC slept (or the clock jumped) over it, and it was missed.
pub const LATE_GRACE: SignedDuration = SignedDuration::from_secs(60);

/// Catch-up runs start this far apart, in `jobs.toml` order (Q4).
pub const CATCH_UP_GAP: SignedDuration = SignedDuration::from_secs(10);

/// The longest sleep while something is planned (question 32): a guard
/// against a clock change Windows never announced.
pub const LONGEST_SLEEP: Duration = Duration::from_secs(3600);

/// Where the scheduler reads the time. The agent uses [`SystemClock`].
pub trait Clock: Send + Sync {
    fn now(&self) -> Timestamp;
    /// Read at start and after every [`Message::ClockMoved`].
    fn time_zone(&self) -> TimeZone;
}

/// The PC's clock and Windows' current time zone.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        Timestamp::now()
    }

    fn time_zone(&self) -> TimeZone {
        // jiff keeps the system zone for five minutes; a plan made just after
        // Windows changed it must not get the old one.
        jiff::tz::reset_system_time_zone_cache();
        TimeZone::system()
    }
}

/// Why the clock may have moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockMove {
    /// The PC woke from sleep.
    Resumed,
    /// The clock or the time zone was changed.
    Changed,
}

/// What the scheduler did, for the agent to act on and log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A job's next due time, at start and after the plan was rebuilt.
    /// `None`: nothing is due for years.
    Planned {
        job_id: String,
        next: Option<Timestamp>,
    },
    /// A schedule trigger fired: check the job's conditions and run it.
    Fired(Fired),
    /// A missed time of a job with `catch_up = "skip"`.
    MissedSkipped { job_id: String, slot: Timestamp },
    /// A time that came due while everything was paused.
    DroppedWhilePaused { job_id: String, slot: Timestamp },
    /// The plan was rebuilt from the clock.
    Rebuilt(ClockMove),
    /// Every startup job has ended for good; the catch-up runs follow.
    StartupOver,
    /// What became of a trigger: a run to start, a retry, a blocked run.
    Run(RunEvent),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fired {
    pub job_id: String,
    /// The planned time this run is for.
    pub slot: Timestamp,
    /// One run for however many times were missed.
    pub catch_up: bool,
    /// How long after `slot` it fired.
    pub late: SignedDuration,
    /// The trigger's next planned time; `None` for a catch-up run.
    pub next: Option<Timestamp>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Entry {
    /// One catch-up run of the job at this index.
    CatchUp(usize),
    /// The next time of the trigger at this index.
    Slot(usize),
}

struct PlannedJob {
    id: String,
    catch_up: CatchUp,
    /// The missed time a pending catch-up run is for.
    missed: Option<Timestamp>,
}

struct PlannedTrigger {
    job: usize,
    schedule: Schedule,
}

/// The plan: every schedule trigger's next time, and what to do when the
/// clock reaches or passes it.
pub struct Planner {
    jobs: Vec<PlannedJob>,
    triggers: Vec<PlannedTrigger>,
    /// Earliest first; ties in `jobs.toml` order.
    heap: BinaryHeap<Reverse<(Timestamp, Entry)>>,
    tz: TimeZone,
    paused: bool,
    /// When the latest catch-up run came due, so the next keeps its distance.
    last_catch_up: Option<Timestamp>,
}

impl Planner {
    /// Plans every enabled job's schedule triggers from `now`. Nothing
    /// counts as missed: what passed before the agent started comes from the
    /// run history, through [`Planner::catch_up_since`] (question 30).
    pub fn new(jobs: &Jobs, now: Timestamp, tz: TimeZone) -> Self {
        let mut planner = Self {
            jobs: Vec::new(),
            triggers: Vec::new(),
            heap: BinaryHeap::new(),
            tz,
            paused: false,
            last_catch_up: None,
        };
        for job in jobs.jobs.iter().filter(|j| j.enabled) {
            let schedules: Vec<_> = job
                .triggers
                .iter()
                .filter_map(|t| match t {
                    Trigger::Schedule(s) => Some(s.clone()),
                    _ => None,
                })
                .collect();
            if schedules.is_empty() {
                continue;
            }
            let index = planner.jobs.len();
            planner.jobs.push(PlannedJob {
                id: job.id.clone(),
                catch_up: job.catch_up,
                missed: None,
            });
            planner
                .triggers
                .extend(schedules.into_iter().map(|schedule| PlannedTrigger {
                    job: index,
                    schedule,
                }));
        }
        planner.plan_all(now);
        planner
    }

    /// What was missed while Launch Deck wasn't running: a job with a time
    /// after `since[its id]` and not after `now` runs once, or lets it go if
    /// its `catch_up` is `skip` (docs/specs/history.md §6.2). A job that
    /// isn't in `since` missed nothing. `until`: when Launch Deck started;
    /// the catch-up runs are spread out from `now`, which is later when the
    /// startup sequence ran first (DESIGN §12.1).
    pub fn catch_up_since(
        &mut self,
        since: &HashMap<String, Timestamp>,
        until: Timestamp,
        now: Timestamp,
    ) -> Vec<Event> {
        let mut events = Vec::new();
        for index in 0..self.jobs.len() {
            let Some(from) = since.get(&self.jobs[index].id).copied() else {
                continue;
            };
            let slot = self
                .triggers
                .iter()
                .filter(|t| t.job == index)
                .filter_map(|t| t.schedule.next_after(from, &self.tz))
                .filter(|slot| *slot <= until)
                .min();
            let Some(slot) = slot else { continue };
            if self.jobs[index].catch_up == CatchUp::Skip {
                events.push(Event::MissedSkipped {
                    job_id: self.jobs[index].id.clone(),
                    slot,
                });
            } else if self.jobs[index].missed.is_none() {
                self.jobs[index].missed = Some(slot);
            }
        }
        self.stagger_catch_ups(now);
        events
    }

    /// The earliest time anything is due, if anything is planned.
    pub fn next_due(&self) -> Option<Timestamp> {
        self.heap.peek().map(|Reverse((due, _))| *due)
    }

    /// Every job's next due time, for the log.
    pub fn planned(&self) -> Vec<Event> {
        self.jobs
            .iter()
            .enumerate()
            .map(|(index, job)| Event::Planned {
                job_id: job.id.clone(),
                next: self.next_slot_of(index),
            })
            .collect()
    }

    /// The time zone the plan was made in.
    pub fn time_zone(&self) -> &TimeZone {
        &self.tz
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    /// Fires what is due at `now` and plans each fired trigger's next time
    /// from `now`. Nothing due: nothing happens.
    pub fn wake(&mut self, now: Timestamp) -> Vec<Event> {
        let mut events = Vec::new();
        loop {
            let mut missed = false;
            while let Some((due, entry)) = self.pop_due(now) {
                match entry {
                    Entry::CatchUp(job) => {
                        self.last_catch_up = Some(due);
                        let slot = self.jobs[job].missed.take().unwrap_or(due);
                        events.push(if self.paused {
                            self.dropped(job, slot)
                        } else {
                            Event::Fired(Fired {
                                job_id: self.jobs[job].id.clone(),
                                slot,
                                catch_up: true,
                                late: now.duration_since(slot),
                                next: None,
                            })
                        });
                    }
                    Entry::Slot(trigger) => {
                        let job = self.triggers[trigger].job;
                        let next = self.plan(trigger, now);
                        let late = now.duration_since(due);
                        if self.paused {
                            events.push(self.dropped(job, due));
                        } else if late <= LATE_GRACE {
                            events.push(Event::Fired(Fired {
                                job_id: self.jobs[job].id.clone(),
                                slot: due,
                                catch_up: false,
                                late,
                                next,
                            }));
                        } else if self.jobs[job].catch_up == CatchUp::Skip {
                            events.push(Event::MissedSkipped {
                                job_id: self.jobs[job].id.clone(),
                                slot: due,
                            });
                        } else if self.jobs[job].missed.is_none() {
                            // One run per job, however many times it missed.
                            self.jobs[job].missed = Some(due);
                            missed = true;
                        }
                    }
                }
            }
            if !missed {
                return events;
            }
            self.stagger_catch_ups(now);
        }
    }

    /// The clock may have moved: catches up on what it moved over, then
    /// plans everything again from `now` in `tz`.
    pub fn clock_moved(&mut self, now: Timestamp, tz: TimeZone, why: ClockMove) -> Vec<Event> {
        let mut events = self.wake(now);
        self.tz = tz;
        self.plan_all(now);
        events.push(Event::Rebuilt(why));
        events.extend(self.planned());
        events
    }

    fn pop_due(&mut self, now: Timestamp) -> Option<(Timestamp, Entry)> {
        let Reverse((due, _)) = self.heap.peek()?;
        if *due > now {
            return None;
        }
        self.heap.pop().map(|Reverse(entry)| entry)
    }

    fn dropped(&self, job: usize, slot: Timestamp) -> Event {
        Event::DroppedWhilePaused {
            job_id: self.jobs[job].id.clone(),
            slot,
        }
    }

    /// Plans a trigger's next time after `now`.
    fn plan(&mut self, trigger: usize, now: Timestamp) -> Option<Timestamp> {
        let next = self.triggers[trigger].schedule.next_after(now, &self.tz)?;
        if next <= now {
            // Never: a time that isn't later would fire again at once, for
            // ever. Better one trigger unplanned until the next rebuild.
            return None;
        }
        self.heap.push(Reverse((next, Entry::Slot(trigger))));
        Some(next)
    }

    /// Drops the plan and makes it again from `now`. Catch-up runs that are
    /// still waiting keep their place, timed from `now`.
    fn plan_all(&mut self, now: Timestamp) {
        self.heap.clear();
        for trigger in 0..self.triggers.len() {
            self.plan(trigger, now);
        }
        self.stagger_catch_ups(now);
    }

    /// Queues every waiting catch-up run [`CATCH_UP_GAP`] apart, in
    /// `jobs.toml` order: the first at `now`, or a gap after the latest one
    /// that already came due.
    fn stagger_catch_ups(&mut self, now: Timestamp) {
        self.heap
            .retain(|Reverse((_, entry))| !matches!(entry, Entry::CatchUp(_)));
        let mut at = self
            .last_catch_up
            .filter(|last| *last <= now)
            .and_then(|last| last.checked_add(CATCH_UP_GAP).ok())
            .map_or(now, |after_gap| after_gap.max(now));
        for (index, job) in self.jobs.iter().enumerate() {
            if job.missed.is_some() {
                self.heap.push(Reverse((at, Entry::CatchUp(index))));
                at = at.checked_add(CATCH_UP_GAP).unwrap_or(at);
            }
        }
    }

    fn next_slot_of(&self, job: usize) -> Option<Timestamp> {
        self.heap
            .iter()
            .filter_map(|Reverse((due, entry))| match entry {
                Entry::Slot(t) if self.triggers[*t].job == job => Some(*due),
                _ => None,
            })
            .min()
    }
}

/// Ends the process if the thread that holds it is unwinding from a panic.
/// For threads the agent can't do without.
pub struct ExitOnPanic;

impl Drop for ExitOnPanic {
    fn drop(&mut self) {
        if std::thread::panicking() {
            std::process::exit(101);
        }
    }
}

/// Passes the plan's events on, and hands what fired to the runs: all of one
/// wake together, so a job waits for a dependency due at the same moment.
fn pass(on_event: &mut impl FnMut(Event), events: Vec<Event>, runs: &mut Runs, now: Timestamp) {
    let fired: Vec<String> = events
        .iter()
        .filter_map(|e| match e {
            Event::Fired(f) => Some(f.job_id.clone()),
            _ => None,
        })
        .collect();
    events.into_iter().for_each(&mut *on_event);
    // Once per job: two of its schedules, or a catch-up run and a due time,
    // can fire in one wake.
    let mut ids: Vec<&str> = Vec::with_capacity(fired.len());
    for id in &fired {
        if !ids.contains(&id.as_str()) {
            ids.push(id);
        }
    }
    let started = runs.trigger_all(&ids, TriggerKind::Schedule, now);
    started.into_iter().map(Event::Run).for_each(on_event);
}

/// The startup sequence a scheduler begins with (docs/specs/startup.md).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Startup {
    /// The jobs to trigger as `at_startup`, in `jobs.toml` order.
    pub run: Vec<String>,
    /// The jobs an interrupted sequence finished.
    pub done: Vec<String>,
}

/// Hands events on, and keeps count of the startup jobs still to end.
struct Out<F> {
    on_event: F,
    startup_left: Vec<String>,
    /// While the catch-up runs are held back: the jobs a schedule fired.
    fired_meanwhile: Option<Vec<String>>,
}

impl<F: FnMut(Event)> Out<F> {
    fn emit(&mut self, event: Event) {
        // How a startup job's turn ends for good: its last attempt, a
        // block, or a trigger that started nothing.
        let ended = match &event {
            Event::Run(RunEvent::Ended {
                request,
                retry_at: None,
                ..
            }) if request.trigger == TriggerKind::AtStartup => Some(&request.job_id),
            Event::Run(
                RunEvent::Blocked {
                    job_id, trigger, ..
                }
                | RunEvent::NotStarted {
                    job_id, trigger, ..
                }
                | RunEvent::PendingDropped {
                    job_id, trigger, ..
                },
            ) if *trigger == TriggerKind::AtStartup => Some(job_id),
            _ => None,
        };
        if let Some(job_id) = ended {
            self.startup_left.retain(|id| id != job_id);
        }
        if let (Event::Fired(fired), Some(meanwhile)) = (&event, &mut self.fired_meanwhile) {
            meanwhile.push(fired.job_id.clone());
        }
        (self.on_event)(event);
    }
}

/// A message to the scheduler thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    Stop,
    /// Tray **Pause All**.
    Paused(bool),
    ClockMoved(ClockMove),
    /// A trigger the scheduler doesn't time itself: a manual run.
    Trigger {
        job_id: String,
        kind: TriggerKind,
    },
    /// A runner finished the attempt [`RunEvent::Start`] handed out.
    RunEnded {
        run: u64,
        outcome: RunOutcome,
    },
}

/// Sends messages to the scheduler thread from any thread.
#[derive(Clone)]
pub struct Sender(Arc<Shared>);

impl Sender {
    pub fn send(&self, message: Message) {
        self.0
            .inbox
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(message);
        self.0.wake.notify_one();
    }
}

struct Shared {
    inbox: Mutex<Vec<Message>>,
    wake: Condvar,
}

/// The scheduler thread. Dropping it stops the thread.
pub struct Scheduler {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Scheduler {
    /// Starts the `scheduler` thread. `on_event` runs on that thread, so it
    /// must only hand events on (a channel, a log line), never do the work.
    pub fn start(
        jobs: &Jobs,
        clock: Arc<dyn Clock>,
        delays: RetryDelays,
        on_event: impl FnMut(Event) + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::start_since(jobs, clock, delays, &HashMap::new(), on_event)
    }

    /// As [`Scheduler::start`], catching up on the times each job missed
    /// since `since[its id]`, from the run history.
    pub fn start_since(
        jobs: &Jobs,
        clock: Arc<dyn Clock>,
        delays: RetryDelays,
        since: &HashMap<String, Timestamp>,
        on_event: impl FnMut(Event) + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::start_with_startup(jobs, clock, delays, since, Startup::default(), on_event)
    }

    /// As [`Scheduler::start_since`], running the startup sequence first:
    /// the `startup` jobs are triggered together, so they run in dependency
    /// order, and the catch-up runs wait until each has ended for good.
    /// `done` jobs count as succeeded (a resumed sequence).
    pub fn start_with_startup(
        jobs: &Jobs,
        clock: Arc<dyn Clock>,
        delays: RetryDelays,
        since: &HashMap<String, Timestamp>,
        startup: Startup,
        on_event: impl FnMut(Event) + Send + 'static,
    ) -> std::io::Result<Self> {
        let shared = Arc::new(Shared {
            inbox: Mutex::new(Vec::new()),
            wake: Condvar::new(),
        });
        let started = clock.now();
        let mut planner = Planner::new(jobs, started, clock.time_zone());
        let mut runs = Runs::new(jobs, delays);
        runs.satisfied(&startup.done);
        let since = since.clone();
        let mut out = Out {
            on_event,
            startup_left: startup.run,
            fired_meanwhile: None,
        };
        let thread_shared = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("scheduler".into())
            .spawn(move || {
                // A scheduler that died quietly would leave an agent that
                // looks alive and never runs anything again. The panic hook
                // has written its report by now; end the process, so the
                // supervisor restarts it (docs/specs/scheduler.md §8).
                let _exit_if_panicking = ExitOnPanic;
                planner.planned().into_iter().for_each(|e| out.emit(e));
                // The startup sequence first; without one, the catch-up runs
                // begin at once.
                let mut catch_up_held = true;
                let sequence = !out.startup_left.is_empty();
                if sequence {
                    out.fired_meanwhile = Some(Vec::new());
                    let ids: Vec<String> = out.startup_left.clone();
                    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
                    let events = runs.trigger_all(&ids, TriggerKind::AtStartup, started);
                    events.into_iter().map(Event::Run).for_each(|e| out.emit(e));
                }
                loop {
                    // The clock is read again on every wake, whatever woke us.
                    let now = clock.now();
                    if catch_up_held && out.startup_left.is_empty() {
                        catch_up_held = false;
                        if sequence {
                            out.emit(Event::StartupOver);
                        }
                        // A job that ran on time during the sequence has had
                        // its one run for what it missed.
                        let mut since = since.clone();
                        for job in out.fired_meanwhile.take().unwrap_or_default() {
                            since.remove(&job);
                        }
                        let let_go = planner.catch_up_since(&since, started, now);
                        let_go.into_iter().for_each(|e| out.emit(e));
                    }
                    // And the zone: a change Windows never announced is
                    // found at the next wake, the hourly one at the latest.
                    let tz = clock.time_zone();
                    if tz != *planner.time_zone() {
                        let events = planner.clock_moved(now, tz, ClockMove::Changed);
                        runs.clock_moved(now);
                        pass(&mut |e| out.emit(e), events, &mut runs, now);
                    }
                    pass(&mut |e| out.emit(e), planner.wake(now), &mut runs, now);
                    let retries = runs.wake(now);
                    retries
                        .into_iter()
                        .map(Event::Run)
                        .for_each(|e| out.emit(e));
                    if catch_up_held && out.startup_left.is_empty() {
                        // The last startup job ended in this pass.
                        continue;
                    }
                    let next = match (planner.next_due(), runs.next_due()) {
                        (Some(a), Some(b)) => Some(a.min(b)),
                        (a, b) => a.or(b),
                    };
                    let sleep = next.map(|due| {
                        Duration::try_from(due.duration_since(now))
                            .unwrap_or(Duration::ZERO)
                            .min(LONGEST_SLEEP)
                    });
                    for message in thread_shared.wait(sleep) {
                        let run_events = match message {
                            Message::Stop => return,
                            Message::Paused(paused) => {
                                planner.set_paused(paused);
                                runs.set_paused(paused, clock.now())
                            }
                            Message::ClockMoved(why) => {
                                let now = clock.now();
                                let events = planner.clock_moved(now, clock.time_zone(), why);
                                runs.clock_moved(now);
                                pass(&mut |e| out.emit(e), events, &mut runs, now);
                                Vec::new()
                            }
                            Message::Trigger { job_id, kind } => {
                                runs.trigger(&job_id, kind, clock.now())
                            }
                            Message::RunEnded { run, outcome } => {
                                runs.ended(run, outcome, clock.now())
                            }
                        };
                        run_events
                            .into_iter()
                            .map(Event::Run)
                            .for_each(|e| out.emit(e));
                    }
                }
            })?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    pub fn send(&self, message: Message) {
        self.sender().send(message);
    }

    /// A handle for other threads, such as the runners.
    pub fn sender(&self) -> Sender {
        Sender(Arc::clone(&self.shared))
    }
}

impl Drop for Scheduler {
    fn drop(&mut self) {
        self.send(Message::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Shared {
    /// Sleeps until a message arrives or `sleep` passes, and takes the
    /// messages. `None` sleeps until a message: with nothing planned there is
    /// nothing to wake for.
    fn wait(&self, sleep: Option<Duration>) -> Vec<Message> {
        let inbox = self.inbox.lock().unwrap_or_else(|e| e.into_inner());
        // A wake with nothing in the inbox, which a condition variable may
        // give on its own, goes back to waiting: only a message or the time
        // ends the wait (BUG-0001).
        let empty = |inbox: &mut Vec<Message>| inbox.is_empty();
        let mut inbox = match sleep {
            Some(sleep) => {
                self.wake
                    .wait_timeout_while(inbox, sleep, empty)
                    .unwrap_or_else(|e| e.into_inner())
                    .0
            }
            None => self
                .wake
                .wait_while(inbox, empty)
                .unwrap_or_else(|e| e.into_inner()),
        };
        std::mem::take(&mut *inbox)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs;
    use crate::runs::RunEvent;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;

    fn ts(text: &str) -> Timestamp {
        text.parse().expect("a timestamp")
    }

    fn load(body: &str) -> Jobs {
        let dir = tempfile::tempdir().expect("temp folder");
        std::fs::write(dir.path().join(jobs::FILE_NAME), body).expect("written");
        jobs::load(dir.path()).expect("the jobs load")
    }

    fn job(id: &str, extra: &str, triggers: &str) -> String {
        format!(
            "[[job]]\nid = \"{id}\"\nname = \"{id}\"\nkind = \"macro.script\"\nruntime = \"cmd\"\ncommand = \"echo\"\n{extra}\ntriggers = [{triggers}]\n\n"
        )
    }

    fn fired(events: &[Event]) -> Vec<(&str, String, bool)> {
        events
            .iter()
            .filter_map(|e| match e {
                Event::Fired(f) => Some((f.job_id.as_str(), f.slot.to_string(), f.catch_up)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn nothing_fires_before_its_time_and_each_time_fires_once() {
        let jobs = load(&job("a", "", "{ schedule = \"daily at 09:00, 18:00\" }"));
        let mut p = Planner::new(&jobs, ts("2026-06-01T08:00:00Z"), TimeZone::UTC);
        assert_eq!(p.next_due(), Some(ts("2026-06-01T09:00:00Z")));
        assert_eq!(p.wake(ts("2026-06-01T08:59:59Z")), []);

        let events = p.wake(ts("2026-06-01T09:00:00.2Z"));
        assert_eq!(
            events,
            [Event::Fired(Fired {
                job_id: "a".into(),
                slot: ts("2026-06-01T09:00:00Z"),
                catch_up: false,
                late: SignedDuration::from_millis(200),
                next: Some(ts("2026-06-01T18:00:00Z")),
            })]
        );
        assert_eq!(p.wake(ts("2026-06-01T09:00:01Z")), []);
        assert_eq!(p.next_due(), Some(ts("2026-06-01T18:00:00Z")));
    }

    #[test]
    fn disabled_jobs_and_other_triggers_are_not_planned() {
        let jobs = load(&format!(
            "{}{}",
            job("off", "enabled = false", "{ schedule = \"every 1m\" }"),
            job("startup", "", "{ at_startup = true }")
        ));
        let p = Planner::new(&jobs, ts("2026-06-01T08:00:00Z"), TimeZone::UTC);
        assert_eq!(p.next_due(), None);
        assert_eq!(p.planned(), []);
    }

    #[test]
    fn jobs_due_together_fire_in_file_order() {
        let jobs = load(&format!(
            "{}{}",
            job("first", "", "{ schedule = \"daily at 09:00\" }"),
            job("second", "", "{ schedule = \"cron 0 9 * * *\" }")
        ));
        let mut p = Planner::new(&jobs, ts("2026-06-01T08:00:00Z"), TimeZone::UTC);
        let events = p.wake(ts("2026-06-01T09:00:00Z"));
        assert_eq!(
            fired(&events),
            [
                ("first", "2026-06-01T09:00:00Z".to_string(), false),
                ("second", "2026-06-01T09:00:00Z".to_string(), false)
            ]
        );
    }

    #[test]
    fn a_little_late_is_fired_late_not_caught_up() {
        let jobs = load(&job(
            "a",
            "catch_up = \"skip\"",
            "{ schedule = \"every 1m\" }",
        ));
        let mut p = Planner::new(&jobs, ts("2026-06-01T08:00:00Z"), TimeZone::UTC);
        let events = p.wake(ts("2026-06-01T08:01:45Z"));
        assert_eq!(
            fired(&events),
            [("a", "2026-06-01T08:01:00Z".to_string(), false)]
        );
        // The next time is planned from the clock as read, so 08:02 is next.
        assert_eq!(p.next_due(), Some(ts("2026-06-01T08:02:00Z")));
    }

    #[test]
    fn missed_times_run_once_per_job_ten_seconds_apart() {
        let jobs = load(&format!(
            "{}{}{}{}",
            job("hourly", "", "{ schedule = \"every 1h\" }"),
            job(
                "skipper",
                "catch_up = \"skip\"",
                "{ schedule = \"every 1h\" }"
            ),
            job(
                "twice",
                "",
                "{ schedule = \"daily at 10:00\" }, { schedule = \"daily at 11:00\" }"
            ),
            job("later", "", "{ schedule = \"daily at 23:00\" }"),
        ));
        let mut p = Planner::new(&jobs, ts("2026-06-01T08:30:00Z"), TimeZone::UTC);
        // The PC slept from 08:30 to 12:20: four hourly times, both of
        // "twice"'s, none of "later"'s.
        let woke = ts("2026-06-01T12:20:00Z");
        let events = p.clock_moved(woke, TimeZone::UTC, ClockMove::Resumed);
        assert_eq!(
            fired(&events),
            [("hourly", "2026-06-01T09:00:00Z".to_string(), true)]
        );
        assert!(events.contains(&Event::MissedSkipped {
            job_id: "skipper".into(),
            slot: ts("2026-06-01T09:00:00Z")
        }));
        assert!(events.contains(&Event::Rebuilt(ClockMove::Resumed)));
        assert!(events.contains(&Event::Planned {
            job_id: "hourly".into(),
            next: Some(ts("2026-06-01T13:00:00Z"))
        }));

        // "twice" follows 10 s later, once for its two missed times.
        assert_eq!(p.next_due(), Some(ts("2026-06-01T12:20:10Z")));
        assert_eq!(p.wake(ts("2026-06-01T12:20:09Z")), []);
        let events = p.wake(ts("2026-06-01T12:20:10Z"));
        assert_eq!(
            fired(&events),
            [("twice", "2026-06-01T10:00:00Z".to_string(), true)]
        );
        // Then only the ordinary plan is left.
        assert_eq!(p.next_due(), Some(ts("2026-06-01T13:00:00Z")));
        let events = p.wake(ts("2026-06-01T13:00:00Z"));
        assert_eq!(
            fired(&events),
            [
                ("hourly", "2026-06-01T13:00:00Z".to_string(), false),
                ("skipper", "2026-06-01T13:00:00Z".to_string(), false)
            ]
        );
    }

    #[test]
    fn a_missed_time_found_without_a_resume_notice_is_still_caught_up() {
        // The hourly wake, or the timer itself, can find it first.
        let jobs = load(&job("a", "", "{ schedule = \"daily at 09:00\" }"));
        let mut p = Planner::new(&jobs, ts("2026-06-01T08:00:00Z"), TimeZone::UTC);
        let events = p.wake(ts("2026-06-03T07:00:00Z"));
        assert_eq!(
            fired(&events),
            [("a", "2026-06-01T09:00:00Z".to_string(), true)]
        );
        assert_eq!(p.next_due(), Some(ts("2026-06-03T09:00:00Z")));
    }

    #[test]
    fn a_waiting_catch_up_survives_a_second_clock_notice() {
        let jobs = load(&format!(
            "{}{}",
            job("a", "", "{ schedule = \"every 1h\" }"),
            job("b", "", "{ schedule = \"every 1h\" }")
        ));
        let mut p = Planner::new(&jobs, ts("2026-06-01T08:30:00Z"), TimeZone::UTC);
        let events = p.clock_moved(
            ts("2026-06-01T12:20:00Z"),
            TimeZone::UTC,
            ClockMove::Resumed,
        );
        assert_eq!(fired(&events).len(), 1);
        // Windows often sends a clock change right after a resume.
        let events = p.clock_moved(
            ts("2026-06-01T12:20:01Z"),
            TimeZone::UTC,
            ClockMove::Changed,
        );
        assert_eq!(fired(&events), []);
        assert_eq!(p.next_due(), Some(ts("2026-06-01T12:20:10Z")));
        let events = p.wake(ts("2026-06-01T12:20:10Z"));
        assert_eq!(
            fired(&events),
            [("b", "2026-06-01T09:00:00Z".to_string(), true)]
        );
        assert_eq!(p.next_due(), Some(ts("2026-06-01T13:00:00Z")));
    }

    #[test]
    fn a_clock_set_back_or_a_new_time_zone_plans_again() {
        let jobs = load(&job("a", "", "{ schedule = \"daily at 09:00\" }"));
        let mut p = Planner::new(&jobs, ts("2026-06-01T08:00:00Z"), TimeZone::UTC);
        // Back a day: nothing fires, and the plan follows the clock.
        let events = p.clock_moved(
            ts("2026-05-31T08:00:00Z"),
            TimeZone::UTC,
            ClockMove::Changed,
        );
        assert_eq!(fired(&events), []);
        assert_eq!(p.next_due(), Some(ts("2026-05-31T09:00:00Z")));
        // To New York: 09:00 there is 13:00 UTC in summer.
        let ny = TimeZone::get("America/New_York").expect("New York");
        p.clock_moved(ts("2026-05-31T08:00:00Z"), ny, ClockMove::Changed);
        assert_eq!(p.next_due(), Some(ts("2026-05-31T13:00:00Z")));
    }

    #[test]
    fn paused_times_are_dropped_not_queued() {
        let jobs = load(&job("a", "", "{ schedule = \"every 1h\" }"));
        let mut p = Planner::new(&jobs, ts("2026-06-01T08:30:00Z"), TimeZone::UTC);
        p.set_paused(true);
        assert_eq!(
            p.wake(ts("2026-06-01T09:00:00Z")),
            [Event::DroppedWhilePaused {
                job_id: "a".into(),
                slot: ts("2026-06-01T09:00:00Z")
            }]
        );
        p.set_paused(false);
        assert_eq!(p.wake(ts("2026-06-01T09:30:00Z")), []);
        assert_eq!(p.next_due(), Some(ts("2026-06-01T10:00:00Z")));
    }

    /// A clock the test sets, which counts how often it is read.
    struct TestClock {
        now: Mutex<Timestamp>,
        reads: AtomicUsize,
    }

    impl TestClock {
        /// Waits for the clock to have been read `reads` times (at start,
        /// and on the thread's first wake), then checks that a sleeping
        /// thread reads it no more.
        fn settles_at(&self, reads: usize) {
            let start = std::time::Instant::now();
            while self.reads.load(Ordering::SeqCst) < reads {
                assert!(start.elapsed() < Duration::from_secs(10), "never woke");
                std::thread::sleep(Duration::from_millis(5));
            }
            std::thread::sleep(Duration::from_millis(300));
            assert_eq!(self.reads.load(Ordering::SeqCst), reads, "it kept waking");
        }
    }

    impl Clock for TestClock {
        fn now(&self) -> Timestamp {
            self.reads.fetch_add(1, Ordering::SeqCst);
            *self.now.lock().expect("clock")
        }

        fn time_zone(&self) -> TimeZone {
            TimeZone::UTC
        }
    }

    #[test]
    fn the_thread_sleeps_until_told_and_reads_the_clock_on_each_wake() {
        let jobs = load(&job("a", "", "{ schedule = \"daily at 09:00\" }"));
        let clock = Arc::new(TestClock {
            now: Mutex::new(ts("2026-06-01T08:00:00Z")),
            reads: AtomicUsize::new(0),
        });
        let (events, received) = mpsc::channel();
        let scheduler = Scheduler::start(&jobs, clock.clone(), RetryDelays::default(), move |e| {
            let _ = events.send(e);
        })
        .expect("the thread starts");

        let wait = Duration::from_secs(10);
        assert_eq!(
            received.recv_timeout(wait),
            Ok(Event::Planned {
                job_id: "a".into(),
                next: Some(ts("2026-06-01T09:00:00Z"))
            })
        );
        // An hour until the next time: the thread sleeps and reads nothing.
        clock.settles_at(2);
        assert!(received.try_recv().is_err());

        // The PC "slept" past 09:00 by two seconds and says so.
        *clock.now.lock().expect("clock") = ts("2026-06-01T09:00:02Z");
        scheduler.send(Message::ClockMoved(ClockMove::Resumed));
        match received.recv_timeout(wait) {
            Ok(Event::Fired(f)) => {
                assert_eq!(f.slot, ts("2026-06-01T09:00:00Z"));
                assert!(!f.catch_up);
            }
            other => panic!("expected the 09:00 run, got {other:?}"),
        }
        assert_eq!(
            received.recv_timeout(wait),
            Ok(Event::Rebuilt(ClockMove::Resumed))
        );

        drop(scheduler); // stops and joins the thread
        assert!(received.iter().all(|e| !matches!(e, Event::Fired(_))));
    }

    #[test]
    fn a_wake_with_nothing_in_the_inbox_keeps_waiting() {
        // A condition variable may wake with no notify at all; a notify with
        // an empty inbox looks the same to the waiter (BUG-0001).
        let shared = Arc::new(Shared {
            inbox: Mutex::new(Vec::new()),
            wake: Condvar::new(),
        });
        let poke = Arc::clone(&shared);
        let poker = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            poke.wake.notify_all();
        });
        let start = std::time::Instant::now();
        assert!(shared.wait(Some(Duration::from_millis(400))).is_empty());
        assert!(
            start.elapsed() >= Duration::from_millis(400),
            "it returned after {:?}, before its time",
            start.elapsed()
        );
        poker.join().expect("joins");

        // With nothing due, it waits for a message, through an empty wake.
        let poke = Arc::clone(&shared);
        let poker = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            poke.wake.notify_all();
            std::thread::sleep(Duration::from_millis(100));
            poke.inbox
                .lock()
                .expect("inbox")
                .push(Message::Paused(true));
            poke.wake.notify_all();
        });
        let got = shared.wait(None);
        assert!(
            matches!(got.as_slice(), [Message::Paused(true)]),
            "{} messages",
            got.len()
        );
        poker.join().expect("joins");
    }

    #[test]
    fn with_nothing_planned_the_thread_waits_for_messages_only() {
        let clock = Arc::new(TestClock {
            now: Mutex::new(ts("2026-06-01T08:00:00Z")),
            reads: AtomicUsize::new(0),
        });
        let scheduler = Scheduler::start(
            &Jobs::default(),
            clock.clone(),
            RetryDelays::default(),
            |_| {},
        )
        .expect("the thread starts");
        clock.settles_at(2);
        scheduler.send(Message::Paused(true));
        drop(scheduler);
    }

    #[test]
    fn the_thread_starts_runs_and_times_their_retries() {
        let jobs = load(&job("a", "", "{ schedule = \"daily at 09:00\" }"));
        let clock = Arc::new(TestClock {
            now: Mutex::new(ts("2026-06-01T08:00:00Z")),
            reads: AtomicUsize::new(0),
        });
        let (events, received) = mpsc::channel();
        let scheduler = Scheduler::start(&jobs, clock.clone(), RetryDelays::default(), move |e| {
            if let Event::Run(run) = e {
                let _ = events.send(run);
            }
        })
        .expect("the thread starts");
        let wait = Duration::from_secs(10);
        let started = |received: &mpsc::Receiver<RunEvent>| match received.recv_timeout(wait) {
            Ok(RunEvent::Start(request)) => request,
            other => panic!("expected a start, got {other:?}"),
        };
        let failed = || RunOutcome::Failure {
            retryable: true,
            error: "exit code 1".into(),
        };

        // A manual run: one attempt, and its failure ends it.
        let sender = scheduler.sender();
        sender.send(Message::Trigger {
            job_id: "a".into(),
            kind: TriggerKind::Manual,
        });
        let manual = started(&received);
        assert_eq!((manual.trigger, manual.attempt), (TriggerKind::Manual, 1));
        sender.send(Message::RunEnded {
            run: manual.run,
            outcome: failed(),
        });
        assert!(matches!(
            received.recv_timeout(wait),
            Ok(RunEvent::Ended { retry_at: None, .. })
        ));

        // The 09:00 run fails: a retry is planned 60 s on, and the thread
        // sleeps until then instead of until tomorrow.
        *clock.now.lock().expect("clock") = ts("2026-06-01T09:00:00Z");
        scheduler.send(Message::ClockMoved(ClockMove::Resumed));
        let first = started(&received);
        assert_eq!((first.trigger, first.attempt), (TriggerKind::Schedule, 1));
        scheduler.send(Message::RunEnded {
            run: first.run,
            outcome: failed(),
        });
        match received.recv_timeout(wait) {
            Ok(RunEvent::Ended { retry_at, .. }) => {
                assert_eq!(retry_at, Some(ts("2026-06-01T09:01:00Z")));
            }
            other => panic!("expected the failed attempt, got {other:?}"),
        }
        assert!(received.recv_timeout(Duration::from_millis(200)).is_err());
        *clock.now.lock().expect("clock") = ts("2026-06-01T09:01:00Z");
        scheduler.send(Message::ClockMoved(ClockMove::Resumed));
        assert_eq!(started(&received).attempt, 2);
    }

    #[test]
    fn times_missed_while_launch_deck_was_off_run_once_at_start() {
        let jobs = load(&format!(
            "{}{}{}{}{}",
            job("daily", "", "{ schedule = \"daily at 09:00\" }"),
            job(
                "skipper",
                "catch_up = \"skip\"",
                "{ schedule = \"daily at 09:00\" }"
            ),
            job("ran", "", "{ schedule = \"daily at 09:00\" }"),
            job("new", "", "{ schedule = \"daily at 09:00\" }"),
            job("ahead", "", "{ schedule = \"daily at 09:00\" }"),
        ));
        // Off from Monday evening to Thursday noon.
        let now = ts("2026-06-04T12:00:00Z");
        let mut p = Planner::new(&jobs, now, TimeZone::UTC);
        let since = HashMap::from([
            ("daily".to_string(), ts("2026-06-01T09:00:01Z")),
            ("skipper".to_string(), ts("2026-06-01T09:00:01Z")),
            // It ran today already.
            ("ran".to_string(), ts("2026-06-04T09:00:00Z")),
            // First seen now.
            ("new".to_string(), now),
            // The clock went back: nothing lies in between.
            ("ahead".to_string(), ts("2026-06-05T00:00:00Z")),
        ]);
        let events = p.catch_up_since(&since, now, now);
        assert_eq!(
            events,
            [Event::MissedSkipped {
                job_id: "skipper".into(),
                slot: ts("2026-06-02T09:00:00Z")
            }]
        );
        // Once, for the first of the three days it missed.
        assert_eq!(
            fired(&p.wake(now)),
            [("daily", "2026-06-02T09:00:00Z".to_string(), true)]
        );
        // Nothing else is owed; the next is tomorrow's.
        assert_eq!(p.next_due(), Some(ts("2026-06-05T09:00:00Z")));
    }

    #[test]
    fn the_startup_sequence_runs_first_and_the_catch_up_runs_wait_for_it() {
        // The dependent job is listed first; "late" missed its 07:00.
        let jobs = load(&format!(
            "{}{}{}",
            job(
                "second",
                "depends_on = [\"first\"]",
                "{ at_startup = true }"
            ),
            job("first", "", "{ at_startup = true }"),
            job("late", "", "{ schedule = \"daily at 07:00\" }")
        ));
        let clock = Arc::new(TestClock {
            now: Mutex::new(ts("2026-06-01T08:00:00Z")),
            reads: AtomicUsize::new(0),
        });
        let (events, received) = mpsc::channel();
        let since = HashMap::from([("late".to_string(), ts("2026-05-31T08:00:00Z"))]);
        let scheduler = Scheduler::start_with_startup(
            &jobs,
            clock.clone(),
            RetryDelays::default(),
            &since,
            Startup {
                run: vec!["second".into(), "first".into()],
                done: Vec::new(),
            },
            move |e| {
                if !matches!(e, Event::Planned { .. }) {
                    let _ = events.send(e);
                }
            },
        )
        .expect("the thread starts");
        let wait = Duration::from_secs(10);
        let next = || received.recv_timeout(wait).expect("an event");

        // "first" starts; "second" waits for it, whatever the file order.
        let mut first = None;
        let mut waiting = false;
        for _ in 0..2 {
            match next() {
                Event::Run(RunEvent::Start(r)) => first = Some(r),
                Event::Run(RunEvent::Waiting { job_id, on }) => {
                    assert_eq!((job_id.as_str(), on.as_str()), ("second", "first"));
                    waiting = true;
                }
                other => panic!("unexpected {other:?}"),
            }
        }
        let first = first.expect("first started");
        assert!(waiting);
        assert_eq!(
            (first.job_id.as_str(), first.trigger),
            ("first", TriggerKind::AtStartup)
        );
        // Nothing else while it runs: the catch-up run is held back.
        std::thread::sleep(Duration::from_millis(200));
        assert!(received.try_recv().is_err());

        let ok = || RunOutcome::Success {
            summary: String::new(),
        };
        scheduler.send(Message::RunEnded {
            run: first.run,
            outcome: ok(),
        });
        assert!(matches!(next(), Event::Run(RunEvent::Ended { .. })));
        let Event::Run(RunEvent::Start(second)) = next() else {
            panic!("second starts once first succeeded");
        };
        assert_eq!(second.job_id, "second");
        std::thread::sleep(Duration::from_millis(200));
        assert!(received.try_recv().is_err());
        scheduler.send(Message::RunEnded {
            run: second.run,
            outcome: ok(),
        });
        assert!(matches!(next(), Event::Run(RunEvent::Ended { .. })));

        // Only now: the sequence is over, and the missed 07:00 runs once.
        assert_eq!(next(), Event::StartupOver);
        match next() {
            Event::Fired(f) => {
                assert_eq!(f.job_id, "late");
                assert!(f.catch_up);
                assert_eq!(f.slot, ts("2026-06-01T07:00:00Z"));
            }
            other => panic!("expected the catch-up run, got {other:?}"),
        }
        drop(scheduler);
    }

    #[test]
    fn a_resumed_sequence_skips_what_was_done_and_lets_it_satisfy_a_dependency() {
        let jobs = load(&format!(
            "{}{}",
            job("first", "", "{ at_startup = true }"),
            job(
                "second",
                "depends_on = [\"first\"]",
                "{ at_startup = true }"
            ),
        ));
        let clock = Arc::new(TestClock {
            now: Mutex::new(ts("2026-06-01T08:00:00Z")),
            reads: AtomicUsize::new(0),
        });
        let (events, received) = mpsc::channel();
        let scheduler = Scheduler::start_with_startup(
            &jobs,
            clock,
            RetryDelays::default(),
            &HashMap::new(),
            Startup {
                run: vec!["second".into()],
                done: vec!["first".into()],
            },
            move |e| {
                if let Event::Run(run) = e {
                    let _ = events.send(run);
                }
            },
        )
        .expect("the thread starts");
        // "first" is not run again, and "second" isn't blocked by it.
        match received.recv_timeout(Duration::from_secs(10)) {
            Ok(RunEvent::Start(r)) => assert_eq!(r.job_id, "second"),
            other => panic!("expected second to start, got {other:?}"),
        }
        assert!(received.try_recv().is_err());
        drop(scheduler);
    }

    #[test]
    fn a_startup_job_that_fails_for_good_or_is_blocked_ends_the_sequence_too() {
        let jobs = load(&format!(
            "{}{}",
            job("first", "", "{ at_startup = true }"),
            job(
                "second",
                "depends_on = [\"first\"]",
                "{ at_startup = true }"
            ),
        ));
        let clock = Arc::new(TestClock {
            now: Mutex::new(ts("2026-06-01T08:00:00Z")),
            reads: AtomicUsize::new(0),
        });
        let (events, received) = mpsc::channel();
        let scheduler = Scheduler::start_with_startup(
            &jobs,
            clock,
            RetryDelays::default(),
            &HashMap::new(),
            Startup {
                run: vec!["first".into(), "second".into()],
                done: Vec::new(),
            },
            move |e| {
                let _ = events.send(e);
            },
        )
        .expect("the thread starts");
        let wait = Duration::from_secs(10);
        let run = loop {
            if let Event::Run(RunEvent::Start(r)) = received.recv_timeout(wait).expect("event") {
                break r.run;
            }
        };
        // Not retryable: "first" is over, and "second" is blocked by it.
        scheduler.send(Message::RunEnded {
            run,
            outcome: RunOutcome::Failure {
                retryable: false,
                error: "no such interpreter".into(),
            },
        });
        let mut blocked = false;
        loop {
            match received.recv_timeout(wait).expect("event") {
                Event::Run(RunEvent::Blocked { job_id, .. }) => {
                    assert_eq!(job_id, "second");
                    blocked = true;
                }
                Event::StartupOver => break,
                _ => {}
            }
        }
        assert!(blocked);
        drop(scheduler);
    }

    #[test]
    fn a_job_that_ran_on_time_during_the_sequence_gets_no_catch_up_run() {
        let jobs = load(&format!(
            "{}{}",
            job("first", "", "{ at_startup = true }"),
            job("hourly", "", "{ schedule = \"every 1h\" }")
        ));
        let clock = Arc::new(TestClock {
            now: Mutex::new(ts("2026-06-01T07:59:50Z")),
            reads: AtomicUsize::new(0),
        });
        let (events, received) = mpsc::channel();
        // It missed its times overnight.
        let since = HashMap::from([("hourly".to_string(), ts("2026-05-31T22:30:00Z"))]);
        let scheduler = Scheduler::start_with_startup(
            &jobs,
            clock.clone(),
            RetryDelays::default(),
            &since,
            Startup {
                run: vec!["first".into()],
                done: Vec::new(),
            },
            move |e| {
                if !matches!(e, Event::Planned { .. }) {
                    let _ = events.send(e);
                }
            },
        )
        .expect("the thread starts");
        let wait = Duration::from_secs(10);
        let Ok(Event::Run(RunEvent::Start(first))) = received.recv_timeout(wait) else {
            panic!("first starts");
        };
        // 08:00 comes while the sequence is still going: its run is on time.
        *clock.now.lock().expect("clock") = ts("2026-06-01T08:00:00Z");
        scheduler.send(Message::Paused(false));
        let mut hourly = None;
        while hourly.is_none() {
            match received.recv_timeout(wait).expect("event") {
                Event::Fired(f) => assert!(!f.catch_up && f.job_id == "hourly"),
                Event::Run(RunEvent::Start(r)) => hourly = Some(r),
                _ => {}
            }
        }
        let ok = || RunOutcome::Success {
            summary: String::new(),
        };
        scheduler.send(Message::RunEnded {
            run: hourly.expect("started").run,
            outcome: ok(),
        });
        scheduler.send(Message::RunEnded {
            run: first.run,
            outcome: ok(),
        });
        loop {
            if received.recv_timeout(wait).expect("event") == Event::StartupOver {
                break;
            }
        }
        // The sequence is over, and nothing is caught up: it has just run.
        std::thread::sleep(Duration::from_millis(300));
        assert!(received.try_iter().all(|e| !matches!(e, Event::Fired(_))));
        drop(scheduler);
    }
}

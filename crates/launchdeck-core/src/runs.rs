//! What happens to a trigger once it fires (DESIGN §4.3–§4.5;
//! docs/specs/runner.md): the dependency gate, one run of a job at a time,
//! the retry policy, and the `after` triggers a finished run sets off.
//!
//! [`Runs`] is the whole of the logic and never reads a clock or starts
//! anything: the scheduler thread tells it what happened and when, and it
//! answers with [`RunEvent`]s. A [`RunEvent::Start`] goes to the runner pool;
//! the rest are for the log (and, from FEAT-0025, the run history).

use std::time::Duration;

use jiff::{SignedDuration, Timestamp};

use crate::jobs::{AfterOutcome, Jobs, MountAction, Trigger, Work};

/// What set a run off. It decides how often a failure is retried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriggerKind {
    Schedule,
    AtStartup,
    After,
    OnEvent,
    Realtime,
    Manual,
    Hotkey,
}

impl TriggerKind {
    /// Attempts after the first failure (DESIGN §4.4; fixed, question 36).
    pub fn retries(self) -> u32 {
        match self {
            Self::Schedule | Self::AtStartup | Self::After | Self::OnEvent => 3,
            Self::Realtime => 5,
            // The user is watching.
            Self::Manual | Self::Hotkey => 0,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Schedule => "schedule",
            Self::AtStartup => "at_startup",
            Self::After => "after",
            Self::OnEvent => "on_event",
            Self::Realtime => "realtime",
            Self::Manual => "manual",
            Self::Hotkey => "hotkey",
        }
    }
}

/// How a job kind says its run ended. It never retries or waits itself
/// (DESIGN §4.4). No text here may hold a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunOutcome {
    Success {
        summary: String,
    },
    /// Finished, with items skipped.
    Warning {
        summary: String,
    },
    /// `retryable`: an I/O error, something unreachable, a locked file, a
    /// non-zero exit, a timeout. Not: a configuration error, a wrong
    /// password.
    Failure {
        retryable: bool,
        error: String,
    },
    /// A condition didn't hold.
    Skipped {
        reason: String,
    },
    /// It couldn't start for a reason that isn't a failure: the vault is
    /// locked. Like a blocked dependency, it is not retried.
    Blocked {
        reason: String,
    },
    /// The user or a shutdown ended it.
    Cancelled,
    /// A guard stopped it.
    Stopped {
        reason: String,
    },
}

/// How a job's latest run ended, for the jobs that depend on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    Success,
    Warning,
    Failure,
    Skipped,
    Blocked,
    Cancelled,
    Stopped,
}

impl Ended {
    /// Satisfies a dependency and `after = "success"` (question 38).
    pub fn succeeded(self) -> bool {
        matches!(self, Self::Success | Self::Warning)
    }

    fn fires(self, wanted: AfterOutcome) -> bool {
        let failed = matches!(self, Self::Failure | Self::Stopped);
        match wanted {
            AfterOutcome::Success => self.succeeded(),
            AfterOutcome::Failure => failed,
            // A run that never really ran (skipped, blocked, cancelled)
            // fires nothing.
            AfterOutcome::Any => self.succeeded() || failed,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Warning => "warning",
            Self::Failure => "failure",
            Self::Skipped => "skipped",
            Self::Blocked => "blocked",
            Self::Cancelled => "cancelled",
            Self::Stopped => "stopped",
        }
    }
}

impl RunOutcome {
    pub fn ended(&self) -> Ended {
        match self {
            Self::Success { .. } => Ended::Success,
            Self::Warning { .. } => Ended::Warning,
            Self::Failure { .. } => Ended::Failure,
            Self::Skipped { .. } => Ended::Skipped,
            Self::Blocked { .. } => Ended::Blocked,
            Self::Cancelled => Ended::Cancelled,
            Self::Stopped { .. } => Ended::Stopped,
        }
    }
}

/// The delays between attempts, from `config.toml`'s `[retry]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryDelays {
    pub scheduled: Duration,
    pub realtime: Duration,
}

impl Default for RetryDelays {
    fn default() -> Self {
        Self {
            scheduled: Duration::from_secs(60),
            realtime: Duration::from_secs(15),
        }
    }
}

/// One attempt for the runner pool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRequest {
    /// Names this attempt when its outcome comes back.
    pub run: u64,
    pub job_id: String,
    pub trigger: TriggerKind,
    /// 1 for the first attempt.
    pub attempt: u32,
}

/// Why a trigger started nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotStarted {
    /// The job's earlier run hasn't ended (question 35).
    StillRunning,
    /// Pause All is on; only a manual run starts.
    Paused,
    Disabled,
    UnknownJob,
}

/// Why a dependency doesn't let the run through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DependencyState {
    /// It is disabled, so it never runs.
    Disabled,
    /// No run of it in this session (question 34).
    NeverRan,
    /// Its latest run ended this way.
    Last(Ended),
}

/// What [`Runs`] decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunEvent {
    /// Run this on the pool.
    Start(RunRequest),
    /// The run waits for a dependency that is in flight.
    Waiting { job_id: String, on: String },
    /// Recorded as `blocked`.
    Blocked {
        job_id: String,
        trigger: TriggerKind,
        dependency: String,
        state: DependencyState,
    },
    NotStarted {
        job_id: String,
        trigger: TriggerKind,
        why: NotStarted,
    },
    /// A newer trigger, or Pause All, ended what an earlier one left
    /// pending: `retries` attempts that were still to come, or a wait for a
    /// dependency (`retries` 0).
    PendingDropped {
        job_id: String,
        trigger: TriggerKind,
        retries: u32,
        paused: bool,
    },
    /// An attempt ended. `retry_at`: the next attempt of a retryable
    /// failure. Without one, this is how the run ended for good.
    Ended {
        request: RunRequest,
        outcome: RunOutcome,
        retry_at: Option<Timestamp>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// Fired in this batch, not yet through the gate.
    New,
    /// On a dependency, by index.
    Waiting(usize),
    Running(u64),
    RetryAt(Timestamp),
}

#[derive(Debug, Clone, Copy)]
struct Flight {
    trigger: TriggerKind,
    /// The attempt that is waiting, running or last failed.
    attempt: u32,
    state: State,
}

struct RunJob {
    id: String,
    enabled: bool,
    is_mount: bool,
    depends_on: Vec<usize>,
    /// The jobs whose end triggers this one, and how they must have ended.
    after: Vec<(usize, AfterOutcome)>,
    retry_delay: Option<Duration>,
    flight: Option<Flight>,
    last: Option<Ended>,
    /// A mount stays a satisfied dependency once it succeeded (DESIGN §4.3).
    succeeded_this_session: bool,
}

pub struct Runs {
    jobs: Vec<RunJob>,
    delays: RetryDelays,
    paused: bool,
    next_run: u64,
}

impl Runs {
    pub fn new(jobs: &Jobs, delays: RetryDelays) -> Self {
        let index = |id: &str| jobs.jobs.iter().position(|j| j.id == id);
        Self {
            jobs: jobs
                .jobs
                .iter()
                .map(|job| RunJob {
                    id: job.id.clone(),
                    enabled: job.enabled,
                    // A dismount job leaves nothing mounted to depend on.
                    is_mount: match &job.work {
                        Work::VeraCrypt(v) => v.action == MountAction::Mount,
                        Work::Share(s) => s.action == MountAction::Mount,
                        Work::Script(_) => false,
                    },
                    // The loader checked that every id exists.
                    depends_on: job.depends_on.iter().filter_map(|d| index(d)).collect(),
                    after: job
                        .triggers
                        .iter()
                        .filter_map(|t| match t {
                            // A disabled job isn't triggered at all.
                            Trigger::After {
                                job: source,
                                outcome,
                            } if job.enabled => Some((index(source)?, *outcome)),
                            _ => None,
                        })
                        .collect(),
                    retry_delay: job.retry_delay,
                    flight: None,
                    last: None,
                    succeeded_this_session: false,
                })
                .collect(),
            delays,
            paused: false,
            next_run: 1,
        }
    }

    /// These jobs succeeded before this agent started: the interrupted
    /// startup sequence it goes on from finished them (DESIGN §12.3). They
    /// satisfy a dependency as if they had run here.
    pub fn satisfied(&mut self, job_ids: &[String]) {
        for job in &mut self.jobs {
            if job_ids.contains(&job.id) {
                job.last = Some(Ended::Success);
                job.succeeded_this_session = true;
            }
        }
    }

    /// The earliest pending retry.
    pub fn next_due(&self) -> Option<Timestamp> {
        self.jobs
            .iter()
            .filter_map(|j| match j.flight?.state {
                State::RetryAt(at) => Some(at),
                _ => None,
            })
            .min()
    }

    /// Whether any attempt is on the pool.
    pub fn any_running(&self) -> bool {
        self.jobs
            .iter()
            .any(|j| matches!(j.flight.map(|f| f.state), Some(State::Running(_))))
    }

    /// One trigger fired.
    pub fn trigger(&mut self, job_id: &str, kind: TriggerKind, now: Timestamp) -> Vec<RunEvent> {
        self.trigger_all(&[job_id], kind, now)
    }

    /// Triggers that fired together. All of them are in flight before any
    /// goes through the gate, so a job waits for a dependency due at the
    /// same moment wherever the two stand in `jobs.toml`.
    pub fn trigger_all(
        &mut self,
        job_ids: &[&str],
        kind: TriggerKind,
        now: Timestamp,
    ) -> Vec<RunEvent> {
        let mut events = Vec::new();
        let mut fresh = Vec::with_capacity(job_ids.len());
        for id in job_ids {
            if let Some(job) = self.accept(id, kind, &mut events) {
                fresh.push(job);
            }
        }
        for job in fresh {
            // An earlier one in the batch may have blocked it already.
            if matches!(self.jobs[job].flight.map(|f| f.state), Some(State::New)) {
                self.gate(job, now, &mut events);
            }
        }
        events
    }

    /// Puts the job in flight, unless something says no.
    fn accept(
        &mut self,
        job_id: &str,
        kind: TriggerKind,
        events: &mut Vec<RunEvent>,
    ) -> Option<usize> {
        let refuse = |why| RunEvent::NotStarted {
            job_id: job_id.to_string(),
            trigger: kind,
            why,
        };
        let Some(index) = self.jobs.iter().position(|j| j.id == job_id) else {
            events.push(refuse(NotStarted::UnknownJob));
            return None;
        };
        let job = &mut self.jobs[index];
        if !job.enabled {
            events.push(refuse(NotStarted::Disabled));
            return None;
        }
        if self.paused && kind != TriggerKind::Manual {
            events.push(refuse(NotStarted::Paused));
            return None;
        }
        if let Some(flight) = job.flight {
            match flight.state {
                State::Running(_) | State::New => {
                    events.push(refuse(NotStarted::StillRunning));
                    return None;
                }
                // The retries belonged to the earlier trigger (DESIGN §4.4).
                State::RetryAt(_) | State::Waiting(_) => events.push(RunEvent::PendingDropped {
                    job_id: job.id.clone(),
                    trigger: flight.trigger,
                    retries: retries_left(flight),
                    paused: false,
                }),
            }
        }
        job.flight = Some(Flight {
            trigger: kind,
            attempt: 1,
            state: State::New,
        });
        Some(index)
    }

    /// Starts the run, lets it wait for a dependency that is in flight, or
    /// records it as blocked.
    fn gate(&mut self, job: usize, now: Timestamp, events: &mut Vec<RunEvent>) {
        let Some(flight) = self.jobs[job].flight else {
            return;
        };
        if self.paused && flight.trigger != TriggerKind::Manual {
            // A wait that outlived Pause All: nothing starts by itself.
            events.push(RunEvent::PendingDropped {
                job_id: self.jobs[job].id.clone(),
                trigger: flight.trigger,
                retries: 0,
                paused: true,
            });
            self.finish(job, None, now, events);
            return;
        }
        for at in 0..self.jobs[job].depends_on.len() {
            let dep = self.jobs[job].depends_on[at];
            let d = &self.jobs[dep];
            if d.flight.is_some() {
                let on = d.id.clone();
                self.set_state(job, State::Waiting(dep));
                events.push(RunEvent::Waiting {
                    job_id: self.jobs[job].id.clone(),
                    on,
                });
                return;
            }
            let satisfied = if d.is_mount {
                d.succeeded_this_session
            } else {
                d.last.is_some_and(Ended::succeeded)
            };
            if !satisfied {
                events.push(RunEvent::Blocked {
                    job_id: self.jobs[job].id.clone(),
                    trigger: flight.trigger,
                    dependency: d.id.clone(),
                    state: if d.enabled {
                        d.last
                            .map_or(DependencyState::NeverRan, DependencyState::Last)
                    } else {
                        DependencyState::Disabled
                    },
                });
                self.finish(job, Some(Ended::Blocked), now, events);
                return;
            }
        }
        let run = self.next_run;
        self.next_run += 1;
        self.set_state(job, State::Running(run));
        events.push(RunEvent::Start(RunRequest {
            run,
            job_id: self.jobs[job].id.clone(),
            trigger: flight.trigger,
            attempt: flight.attempt,
        }));
    }

    fn set_state(&mut self, job: usize, state: State) {
        if let Some(flight) = &mut self.jobs[job].flight {
            flight.state = state;
        }
    }

    /// The job is no longer in flight. Lets through, or blocks, the runs
    /// that waited for it, then fires the `after` triggers that match.
    fn finish(
        &mut self,
        job: usize,
        ended: Option<Ended>,
        now: Timestamp,
        events: &mut Vec<RunEvent>,
    ) {
        self.jobs[job].flight = None;
        if let Some(ended) = ended {
            self.jobs[job].last = Some(ended);
            self.jobs[job].succeeded_this_session |= ended.succeeded();
        }
        for waiter in 0..self.jobs.len() {
            if matches!(self.jobs[waiter].flight.map(|f| f.state), Some(State::Waiting(on)) if on == job)
            {
                self.gate(waiter, now, events);
            }
        }
        let Some(ended) = ended else { return };
        let fired: Vec<String> = self
            .jobs
            .iter()
            .filter(|j| {
                j.after
                    .iter()
                    .any(|(source, wanted)| *source == job && ended.fires(*wanted))
            })
            .map(|j| j.id.clone())
            .collect();
        if !fired.is_empty() {
            let ids: Vec<&str> = fired.iter().map(String::as_str).collect();
            events.extend(self.trigger_all(&ids, TriggerKind::After, now));
        }
    }

    /// An attempt came back from the pool.
    pub fn ended(&mut self, run: u64, outcome: RunOutcome, now: Timestamp) -> Vec<RunEvent> {
        let mut events = Vec::new();
        let Some(job) = self
            .jobs
            .iter()
            .position(|j| matches!(j.flight.map(|f| f.state), Some(State::Running(r)) if r == run))
        else {
            return events;
        };
        let Some(flight) = self.jobs[job].flight else {
            return events;
        };
        let request = RunRequest {
            run,
            job_id: self.jobs[job].id.clone(),
            trigger: flight.trigger,
            attempt: flight.attempt,
        };
        let retry = matches!(
            outcome,
            RunOutcome::Failure {
                retryable: true,
                ..
            }
        ) && retries_left(flight) > 0;
        if retry && !self.paused {
            let at = self.retry_time(job, flight.trigger, now);
            self.jobs[job].flight = Some(Flight {
                attempt: flight.attempt + 1,
                state: State::RetryAt(at),
                ..flight
            });
            events.push(RunEvent::Ended {
                request,
                outcome,
                retry_at: Some(at),
            });
            return events;
        }
        let ended = outcome.ended();
        events.push(RunEvent::Ended {
            request,
            outcome,
            retry_at: None,
        });
        if retry {
            // Paused: nothing starts by itself, a retry included.
            events.push(RunEvent::PendingDropped {
                job_id: self.jobs[job].id.clone(),
                trigger: flight.trigger,
                retries: retries_left(flight),
                paused: true,
            });
        }
        self.finish(job, Some(ended), now, &mut events);
        events
    }

    fn retry_time(&self, job: usize, kind: TriggerKind, now: Timestamp) -> Timestamp {
        let delay = self.jobs[job].retry_delay.unwrap_or(match kind {
            TriggerKind::Realtime => self.delays.realtime,
            _ => self.delays.scheduled,
        });
        SignedDuration::try_from(delay)
            .ok()
            .and_then(|d| now.checked_add(d).ok())
            // A delay past the end of time: never, not at once.
            .unwrap_or(Timestamp::MAX)
    }

    /// Starts the retries that are due at `now`.
    pub fn wake(&mut self, now: Timestamp) -> Vec<RunEvent> {
        let mut events = Vec::new();
        for job in 0..self.jobs.len() {
            if matches!(self.jobs[job].flight.map(|f| f.state), Some(State::RetryAt(at)) if at <= now)
            {
                // The dependencies were satisfied for the first attempt; the
                // conditions are checked again by the runner.
                let Some(flight) = self.jobs[job].flight else {
                    continue;
                };
                let run = self.next_run;
                self.next_run += 1;
                self.set_state(job, State::Running(run));
                events.push(RunEvent::Start(RunRequest {
                    run,
                    job_id: self.jobs[job].id.clone(),
                    trigger: flight.trigger,
                    attempt: flight.attempt,
                }));
            }
        }
        events
    }

    /// Pause All. While it is on nothing starts by itself: pending retries
    /// and waits end here, and what is running finishes.
    pub fn set_paused(&mut self, paused: bool, now: Timestamp) -> Vec<RunEvent> {
        let mut events = Vec::new();
        self.paused = paused;
        if !paused {
            return events;
        }
        // Every pending run ends before any waiter is looked at again, so
        // none is let through on a dependency's older outcome.
        let mut dropped = Vec::new();
        for job in 0..self.jobs.len() {
            let Some(flight) = self.jobs[job].flight else {
                continue;
            };
            if flight.trigger == TriggerKind::Manual {
                continue;
            }
            let ended = match flight.state {
                // Its last attempt failed, and that is now how it ended.
                State::RetryAt(_) => Some(Ended::Failure),
                State::Waiting(_) => None,
                State::Running(_) | State::New => continue,
            };
            events.push(RunEvent::PendingDropped {
                job_id: self.jobs[job].id.clone(),
                trigger: flight.trigger,
                retries: retries_left(flight),
                paused: true,
            });
            self.jobs[job].flight = None;
            dropped.push((job, ended));
        }
        for (job, ended) in dropped {
            self.finish(job, ended, now, &mut events);
        }
        events
    }

    /// The clock moved: no retry is left further away than its delay.
    pub fn clock_moved(&mut self, now: Timestamp) {
        for job in 0..self.jobs.len() {
            if let Some(Flight {
                trigger,
                state: State::RetryAt(at),
                ..
            }) = self.jobs[job].flight
            {
                let latest = self.retry_time(job, trigger, now);
                self.set_state(job, State::RetryAt(at.min(latest)));
            }
        }
    }
}

/// Attempts still to come if this one fails: none for a wait.
fn retries_left(flight: Flight) -> u32 {
    match flight.state {
        State::Waiting(_) | State::New => 0,
        // `attempt` is the one about to run.
        State::RetryAt(_) => (flight.trigger.retries() + 2).saturating_sub(flight.attempt),
        State::Running(_) => (flight.trigger.retries() + 1).saturating_sub(flight.attempt),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs;

    fn t(text: &str) -> Timestamp {
        text.parse().expect("a timestamp")
    }

    const NOW: &str = "2026-06-01T10:00:00Z";

    fn job(id: &str, extra: &str) -> String {
        format!(
            "[[job]]\nid = \"{id}\"\nname = \"{id}\"\nkind = \"macro.script\"\nruntime = \"cmd\"\ncommand = \"echo\"\n{extra}\n"
        )
    }

    fn runs(text: &str) -> Runs {
        Runs::new(
            &jobs::parse(text, "jobs.toml").expect("parses"),
            RetryDelays::default(),
        )
    }

    fn fail(retryable: bool) -> RunOutcome {
        RunOutcome::Failure {
            retryable,
            error: "exit code 1".into(),
        }
    }

    fn ok() -> RunOutcome {
        RunOutcome::Success {
            summary: "exit code 0".into(),
        }
    }

    /// The one run the events start.
    fn started(events: &[RunEvent]) -> RunRequest {
        let mut starts = events.iter().filter_map(|e| match e {
            RunEvent::Start(r) => Some(r.clone()),
            _ => None,
        });
        let first = starts
            .next()
            .unwrap_or_else(|| panic!("nothing started: {events:?}"));
        assert!(starts.next().is_none(), "more than one start: {events:?}");
        first
    }

    fn starts(events: &[RunEvent]) -> Vec<String> {
        events
            .iter()
            .filter_map(|e| match e {
                RunEvent::Start(r) => Some(r.job_id.clone()),
                _ => None,
            })
            .collect()
    }

    /// Fails every attempt with a retryable failure; returns how many
    /// attempts ran and the last events.
    fn attempts_until_it_gives_up(kind: TriggerKind) -> (u32, Vec<RunEvent>) {
        let mut runs = runs(&job("j-a", ""));
        let mut now = t(NOW);
        let mut request = started(&runs.trigger("j-a", kind, now));
        let mut count = 0;
        loop {
            count += 1;
            assert_eq!(request.attempt, count);
            assert_eq!(request.trigger, kind);
            let events = runs.ended(request.run, fail(true), now);
            let Some(RunEvent::Ended {
                retry_at: Some(at), ..
            }) = events.first()
            else {
                assert!(runs.next_due().is_none());
                return (count, events);
            };
            assert_eq!(runs.next_due(), Some(*at));
            // Not a moment early.
            assert!(
                runs.wake(
                    at.checked_sub(SignedDuration::from_secs(1))
                        .expect("in range")
                )
                .is_empty()
            );
            now = *at;
            request = started(&runs.wake(now));
        }
    }

    #[test]
    fn retries_per_trigger_kind() {
        for (kind, attempts) in [
            (TriggerKind::Schedule, 4),
            (TriggerKind::AtStartup, 4),
            (TriggerKind::After, 4),
            (TriggerKind::OnEvent, 4),
            (TriggerKind::Realtime, 6),
            (TriggerKind::Manual, 1),
            (TriggerKind::Hotkey, 1),
        ] {
            let (ran, last) = attempts_until_it_gives_up(kind);
            assert_eq!(ran, attempts, "{kind:?}");
            assert!(
                matches!(last.first(), Some(RunEvent::Ended { retry_at: None, .. })),
                "{kind:?}: {last:?}"
            );
        }
    }

    #[test]
    fn the_delay_is_the_jobs_own_or_the_configs() {
        let text = job("j-a", "") + &job("j-own", "retry = { delay = \"5s\" }");
        let mut runs = Runs::new(
            &jobs::parse(&text, "jobs.toml").expect("parses"),
            RetryDelays {
                scheduled: Duration::from_secs(90),
                realtime: Duration::from_secs(20),
            },
        );
        let now = t(NOW);
        for (id, kind, after) in [
            ("j-a", TriggerKind::Schedule, 90),
            ("j-own", TriggerKind::Schedule, 5),
        ] {
            let request = started(&runs.trigger(id, kind, now));
            let events = runs.ended(request.run, fail(true), now);
            let RunEvent::Ended { retry_at, .. } = &events[0] else {
                panic!("{events:?}");
            };
            assert_eq!(
                retry_at.expect("a retry").duration_since(now),
                SignedDuration::from_secs(after),
                "{id}"
            );
        }
        // A new trigger takes the pending retry's place; real time has its
        // own delay.
        let events = runs.trigger("j-a", TriggerKind::Realtime, now);
        let request = started(&events);
        let events = runs.ended(request.run, fail(true), now);
        let RunEvent::Ended { retry_at, .. } = &events[0] else {
            panic!("{events:?}");
        };
        assert_eq!(
            retry_at.expect("a retry").duration_since(now),
            SignedDuration::from_secs(20)
        );
    }

    #[test]
    fn a_failure_that_cant_be_retried_isnt() {
        let mut runs = runs(&job("j-a", ""));
        let now = t(NOW);
        let request = started(&runs.trigger("j-a", TriggerKind::Schedule, now));
        let events = runs.ended(request.run, fail(false), now);
        assert!(matches!(
            events.as_slice(),
            [RunEvent::Ended { retry_at: None, .. }]
        ));
        assert!(runs.next_due().is_none());
        // Nor a skipped, stopped or cancelled run.
        for outcome in [
            RunOutcome::Skipped {
                reason: "on battery".into(),
            },
            RunOutcome::Stopped {
                reason: "a guard".into(),
            },
            RunOutcome::Blocked {
                reason: "the vault is locked".into(),
            },
            RunOutcome::Cancelled,
        ] {
            let request = started(&runs.trigger("j-a", TriggerKind::Schedule, now));
            runs.ended(request.run, outcome, now);
            assert!(runs.next_due().is_none());
        }
    }

    #[test]
    fn the_next_slot_drops_pending_retries_and_counts_afresh() {
        let mut runs = runs(&job("j-a", ""));
        let now = t(NOW);
        let first = started(&runs.trigger("j-a", TriggerKind::Schedule, now));
        runs.ended(first.run, fail(true), now);
        let at = runs.next_due().expect("a retry is pending");
        let second = started(&runs.wake(at));
        assert_eq!(second.attempt, 2);
        runs.ended(second.run, fail(true), at);

        // The next slot arrives with two retries still to come.
        let events = runs.trigger("j-a", TriggerKind::Schedule, at);
        assert_eq!(
            events[0],
            RunEvent::PendingDropped {
                job_id: "j-a".into(),
                trigger: TriggerKind::Schedule,
                retries: 2,
                paused: false,
            }
        );
        let fresh = started(&events);
        assert_eq!(fresh.attempt, 1);
        assert!(runs.next_due().is_none(), "the old retry is gone");
        // And it has its own three retries.
        let events = runs.ended(fresh.run, fail(true), at);
        assert!(matches!(
            events.as_slice(),
            [RunEvent::Ended {
                retry_at: Some(_),
                ..
            }]
        ));
    }

    #[test]
    fn a_job_never_runs_twice_at_once() {
        let mut runs = runs(&job("j-a", ""));
        let now = t(NOW);
        let first = started(&runs.trigger("j-a", TriggerKind::Schedule, now));
        for kind in [TriggerKind::Schedule, TriggerKind::Manual] {
            assert_eq!(
                runs.trigger("j-a", kind, now),
                [RunEvent::NotStarted {
                    job_id: "j-a".into(),
                    trigger: kind,
                    why: NotStarted::StillRunning,
                }]
            );
        }
        assert!(runs.any_running());
        runs.ended(first.run, ok(), now);
        assert!(!runs.any_running());
        started(&runs.trigger("j-a", TriggerKind::Schedule, now));
        // An outcome for a run nobody knows changes nothing.
        assert!(runs.ended(999, ok(), now).is_empty());
    }

    #[test]
    fn unknown_and_disabled_jobs_start_nothing() {
        let mut runs = runs(&job("j-off", "enabled = false"));
        let now = t(NOW);
        for (id, why) in [
            ("j-off", NotStarted::Disabled),
            ("j-nobody", NotStarted::UnknownJob),
        ] {
            assert_eq!(
                runs.trigger(id, TriggerKind::Manual, now),
                [RunEvent::NotStarted {
                    job_id: id.into(),
                    trigger: TriggerKind::Manual,
                    why,
                }]
            );
        }
    }

    const CHAIN: &str = "depends_on = [\"j-a\"]";

    #[test]
    fn a_dependency_that_never_ran_blocks() {
        let mut runs = runs(&(job("j-a", "") + &job("j-b", CHAIN)));
        let now = t(NOW);
        assert_eq!(
            runs.trigger("j-b", TriggerKind::Schedule, now),
            [RunEvent::Blocked {
                job_id: "j-b".into(),
                trigger: TriggerKind::Schedule,
                dependency: "j-a".into(),
                state: DependencyState::NeverRan,
            }]
        );
        // A manual run is gated the same way.
        assert!(matches!(
            runs.trigger("j-b", TriggerKind::Manual, now).as_slice(),
            [RunEvent::Blocked { .. }]
        ));
        // Once it has succeeded, the run goes through.
        let a = started(&runs.trigger("j-a", TriggerKind::Manual, now));
        runs.ended(a.run, ok(), now);
        assert_eq!(
            started(&runs.trigger("j-b", TriggerKind::Schedule, now)).job_id,
            "j-b"
        );
    }

    #[test]
    fn a_run_waits_for_a_dependency_in_flight() {
        let mut runs = runs(&(job("j-a", "") + &job("j-b", CHAIN)));
        let now = t(NOW);
        let a = started(&runs.trigger("j-a", TriggerKind::Schedule, now));
        assert_eq!(
            runs.trigger("j-b", TriggerKind::Schedule, now),
            [RunEvent::Waiting {
                job_id: "j-b".into(),
                on: "j-a".into(),
            }]
        );
        // It keeps waiting through the dependency's retries.
        runs.ended(a.run, fail(true), now);
        let at = runs.next_due().expect("a retry");
        let again = started(&runs.wake(at));
        assert_eq!(again.job_id, "j-a");
        // And starts when the dependency succeeds.
        let events = runs.ended(again.run, ok(), at);
        assert_eq!(started(&events).job_id, "j-b");
    }

    #[test]
    fn a_dependency_that_failed_for_good_blocks_and_is_named() {
        let mut runs =
            runs(&(job("j-a", "") + &job("j-b", CHAIN) + &job("j-c", "depends_on = [\"j-b\"]")));
        let now = t(NOW);
        let a = started(&runs.trigger("j-a", TriggerKind::Manual, now));
        runs.trigger("j-b", TriggerKind::Schedule, now);
        runs.trigger("j-c", TriggerKind::Schedule, now);
        let events = runs.ended(a.run, fail(true), now);
        // Manual: no retry, so it failed for good. Both waiters are blocked,
        // each naming the job it depends on.
        assert_eq!(
            events[1..],
            [
                RunEvent::Blocked {
                    job_id: "j-b".into(),
                    trigger: TriggerKind::Schedule,
                    dependency: "j-a".into(),
                    state: DependencyState::Last(Ended::Failure),
                },
                RunEvent::Blocked {
                    job_id: "j-c".into(),
                    trigger: TriggerKind::Schedule,
                    dependency: "j-b".into(),
                    state: DependencyState::Last(Ended::Blocked),
                },
            ]
        );
        assert!(!runs.any_running());
    }

    #[test]
    fn jobs_due_together_run_in_dependency_order_whatever_the_file_order() {
        // The dependent job is listed first.
        let mut runs = runs(&(job("j-b", CHAIN) + &job("j-a", "")));
        let now = t(NOW);
        let events = runs.trigger_all(&["j-b", "j-a"], TriggerKind::Schedule, now);
        assert_eq!(
            events[0],
            RunEvent::Waiting {
                job_id: "j-b".into(),
                on: "j-a".into(),
            }
        );
        let a = started(&events);
        assert_eq!(a.job_id, "j-a");
        assert_eq!(started(&runs.ended(a.run, ok(), now)).job_id, "j-b");
    }

    #[test]
    fn a_mount_counts_once_it_succeeded_in_this_session() {
        let mount = "[[job]]\nid = \"j-m\"\nname = \"m\"\nkind = \"mount\"\ntarget = \"share\"\npath = '\\\\nas\\data'\n";
        let mut runs = runs(&(mount.to_string() + &job("j-b", "depends_on = [\"j-m\"]")));
        let now = t(NOW);
        let m = started(&runs.trigger("j-m", TriggerKind::Manual, now));
        runs.ended(m.run, ok(), now);
        let m = started(&runs.trigger("j-m", TriggerKind::Manual, now));
        runs.ended(m.run, fail(false), now);
        // Its latest run failed, but it is mounted.
        assert_eq!(
            started(&runs.trigger("j-b", TriggerKind::Schedule, now)).job_id,
            "j-b"
        );
    }

    #[test]
    fn after_triggers_follow_the_outcome() {
        let text = job("j-a", "")
            + &job("j-ok", "triggers = [{ after = \"j-a\" }]")
            + &job(
                "j-bad",
                "triggers = [{ after = \"j-a\", outcome = \"failure\" }]",
            )
            + &job(
                "j-any",
                "triggers = [{ after = \"j-a\", outcome = \"any\" }]",
            );
        let now = t(NOW);
        let warning = RunOutcome::Warning {
            summary: "2 skipped".into(),
        };
        let stopped = RunOutcome::Stopped {
            reason: "a guard".into(),
        };
        let skipped = RunOutcome::Skipped {
            reason: "on battery".into(),
        };
        for (outcome, fired) in [
            (ok(), vec!["j-ok", "j-any"]),
            (warning, vec!["j-ok", "j-any"]),
            (fail(false), vec!["j-bad", "j-any"]),
            (stopped, vec!["j-bad", "j-any"]),
            (skipped, vec![]),
            (RunOutcome::Cancelled, vec![]),
        ] {
            let mut runs = runs(&text);
            let a = started(&runs.trigger("j-a", TriggerKind::Manual, now));
            let events = runs.ended(a.run, outcome.clone(), now);
            assert_eq!(starts(&events), fired, "{outcome:?}");
            for event in &events {
                if let RunEvent::Start(r) = event {
                    assert_eq!(r.trigger, TriggerKind::After);
                }
            }
        }
        // A failure that will be retried hasn't ended yet.
        let mut runs = runs(&text);
        let a = started(&runs.trigger("j-a", TriggerKind::Schedule, now));
        assert!(starts(&runs.ended(a.run, fail(true), now)).is_empty());
    }

    #[test]
    fn paused_nothing_starts_by_itself() {
        let text = job("j-a", "")
            + &job("j-b", CHAIN)
            + &job(
                "j-after",
                "triggers = [{ after = \"j-a\", outcome = \"any\" }]",
            );
        let mut runs = runs(&text);
        let now = t(NOW);
        let a = started(&runs.trigger("j-a", TriggerKind::Schedule, now));
        runs.trigger("j-b", TriggerKind::Schedule, now);
        runs.ended(a.run, fail(true), now);
        assert!(runs.next_due().is_some());

        let events = runs.set_paused(true, now);
        // The pending retry and the wait both end, and the `after` trigger
        // that the failure sets off starts nothing either.
        assert!(runs.next_due().is_none());
        assert!(starts(&events).is_empty(), "{events:?}");
        assert!(events.contains(&RunEvent::PendingDropped {
            job_id: "j-a".into(),
            trigger: TriggerKind::Schedule,
            retries: 3,
            paused: true,
        }));
        assert!(events.contains(&RunEvent::NotStarted {
            job_id: "j-after".into(),
            trigger: TriggerKind::After,
            why: NotStarted::Paused,
        }));
        assert_eq!(
            runs.trigger("j-a", TriggerKind::Schedule, now),
            [RunEvent::NotStarted {
                job_id: "j-a".into(),
                trigger: TriggerKind::Schedule,
                why: NotStarted::Paused,
            }]
        );
        // A manual run still starts, and its failure isn't retried anyway.
        let manual = started(&runs.trigger("j-a", TriggerKind::Manual, now));
        runs.ended(manual.run, ok(), now);

        // A run that fails while paused gets no retry.
        runs.set_paused(false, now);
        let a = started(&runs.trigger("j-a", TriggerKind::Schedule, now));
        runs.set_paused(true, now);
        let events = runs.ended(a.run, fail(true), now);
        assert!(matches!(events[0], RunEvent::Ended { retry_at: None, .. }));
        assert!(runs.next_due().is_none());
    }

    #[test]
    fn a_clock_set_back_doesnt_leave_a_retry_hours_away() {
        let mut runs = runs(&job("j-a", ""));
        let now = t(NOW);
        let a = started(&runs.trigger("j-a", TriggerKind::Schedule, now));
        runs.ended(a.run, fail(true), now);
        let earlier = t("2026-06-01T07:00:00Z");
        runs.clock_moved(earlier);
        assert_eq!(
            runs.next_due(),
            Some(
                earlier
                    .checked_add(SignedDuration::from_secs(60))
                    .expect("in range")
            )
        );
        // Set forward, it is simply due.
        runs.clock_moved(t("2026-06-01T12:00:00Z"));
        assert_eq!(started(&runs.wake(t("2026-06-01T12:00:00Z"))).attempt, 2);
    }

    #[test]
    fn pausing_lets_no_waiter_through_on_an_older_outcome() {
        let text = job("j-a", "") + &job("j-b", CHAIN) + &job("j-c", "depends_on = [\"j-b\"]");
        let mut runs = runs(&text);
        let now = t(NOW);
        for id in ["j-a", "j-b"] {
            let r = started(&runs.trigger(id, TriggerKind::Manual, now));
            runs.ended(r.run, ok(), now);
        }
        // a runs; b waits for a; c waits for b, whose earlier run succeeded.
        let a = started(&runs.trigger("j-a", TriggerKind::Schedule, now));
        runs.trigger("j-b", TriggerKind::Schedule, now);
        runs.trigger("j-c", TriggerKind::Schedule, now);
        let events = runs.set_paused(true, now);
        assert!(starts(&events).is_empty(), "{events:?}");
        // And nothing starts when the running job ends.
        assert!(starts(&runs.ended(a.run, ok(), now)).is_empty());
        assert!(!runs.any_running());
    }

    #[test]
    fn disabled_jobs_and_dismounts() {
        let dismount = "[[job]]\nid = \"j-d\"\nname = \"d\"\nkind = \"mount\"\ntarget = \"share\"\naction = \"dismount\"\npath = '\\\\nas\\data'\n";
        let text = job(
            "j-off",
            "enabled = false\ntriggers = [{ after = \"j-d\", outcome = \"any\" }]",
        ) + &job("j-a", "depends_on = [\"j-off\"]")
            + dismount
            + &job("j-b", "depends_on = [\"j-d\"]");
        let mut runs = runs(&text);
        let now = t(NOW);
        assert_eq!(
            runs.trigger("j-a", TriggerKind::Schedule, now),
            [RunEvent::Blocked {
                job_id: "j-a".into(),
                trigger: TriggerKind::Schedule,
                dependency: "j-off".into(),
                state: DependencyState::Disabled,
            }]
        );
        // A dismount that succeeded and then failed isn't "mounted".
        for outcome in [ok(), fail(false)] {
            let d = started(&runs.trigger("j-d", TriggerKind::Manual, now));
            // The disabled job's `after` trigger says nothing.
            assert_eq!(runs.ended(d.run, outcome, now).len(), 1);
        }
        assert!(matches!(
            runs.trigger("j-b", TriggerKind::Schedule, now).as_slice(),
            [RunEvent::Blocked { .. }]
        ));
    }
}

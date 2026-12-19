//! The supervisor's decisions (DESIGN §12.2, §12.3; docs/specs/supervisor.md):
//! when the agent is started again, how long that waits, when it becomes
//! safe mode, and when to give up. Nothing here touches Windows: the process
//! and the pipe are behind [`Host`] and [`Agent`], which the app implements
//! with `launchdeck-platform-win`.

use std::collections::VecDeque;
use std::time::Duration;

/// The waits before the agent is started again: after the first crash in a
/// row, the second, and so on; the last one repeats (ADR-011).
pub const BACKOFF: [Duration; 5] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(10),
    Duration::from_secs(30),
];

/// The user is told of a restart at most once in this time (DESIGN §12.2).
pub const NOTICE_GAP: Duration = Duration::from_secs(600);

/// The exit code of a Rust program that panicked: the agent wrote its own
/// crash report.
pub const PANIC_EXIT: u32 = 101;

/// What the agent writes to the supervisor's pipe, one byte each.
pub mod wire {
    /// The UI thread is alive.
    pub const BEAT: u8 = b'.';
    /// The agent is ending on purpose, however long that takes and whatever
    /// its exit code: don't watch the heartbeat, don't start it again.
    pub const STOPPING: u8 = b'S';
    /// The agent is ending so that a normal one is started in its place.
    pub const LEAVE_SAFE_MODE: u8 = b'R';
}

/// `[recovery]` in `config.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policy {
    /// This many crashes within `crash_window` mean safe mode.
    pub max_restarts: u32,
    pub crash_window: Duration,
    /// No heartbeat for this long is a hang.
    pub hang_timeout: Duration,
}

/// What was heard from the agent within the hang time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    Beat,
    Stopping,
    LeaveSafeMode,
    /// The process ended, with this exit code.
    Exited(u32),
    /// Nothing for the whole hang time, and the process is still there.
    Silent,
}

impl Signal {
    /// A byte from the pipe. One this version doesn't know shows the agent
    /// is alive, and nothing more.
    pub fn from_byte(byte: u8) -> Self {
        match byte {
            wire::STOPPING => Self::Stopping,
            wire::LEAVE_SAFE_MODE => Self::LeaveSafeMode,
            _ => Self::Beat,
        }
    }
}

/// How an agent is started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Start {
    pub safe_mode: bool,
    /// The agent tells the user it was started again after a problem.
    pub notify: bool,
}

/// How an agent ended badly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// It ended by itself with this exit code, without saying it would.
    Exited(u32),
    /// It stopped answering and was ended.
    Hang,
}

/// What the supervisor did, for its log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Note {
    Started(Start),
    /// The next start waits this long.
    Waiting(Duration),
    /// This many crashes within the window: the next start is safe mode.
    SafeMode {
        crashes: usize,
    },
    LeftSafeMode,
}

/// A running agent.
pub trait Agent {
    /// Waits for the next thing the agent says, for at most `timeout`.
    fn wait(&mut self, timeout: Duration) -> Signal;
    /// Ends the process, and returns when it has ended.
    fn kill(&mut self);
    /// Waits for the process to end, however long that takes.
    fn wait_exit(&mut self) -> u32;
}

/// The world outside the decisions.
pub trait Host {
    type Agent: Agent;
    fn start(&mut self, start: Start) -> Result<Self::Agent, String>;
    /// Time since some fixed moment; it never goes back.
    fn now(&mut self) -> Duration;
    fn sleep(&mut self, time: Duration);
    /// The agent ended badly: the crash report and the error log.
    fn crashed(&mut self, end: End);
    fn note(&mut self, note: Note);
}

/// Why the supervisor is done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The agent ended on purpose, with this exit code.
    Clean(u32),
    /// The agent kept crashing in safe mode too.
    GaveUp,
    /// The agent couldn't be started at all.
    CantStart(String),
}

/// Starts the agent and keeps it running until it ends on purpose.
/// `safe_mode`: start in safe mode right away (`--safe-mode`).
pub fn supervise<H: Host>(host: &mut H, policy: Policy, safe_mode: bool) -> Outcome {
    let mut start = Start {
        safe_mode,
        notify: false,
    };
    // When each crash within the window happened.
    let mut crashes: VecDeque<Duration> = VecDeque::new();
    let mut in_a_row = 0usize;
    let mut last_notice: Option<Duration> = None;
    loop {
        let started_at = host.now();
        let mut agent = match host.start(start) {
            Ok(agent) => agent,
            Err(e) => return Outcome::CantStart(e),
        };
        host.note(Note::Started(start));
        let end = loop {
            match agent.wait(policy.hang_timeout) {
                Signal::Beat => {}
                Signal::Stopping => return Outcome::Clean(agent.wait_exit()),
                Signal::LeaveSafeMode => {
                    agent.wait_exit();
                    break None;
                }
                Signal::Exited(0) => return Outcome::Clean(0),
                Signal::Exited(code) => break Some(End::Exited(code)),
                Signal::Silent => {
                    agent.kill();
                    break Some(End::Hang);
                }
            }
        };
        let Some(end) = end else {
            // The user's own choice: a clean slate.
            start = Start {
                safe_mode: false,
                notify: false,
            };
            crashes.clear();
            in_a_row = 0;
            host.note(Note::LeftSafeMode);
            continue;
        };
        host.crashed(end);
        let now = host.now();
        if now.saturating_sub(started_at) >= policy.crash_window {
            // It had run well for a while: this crash is a first one again.
            in_a_row = 0;
        }
        crashes.push_back(now);
        while crashes
            .front()
            .is_some_and(|&at| now.saturating_sub(at) > policy.crash_window)
        {
            crashes.pop_front();
        }
        let too_many = crashes.len() >= policy.max_restarts as usize;
        if too_many && start.safe_mode {
            return Outcome::GaveUp;
        }
        if too_many {
            host.note(Note::SafeMode {
                crashes: crashes.len(),
            });
            // Safe mode gets its own count, and is always announced.
            crashes.clear();
            last_notice = Some(now);
            start = Start {
                safe_mode: true,
                notify: true,
            };
        } else {
            // In safe mode the user was told already; the agent's only
            // notice there is the one that says why it is in safe mode.
            start.notify = !start.safe_mode
                && last_notice.is_none_or(|at| now.saturating_sub(at) >= NOTICE_GAP);
            if start.notify {
                last_notice = Some(now);
            }
        }
        let wait = BACKOFF[in_a_row.min(BACKOFF.len() - 1)];
        in_a_row += 1;
        host.note(Note::Waiting(wait));
        host.sleep(wait);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const POLICY: Policy = Policy {
        max_restarts: 3,
        crash_window: Duration::from_secs(120),
        hang_timeout: Duration::from_secs(30),
    };

    /// One agent's life: what it says, each after so many seconds.
    type Life = Vec<(u64, Signal)>;

    #[derive(Default)]
    struct World {
        lives: VecDeque<Life>,
        clock: std::rc::Rc<std::cell::Cell<Duration>>,
        starts: Vec<Start>,
        sleeps: Vec<u64>,
        crashes: Vec<End>,
        notes: Vec<Note>,
        kills: std::rc::Rc<std::cell::Cell<u32>>,
    }

    struct Scripted {
        life: VecDeque<(u64, Signal)>,
        clock: std::rc::Rc<std::cell::Cell<Duration>>,
        kills: std::rc::Rc<std::cell::Cell<u32>>,
    }

    impl Agent for Scripted {
        fn wait(&mut self, timeout: Duration) -> Signal {
            let (after, signal) = self.life.pop_front().expect("the script goes on");
            assert!(
                Duration::from_secs(after) <= timeout || signal == Signal::Silent,
                "a signal after the hang time is a Silent"
            );
            self.clock
                .set(self.clock.get() + Duration::from_secs(after));
            signal
        }

        fn kill(&mut self) {
            self.kills.set(self.kills.get() + 1);
        }

        fn wait_exit(&mut self) -> u32 {
            7
        }
    }

    impl Host for World {
        type Agent = Scripted;

        fn start(&mut self, start: Start) -> Result<Scripted, String> {
            self.starts.push(start);
            let life = self.lives.pop_front().ok_or("no more lives")?;
            Ok(Scripted {
                life: life.into(),
                clock: self.clock.clone(),
                kills: self.kills.clone(),
            })
        }

        fn now(&mut self) -> Duration {
            self.clock.get()
        }

        fn sleep(&mut self, time: Duration) {
            self.sleeps.push(time.as_secs());
            self.clock.set(self.clock.get() + time);
        }

        fn crashed(&mut self, end: End) {
            self.crashes.push(end);
        }

        fn note(&mut self, note: Note) {
            self.notes.push(note);
        }
    }

    fn world(lives: Vec<Life>) -> World {
        World {
            lives: lives.into(),
            ..World::default()
        }
    }

    /// Beats every 5 s, then exits with code 3 after `seconds` in all.
    fn crash_after(seconds: u64) -> Life {
        let mut life: Life = (0..seconds / 5).map(|_| (5, Signal::Beat)).collect();
        life.push((seconds % 5, Signal::Exited(3)));
        life
    }

    const NORMAL: Start = Start {
        safe_mode: false,
        notify: false,
    };

    #[test]
    fn an_agent_that_stops_on_purpose_ends_the_supervisor_with_its_exit_code() {
        let mut w = world(vec![vec![
            (5, Signal::Beat),
            (5, Signal::Beat),
            (1, Signal::Stopping),
        ]]);
        assert_eq!(supervise(&mut w, POLICY, false), Outcome::Clean(7));
        assert_eq!(w.starts, [NORMAL]);
        assert!(w.sleeps.is_empty() && w.crashes.is_empty());
        // An exit code of 0 without the word is a clean end too.
        let mut w = world(vec![vec![(1, Signal::Exited(0))]]);
        assert_eq!(supervise(&mut w, POLICY, false), Outcome::Clean(0));
    }

    #[test]
    fn three_crashes_in_two_minutes_mean_safe_mode() {
        let mut w = world(vec![
            crash_after(1),
            crash_after(1),
            crash_after(1),
            vec![(5, Signal::Beat), (0, Signal::Stopping)],
        ]);
        assert_eq!(supervise(&mut w, POLICY, false), Outcome::Clean(7));
        // 1 s, 2 s, then 5 s before the safe-mode start.
        assert_eq!(w.sleeps, [1, 2, 5]);
        assert_eq!(w.crashes, [End::Exited(3); 3]);
        assert_eq!(
            w.starts,
            [
                NORMAL,
                // The first restart is announced, the second within ten
                // minutes is not, and safe mode always is.
                Start {
                    safe_mode: false,
                    notify: true
                },
                NORMAL,
                Start {
                    safe_mode: true,
                    notify: true
                },
            ]
        );
        assert!(w.notes.contains(&Note::SafeMode { crashes: 3 }));
    }

    #[test]
    fn a_panic_is_a_crash_like_any_other() {
        let mut w = world(vec![
            vec![(1, Signal::Exited(PANIC_EXIT))],
            vec![(0, Signal::Stopping)],
        ]);
        assert_eq!(supervise(&mut w, POLICY, false), Outcome::Clean(7));
        assert_eq!(w.crashes, [End::Exited(PANIC_EXIT)]);
        assert_eq!(w.sleeps, [1]);
    }

    #[test]
    fn a_restart_in_safe_mode_is_not_announced_as_a_crash_loop() {
        // Started with --safe-mode by hand, then one crash.
        let mut w = world(vec![crash_after(1), vec![(0, Signal::Stopping)]]);
        assert_eq!(supervise(&mut w, POLICY, true), Outcome::Clean(7));
        let quiet = Start {
            safe_mode: true,
            notify: false,
        };
        assert_eq!(w.starts, [quiet, quiet]);
    }

    #[test]
    fn crashes_spread_out_never_reach_safe_mode_and_wait_longer_each_time() {
        // Each runs 70 s: never three within two minutes.
        let mut lives: Vec<Life> = (0..7).map(|_| crash_after(70)).collect();
        lives.push(vec![(0, Signal::Stopping)]);
        let mut w = world(lives);
        assert_eq!(supervise(&mut w, POLICY, false), Outcome::Clean(7));
        assert_eq!(w.sleeps, [1, 2, 5, 10, 30, 30, 30]);
        assert!(w.starts.iter().all(|s| !s.safe_mode));
    }

    #[test]
    fn a_crash_after_a_long_good_run_is_a_first_crash_again() {
        let mut w = world(vec![
            crash_after(1),
            crash_after(1),
            crash_after(500),
            vec![(0, Signal::Stopping)],
        ]);
        assert_eq!(supervise(&mut w, POLICY, false), Outcome::Clean(7));
        assert_eq!(w.sleeps, [1, 2, 1]);
        assert!(w.starts.iter().all(|s| !s.safe_mode));
    }

    #[test]
    fn a_silent_agent_is_ended_and_started_again() {
        let mut w = world(vec![
            vec![(5, Signal::Beat), (30, Signal::Silent)],
            vec![(0, Signal::Stopping)],
        ]);
        assert_eq!(supervise(&mut w, POLICY, false), Outcome::Clean(7));
        assert_eq!(w.kills.get(), 1);
        assert_eq!(w.crashes, [End::Hang]);
        assert_eq!(w.sleeps, [1]);
    }

    #[test]
    fn a_restart_is_announced_once_in_ten_minutes() {
        let mut w = world(vec![
            crash_after(1),
            crash_after(200),
            crash_after(200),
            crash_after(200),
            vec![(0, Signal::Stopping)],
        ]);
        assert_eq!(supervise(&mut w, POLICY, false), Outcome::Clean(7));
        // Crashes at 1 s, 202 s, 403 s and 604 s: the last is ten minutes
        // after the first notice.
        let announced: Vec<bool> = w.starts.iter().map(|s| s.notify).collect();
        assert_eq!(announced, [false, true, false, false, true]);
    }

    #[test]
    fn safe_mode_that_keeps_crashing_ends_the_supervisor() {
        let mut w = world((0..6).map(|_| crash_after(1)).collect());
        assert_eq!(supervise(&mut w, POLICY, false), Outcome::GaveUp);
        assert_eq!(w.starts.iter().filter(|s| s.safe_mode).count(), 3);
        assert_eq!(w.starts.len(), 6);
    }

    #[test]
    fn leaving_safe_mode_starts_a_normal_agent_at_once_with_a_clean_slate() {
        let mut w = world(vec![
            vec![(5, Signal::Beat), (1, Signal::LeaveSafeMode)],
            crash_after(1),
            vec![(0, Signal::Stopping)],
        ]);
        assert_eq!(supervise(&mut w, POLICY, true), Outcome::Clean(7));
        assert!(w.starts[0].safe_mode);
        assert_eq!(w.starts[1], NORMAL);
        assert!(w.notes.contains(&Note::LeftSafeMode));
        // No wait before the normal start; its crash is a first one.
        assert_eq!(w.sleeps, [1]);
    }

    #[test]
    fn an_agent_that_cant_be_started_ends_the_supervisor() {
        let mut w = world(Vec::new());
        assert_eq!(
            supervise(&mut w, POLICY, false),
            Outcome::CantStart("no more lives".into())
        );
    }

    #[test]
    fn an_unknown_byte_is_a_heartbeat() {
        assert_eq!(Signal::from_byte(wire::BEAT), Signal::Beat);
        assert_eq!(Signal::from_byte(wire::STOPPING), Signal::Stopping);
        assert_eq!(
            Signal::from_byte(wire::LEAVE_SAFE_MODE),
            Signal::LeaveSafeMode
        );
        assert_eq!(Signal::from_byte(b'?'), Signal::Beat);
    }
}

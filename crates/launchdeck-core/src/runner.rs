//! The runner pool (DESIGN §3): a few named threads that run what the
//! scheduler starts and hand each outcome back. They time nothing and retry
//! nothing; that is the scheduler's (DESIGN §4.4).

use std::sync::Arc;
use std::thread::JoinHandle;

use crossbeam_channel::Receiver;

use crate::runs::{RunOutcome, RunRequest};
use crate::scheduler::ExitOnPanic;

/// Two to four runners (DESIGN §3), by the PC's processors.
pub fn pool_size() -> usize {
    std::thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 4))
}

/// The runner threads, `runner-1` on. They end when every sender of the
/// queue is gone and the run in hand is over; dropping the pool waits for
/// that.
pub struct Pool {
    threads: Vec<JoinHandle<()>>,
}

impl Pool {
    /// `run` does one attempt and blocks for as long as it takes; `done`
    /// hands the outcome on and must not block.
    pub fn start(
        threads: usize,
        queue: Receiver<RunRequest>,
        run: impl Fn(&RunRequest) -> RunOutcome + Send + Sync + 'static,
        done: impl Fn(RunRequest, RunOutcome) + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let work = Arc::new((run, done));
        let threads = (1..=threads)
            .map(|n| {
                let queue = queue.clone();
                let work = Arc::clone(&work);
                std::thread::Builder::new()
                    .name(format!("runner-{n}"))
                    .spawn(move || {
                        // A runner that died quietly would leave its job
                        // "running" for good (docs/specs/runner.md §9).
                        let _exit_if_panicking = ExitOnPanic;
                        for request in queue {
                            let outcome = (work.0)(&request);
                            (work.1)(request, outcome);
                        }
                    })
            })
            .collect::<std::io::Result<Vec<_>>>()?;
        Ok(Self { threads })
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::TriggerKind;
    use std::collections::BTreeSet;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    #[test]
    fn two_to_four_runners() {
        assert!((2..=4).contains(&pool_size()));
    }

    #[test]
    fn runs_side_by_side_on_named_threads_and_hands_every_outcome_back() {
        let (send, queue) = crossbeam_channel::bounded(8);
        let (done_send, done) = crossbeam_channel::bounded(8);
        let names = Arc::new(Mutex::new(BTreeSet::new()));
        let seen = Arc::clone(&names);
        let together = Arc::new(AtomicUsize::new(0));
        let most = Arc::new(AtomicUsize::new(0));
        let (t, m) = (Arc::clone(&together), Arc::clone(&most));
        let pool = Pool::start(
            3,
            queue,
            move |request| {
                let name = std::thread::current().name().unwrap_or("").to_string();
                seen.lock().expect("names").insert(name);
                m.fetch_max(t.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                // Holds its runner until all three are busy.
                let start = std::time::Instant::now();
                while m.load(Ordering::SeqCst) < 3 && start.elapsed() < Duration::from_secs(10) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                t.fetch_sub(1, Ordering::SeqCst);
                RunOutcome::Success {
                    summary: format!("run {}", request.run),
                }
            },
            move |request, outcome| {
                let _ = done_send.send((request.run, outcome));
            },
        )
        .expect("the threads start");
        for run in 1..=6 {
            send.send(RunRequest {
                run,
                job_id: format!("j-{run}"),
                trigger: TriggerKind::Manual,
                attempt: 1,
            })
            .expect("queued");
        }
        drop(send);
        drop(pool);
        let mut back: Vec<u64> = done.try_iter().map(|(run, _)| run).collect();
        back.sort_unstable();
        assert_eq!(back, [1, 2, 3, 4, 5, 6]);
        assert_eq!(most.load(Ordering::SeqCst), 3, "three at once, no more");
        let names = names.lock().expect("names");
        assert!(
            names.iter().all(|n| n.starts_with("runner-")) && names.len() == 3,
            "{names:?}"
        );
    }
}

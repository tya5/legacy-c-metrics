//! Independent jobs on several threads, their results in job order (ADR-015,
//! basic-design §8.2).
//!
//! `jobs` are handed out in order to at most `workers` threads. The calling
//! thread receives the results in the same order, however the jobs complete:
//! everything that depends on the order of the input (the first translation unit
//! to read a header, the first reason, the first warning) happens there, so the
//! output does not depend on the number of workers (NFR-004).
//!
//! The results that exist at once are bounded: a job is handed out only while
//! its position is less than `2 * workers` ahead of the next result the caller
//! takes, so a slow job holds back the others after at most that many results.

use std::collections::BTreeMap;
use std::sync::{Condvar, Mutex, MutexGuard};

/// A worker runs the engine, whose Clang front end recurses deeply and counts on
/// the 8 MiB of a main thread; Rust's default thread stack is smaller. The same
/// size for every number of workers, so that the number never decides whether a
/// deeply nested input is analyzed.
const WORKER_STACK_BYTES: usize = 16 << 20;

struct State<I, R> {
    jobs: I,
    /// Jobs handed out so far; the next job's position.
    handed_out: usize,
    /// Results the caller has taken; the next position it waits for.
    taken: usize,
    ready: BTreeMap<usize, R>,
    /// `jobs` has no more items.
    exhausted: bool,
    /// The caller stopped; hand out nothing more.
    stopped: bool,
    /// A worker panicked.
    failed: bool,
}

struct Shared<I, R> {
    window: usize,
    state: Mutex<State<I, R>>,
    changed: Condvar,
}

impl<I, R> Shared<I, R> {
    fn lock(&self) -> MutexGuard<'_, State<I, R>> {
        // A panicking worker leaves no invariant of the state half-updated.
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn wait<'a>(&self, state: MutexGuard<'a, State<I, R>>) -> MutexGuard<'a, State<I, R>> {
        self.changed
            .wait(state)
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Tells the caller that a worker ended by panicking, so that it does not wait
/// for a result that never comes.
struct Failing<'a, I, R>(&'a Shared<I, R>);

impl<I, R> Drop for Failing<'_, I, R> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.lock().failed = true;
            self.0.changed.notify_all();
        }
    }
}

/// Run `work` on every job of `jobs` on `workers` threads and give each result,
/// in job order, to `consume` on this thread. When `consume` fails, no job is
/// handed out any more, the jobs running finish, and the failure is returned.
pub(crate) fn ordered<J: Send, R: Send, E>(
    jobs: impl Iterator<Item = J> + Send,
    workers: usize,
    work: impl Fn(J) -> R + Sync,
    mut consume: impl FnMut(usize, R) -> Result<(), E>,
) -> Result<(), E> {
    assert!(workers > 0, "no worker can run no job");
    let shared = Shared {
        window: 2 * workers,
        state: Mutex::new(State {
            jobs,
            handed_out: 0,
            taken: 0,
            ready: BTreeMap::new(),
            exhausted: false,
            stopped: false,
            failed: false,
        }),
        changed: Condvar::new(),
    };
    std::thread::scope(|scope| {
        for _ in 0..workers {
            std::thread::Builder::new()
                .stack_size(WORKER_STACK_BYTES)
                .spawn_scoped(scope, || worker(&shared, &work))
                .expect("a worker thread starts");
        }
        let result = take_in_order(&shared, &mut consume);
        // Workers end when no job is left or after the failure, never earlier.
        shared.lock().stopped = true;
        shared.changed.notify_all();
        result
    })
}

fn worker<J, R, I: Iterator<Item = J>>(shared: &Shared<I, R>, work: &impl Fn(J) -> R) {
    let _failing = Failing(shared);
    loop {
        let (position, job) = {
            let mut state = shared.lock();
            loop {
                if state.stopped || state.failed || state.exhausted {
                    return;
                }
                if state.handed_out < state.taken + shared.window {
                    match state.jobs.next() {
                        Some(job) => {
                            let position = state.handed_out;
                            state.handed_out += 1;
                            break (position, job);
                        }
                        None => {
                            state.exhausted = true;
                            shared.changed.notify_all();
                            return;
                        }
                    }
                }
                state = shared.wait(state);
            }
        };
        let result = work(job);
        shared.lock().ready.insert(position, result);
        shared.changed.notify_all();
    }
}

fn take_in_order<J, R, I: Iterator<Item = J>, E>(
    shared: &Shared<I, R>,
    consume: &mut impl FnMut(usize, R) -> Result<(), E>,
) -> Result<(), E> {
    loop {
        let (position, result) = {
            let mut state = shared.lock();
            loop {
                if state.failed {
                    // The panic is reported when the scope joins the worker.
                    return Ok(());
                }
                let next = state.taken;
                if let Some(result) = state.ready.remove(&next) {
                    state.taken += 1;
                    // A taken result makes room for one more job.
                    shared.changed.notify_all();
                    break (next, result);
                }
                if state.exhausted && state.taken == state.handed_out {
                    return Ok(());
                }
                state = shared.wait(state);
            }
        };
        consume(position, result)?;
    }
}

#[cfg(test)]
#[path = "parallel_tests.rs"]
mod tests;

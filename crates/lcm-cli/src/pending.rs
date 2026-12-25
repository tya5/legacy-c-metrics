//! The bounded queue between analysis and storage (ADR-015, basic-design §8.3).
//!
//! Analysis produces results; one storage thread consumes them in arrival
//! order. When `limit` results wait to be stored, the producer blocks, so the
//! results that exist at once never exceed the limit plus the one being stored
//! and the one being produced.

use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, MutexGuard};

pub(crate) struct Pending<T> {
    limit: usize,
    state: Mutex<State<T>>,
    changed: Condvar,
}

struct State<T> {
    items: VecDeque<T>,
    /// No more items will be pushed.
    closed: bool,
    /// The consumer stopped (it failed); pushed items are refused.
    abandoned: bool,
    /// Producers currently waiting for room.
    blocked: usize,
}

impl<T> Pending<T> {
    pub(crate) fn new(limit: usize) -> Self {
        assert!(limit > 0, "a queue that holds nothing cannot hand over");
        Self {
            limit,
            state: Mutex::new(State {
                items: VecDeque::new(),
                closed: false,
                abandoned: false,
                blocked: 0,
            }),
            changed: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State<T>> {
        // A panicking thread holds no invariant of the queue half-updated.
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Wait for room, then queue `item`. `Err(item)` when the consumer stopped:
    /// the producer should stop too.
    pub(crate) fn push(&self, item: T) -> Result<(), T> {
        let mut state = self.lock();
        while state.items.len() >= self.limit && !state.abandoned {
            state.blocked += 1;
            self.changed.notify_all();
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state.blocked -= 1;
        }
        if state.abandoned {
            return Err(item);
        }
        state.items.push_back(item);
        self.changed.notify_all();
        Ok(())
    }

    /// The oldest queued item, waiting for one; `None` once the producer closed
    /// the queue and it is empty.
    fn pop(&self) -> Option<T> {
        let mut state = self.lock();
        loop {
            if let Some(item) = state.items.pop_front() {
                self.changed.notify_all();
                return Some(item);
            }
            if state.closed {
                return None;
            }
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }

    fn close(&self) {
        self.lock().closed = true;
        self.changed.notify_all();
    }

    fn abandon(&self) {
        let mut state = self.lock();
        state.abandoned = true;
        state.items.clear();
        self.changed.notify_all();
    }

    /// Block until the queue is full and a producer waits for room, or the queue
    /// is closed. Returns the number of queued items. For tests that need the
    /// full-queue state. (A producer woken by a pop still counts as waiting until
    /// it runs, so waiting alone does not mean full.)
    #[cfg(test)]
    pub(crate) fn wait_until_producer_blocked(&self) -> usize {
        let mut state = self.lock();
        while !(state.blocked > 0 && state.items.len() >= self.limit) && !state.closed {
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        state.items.len()
    }
}

/// Closes the queue when the producer ends, also by unwinding, so the consumer
/// is never left waiting.
struct Closing<'a, T>(&'a Pending<T>);

impl<T> Drop for Closing<'_, T> {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// Refuses further items when the consumer ends, also by failing or unwinding,
/// so the producer is never left waiting for room.
struct Abandoning<'a, T>(&'a Pending<T>);

impl<T> Drop for Abandoning<'_, T> {
    fn drop(&mut self) {
        self.0.abandon();
    }
}

/// Run `produce` on this thread and `consume` on a storage thread, joined by
/// `pending`. Returns what the producer returned and the consumer's failure,
/// if any. A consumer failure makes the producer's next `push` fail.
pub(crate) fn pipelined<T: Send, P, C: Send>(
    pending: &Pending<T>,
    mut consume: impl FnMut(T) -> Result<(), C> + Send,
    produce: impl FnOnce(&Pending<T>) -> P,
) -> (P, Result<(), C>) {
    std::thread::scope(|scope| {
        let consumer = scope.spawn(|| {
            let _stopped = Abandoning(pending);
            while let Some(item) = pending.pop() {
                consume(item)?;
            }
            Ok(())
        });
        let produced = {
            let _closing = Closing(pending);
            produce(pending)
        };
        match consumer.join() {
            Ok(consumed) => (produced, consumed),
            Err(panic) => std::panic::resume_unwind(panic),
        }
    })
}

#[cfg(test)]
#[path = "pending_tests.rs"]
mod tests;

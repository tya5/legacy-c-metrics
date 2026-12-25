//! NFR-004 / testing.md §8: the order and the limits of parallel jobs, judged by
//! order and counts, never by elapsed time.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};

use super::ordered;

/// A flag one thread waits for and another sets.
#[derive(Default)]
struct Gate {
    open: Mutex<bool>,
    changed: Condvar,
}

impl Gate {
    fn open(&self) {
        *self.open.lock().unwrap() = true;
        self.changed.notify_all();
    }

    fn wait(&self) {
        let mut open = self.open.lock().unwrap();
        while !*open {
            open = self.changed.wait(open).unwrap();
        }
    }
}

/// Jobs 0..4 are forced to complete in the order 3, 2, 1, 0 (each waits for the
/// next); the results still arrive in job order, whatever the number of workers.
#[test]
fn results_arrive_in_job_order_whatever_the_completion_order() {
    let gates: Vec<Gate> = (0..4).map(|_| Gate::default()).collect();
    let completed = Mutex::new(Vec::new());
    let mut taken = Vec::new();
    ordered(
        0..12usize,
        4,
        |job| {
            if job < 4 {
                if job + 1 < 4 {
                    gates[job + 1].wait();
                }
                completed.lock().unwrap().push(job);
                gates[job].open();
            }
            job * 10
        },
        |position, result| -> Result<(), ()> {
            taken.push((position, result));
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(completed.into_inner().unwrap(), [3, 2, 1, 0]);
    assert_eq!(
        taken,
        (0..12).map(|job| (job, job * 10)).collect::<Vec<_>>()
    );
}

/// Jobs run in parallel, on no more threads than `workers`: the first two jobs
/// each wait for the other to be running, which only two threads at once can do.
#[test]
fn jobs_run_at_once_on_no_more_threads_than_the_workers() {
    const WORKERS: usize = 2;
    let running = (Mutex::new(0usize), Condvar::new());
    let threads = Mutex::new(std::collections::HashSet::new());
    ordered(
        0..8usize,
        WORKERS,
        |job| {
            threads.lock().unwrap().insert(std::thread::current().id());
            if job < 2 {
                let mut count = running.0.lock().unwrap();
                *count += 1;
                running.1.notify_all();
                while *count < 2 {
                    count = running.1.wait(count).unwrap();
                }
            }
        },
        |_, ()| -> Result<(), ()> { Ok(()) },
    )
    .unwrap();
    assert!(threads.into_inner().unwrap().len() <= WORKERS);
}

/// A job that does not complete holds back the hand-out: with two workers no job
/// beyond the fourth starts before job 0 has completed.
#[test]
fn a_slow_job_stops_the_hand_out_at_the_window() {
    const WORKERS: usize = 2;
    let slow_returned = AtomicBool::new(false);
    let finished = AtomicUsize::new(0);
    let release = Gate::default();
    ordered(
        0..10usize,
        WORKERS,
        |job| {
            if job == 0 {
                // Jobs 1..4 complete while job 0 waits.
                release.wait();
                slow_returned.store(true, Ordering::SeqCst);
            } else if job < 2 * WORKERS {
                if finished.fetch_add(1, Ordering::SeqCst) + 1 == 2 * WORKERS - 1 {
                    release.open();
                }
            } else {
                assert!(
                    slow_returned.load(Ordering::SeqCst),
                    "job {job} started while job 0 had not completed"
                );
            }
        },
        |_, ()| -> Result<(), ()> { Ok(()) },
    )
    .unwrap();
}

/// A failure of the consumer ends the run: the failure is returned, and jobs
/// stop being handed out.
#[test]
fn a_failed_consumer_stops_the_run() {
    let handed_out = AtomicUsize::new(0);
    let failure = ordered(
        0..1000usize,
        2,
        |job| {
            handed_out.fetch_add(1, Ordering::SeqCst);
            job
        },
        |position, _| {
            if position == 2 {
                Err("stored badly")
            } else {
                Ok(())
            }
        },
    );
    assert_eq!(failure, Err("stored badly"));
    // Positions 0, 1, 2 were taken; at most the window beyond them was handed out.
    assert!(handed_out.load(Ordering::SeqCst) <= 3 + 4);
}

/// A panicking job does not leave the caller waiting.
#[test]
fn a_panicking_job_does_not_hang_the_run() {
    let outcome = std::panic::catch_unwind(|| {
        ordered(
            0..100usize,
            2,
            |job| {
                assert_ne!(job, 3, "job 3 fails");
                job
            },
            |_, _| -> Result<(), ()> { Ok(()) },
        )
    });
    assert!(outcome.is_err());
}

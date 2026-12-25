//! ADR-015 / testing.md §8: the pending-store limit, judged by order and counts,
//! never by elapsed time.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::{Pending, pipelined};

const LIMIT: usize = 2;

/// While the consumer holds one result and does not take the next, the producer
/// can have at most `LIMIT` more waiting and one more made and blocked: nothing
/// is analyzed beyond that, however many jobs remain.
#[test]
fn a_slow_consumer_stops_the_producer_at_the_limit() {
    let pending = Pending::new(LIMIT);
    let made = AtomicUsize::new(0);
    let mut seen = Vec::new();
    let (produced, consumed) = pipelined(
        &pending,
        |item: usize| -> Result<(), ()> {
            if item == 0 {
                let waiting = pending.wait_until_producer_blocked();
                assert_eq!(waiting, LIMIT);
                // Item 0 is being consumed; LIMIT wait; one more is made and blocked.
                assert_eq!(made.load(Ordering::SeqCst), 1 + LIMIT + 1);
            }
            seen.push(item);
            Ok(())
        },
        |pending| {
            for item in 0..10 {
                made.fetch_add(1, Ordering::SeqCst);
                pending.push(item).unwrap();
            }
        },
    );
    assert_eq!(produced, ());
    assert_eq!(consumed, Ok(()));
    assert_eq!(seen, (0..10).collect::<Vec<_>>());
}

/// A consumer that fails releases a producer that waits for room, and the
/// producer stops making results.
#[test]
fn a_failed_consumer_releases_and_stops_the_producer() {
    let pending = Pending::new(LIMIT);
    let made = AtomicUsize::new(0);
    let (stopped_at, consumed) = pipelined(
        &pending,
        |item: usize| {
            if item == 0 {
                // The producer is blocked for room when the consumer fails.
                pending.wait_until_producer_blocked();
                Err("storage failed")
            } else {
                Ok(())
            }
        },
        |pending| {
            for item in 0..1000 {
                made.fetch_add(1, Ordering::SeqCst);
                if pending.push(item).is_err() {
                    return Some(item);
                }
            }
            None
        },
    );
    assert_eq!(consumed, Err("storage failed"));
    assert_eq!(stopped_at, Some(1 + LIMIT));
    assert_eq!(made.load(Ordering::SeqCst), 1 + LIMIT + 1);
}

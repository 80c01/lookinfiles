//! event_queue: events of other threads in order, timers, a closed queue.

use crate::support::Suite;

#[cfg(have_libssh)]
pub const SUITE: Suite = Suite {
    name: "event_queue",
    display: false,
    cases: &[("order_and_wake", t::order_and_wake), ("timers", t::timers), ("closed", t::closed)],
    ..Suite::BASE
};

#[cfg(not(have_libssh))]
pub const SUITE: Suite = Suite { name: "event_queue", display: false, cases: &[], ..Suite::BASE };

#[cfg(have_libssh)]
mod t {
    use lookin::core::event_queue::EventQueue;
    use std::sync::Arc;
    use std::time::Duration;

    /// The events of the next waits, until there are n
    fn take(q: &EventQueue<u32>, n: usize) -> Vec<u32> {
        let mut got = Vec::new();
        while got.len() < n {
            got.extend(q.wait());
        }
        got
    }

    pub fn order_and_wake() {
        let q = Arc::<EventQueue<u32>>::default();
        // Sent before the wait: it does not block
        q.push(1).unwrap();
        q.push(2).unwrap();
        assert_eq!(take(&q, 2), [1, 2]);
        // Sent while the owner sleeps: it wakes
        let theirs = Arc::clone(&q);
        let th = std::thread::spawn(move || {
            assert!(!theirs.is_owner());
            for i in 0..1000 {
                if i % 250 == 0 {
                    std::thread::sleep(Duration::from_millis(5));
                }
                theirs.push(i).unwrap();
            }
        });
        assert_eq!(take(&q, 1000), (0..1000).collect::<Vec<_>>());
        th.join().unwrap();
    }

    pub fn timers() {
        let q = Arc::<EventQueue<u32>>::default();
        let once = q.timer(Duration::from_millis(1), false, || 1);
        assert_eq!(take(&q, 1), [1]);
        let again = q.timer(Duration::from_millis(1), true, || 2);
        assert_eq!(take(&q, 3), [2, 2, 2]);
        drop((once, again));
        let late = q.timer(Duration::from_millis(30), false, || 3);
        assert_eq!(take(&q, 1), [3]); // nothing of the dropped ones
        drop(late);
        assert_eq!(Arc::strong_count(&q), 1); // the timers let it go
    }

    pub fn closed() {
        let q = EventQueue::<u32>::default();
        q.push(1).unwrap();
        assert_eq!(q.close(), [1]);
        assert_eq!(q.push(2), Err(2));
        assert_eq!(q.close(), [0u32; 0]);
    }
}

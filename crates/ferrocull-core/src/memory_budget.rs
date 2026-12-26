//! Memory limits shared by the files that are processed at the same time.
//!
//! A thread that needs memory from several budgets takes it in the order in
//! which they are declared here, and holds at most one reservation of each, so
//! that no two threads can wait for each other. A thread that holds a
//! reservation must not start rayon work: while it waits for that work it could
//! pick up another file, which would wait for the memory the thread itself
//! holds.

use std::sync::{Condvar, Mutex};

pub(crate) const GIB: usize = 1024 * 1024 * 1024;

/// What the thread that decodes a file holds of it: a window of a RAW file
/// searched past its head, an embedded JPEG that this window does not hold, and
/// any file that a preview is made from. Photos that a scan queues for decoding
/// must not take from it: they would hold memory that decode threads wait for,
/// and need those threads to release it. Fits two of the largest photos.
pub(crate) static FILE_BODIES: MemoryBudget = MemoryBudget::new(GIB);

/// Pixels of images decoded at full size, with the buffers of the decoder, and
/// then their converted or resized copy. Fits 512 MiB of gray pixels, the limit
/// of the `image` crate, and three times that as RGB, or 1 GiB of a TIFF twice.
/// The few images that need more run alone.
pub(crate) static PIXELS: MemoryBudget = MemoryBudget::new(2 * GIB);

/// DCT coefficients of JPEGs in several scans. A 4:4:4 JPEG needs 6 bytes per
/// pixel, which allows for a panorama of 350 megapixels.
pub(crate) static COEFFICIENTS: MemoryBudget = MemoryBudget::new(2 * GIB);

/// Memory shared by several threads: each waits until its part is free.
/// Requests are served in the order they arrive, so that a large one is not
/// passed over for as long as small ones keep coming.
pub(crate) struct MemoryBudget {
    total: usize,
    state: Mutex<State>,
    changed: Condvar,
}

struct State {
    free: usize,
    /// Number of the next request to arrive.
    next: u64,
    /// Number of the request to serve now.
    serving: u64,
}

impl MemoryBudget {
    pub(crate) const fn new(total: usize) -> Self {
        Self {
            total,
            state: Mutex::new(State {
                free: total,
                next: 0,
                serving: 0,
            }),
            changed: Condvar::new(),
        }
    }

    pub(crate) const fn total(&self) -> usize {
        self.total
    }

    /// Run `work` with `bytes` reserved, as for [`Self::reserve`].
    pub(crate) fn with<T>(&self, bytes: usize, work: impl FnOnce() -> T) -> T {
        let _reservation = self.reserve(bytes);
        work()
    }

    /// Take `bytes`, blocking until other holders leave that much. A request
    /// for more than the total takes all of it, and so runs alone.
    ///
    /// Prefer [`Self::with`], which cannot give the memory back too early.
    pub(crate) fn reserve(&self, bytes: usize) -> Reservation<'_> {
        let bytes = bytes.min(self.total);
        #[cfg(test)]
        {
            tests::record(self, bytes);
            tests::run_on_reserve(self);
        }
        let mut state = self.state.lock().expect("memory budget lock poisoned");
        let number = state.next;
        state.next += 1;
        let mut state = self
            .changed
            .wait_while(state, |state| state.serving != number || state.free < bytes)
            .expect("memory budget lock poisoned");
        state.free -= bytes;
        state.serving += 1;
        drop(state);
        // The next request may fit as well.
        self.changed.notify_all();
        #[cfg(test)]
        tests::count_held(self, bytes.cast_signed());
        Reservation {
            budget: self,
            bytes,
        }
    }

    fn release(&self, bytes: usize) {
        #[cfg(test)]
        tests::count_held(self, -bytes.cast_signed());
        self.state.lock().expect("memory budget lock poisoned").free += bytes;
        self.changed.notify_all();
    }
}

/// Part of a [`MemoryBudget`], given back on drop.
#[must_use]
pub(crate) struct Reservation<'a> {
    budget: &'a MemoryBudget,
    bytes: usize,
}

impl Reservation<'_> {
    /// Give back all but `bytes`, once no more than that is still held.
    pub(crate) fn shrink_to(&mut self, bytes: usize) {
        #[cfg(test)]
        tests::record(self.budget, bytes);
        let released = self.bytes.saturating_sub(bytes);
        self.bytes -= released;
        self.budget.release(released);
    }
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        self.budget.release(self.bytes);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::{
        cell::RefCell,
        collections::HashMap,
        sync::atomic::{AtomicUsize, Ordering},
        thread,
        time::Duration,
    };

    use super::*;

    impl MemoryBudget {
        pub(crate) fn free(&self) -> usize {
            self.state.lock().expect("lock budget").free
        }
    }

    thread_local! {
        /// What this thread reserved: the address of the budget, and the bytes.
        static RESERVED: RefCell<Vec<(usize, usize)>> = const { RefCell::new(Vec::new()) };
    }

    thread_local! {
        /// What this thread reserved less what it gave back, by the address of
        /// the budget. Negative for a reservation made on another thread.
        static HELD: RefCell<HashMap<usize, isize>> = RefCell::default();
    }

    pub(super) fn count_held(budget: &MemoryBudget, bytes: isize) {
        HELD.with_borrow_mut(|held| *held.entry(address(budget)).or_default() += bytes);
    }

    /// The bytes of `budget` that this thread holds. Unlike the free bytes of a
    /// shared budget, they do not depend on the tests running next to it.
    pub(crate) fn held_by_this_thread(budget: &MemoryBudget) -> isize {
        HELD.with_borrow(|held| held.get(&address(budget)).copied().unwrap_or(0))
    }

    type OnReserve = (usize, Box<dyn FnOnce()>);

    thread_local! {
        static ON_RESERVE: RefCell<Option<OnReserve>> = const { RefCell::new(None) };
    }

    /// Run `action` when this thread next reserves from `budget`, before it gets
    /// the memory.
    pub(crate) fn on_next_reserve(budget: &MemoryBudget, action: impl FnOnce() + 'static) {
        ON_RESERVE.set(Some((address(budget), Box::new(action))));
    }

    pub(super) fn run_on_reserve(budget: &MemoryBudget) {
        let action =
            ON_RESERVE.with_borrow_mut(|next| next.take_if(|(of, _)| *of == address(budget)));
        if let Some((_, action)) = action {
            action();
        }
    }

    fn address(budget: &MemoryBudget) -> usize {
        std::ptr::from_ref(budget).addr()
    }

    pub(super) fn record(budget: &MemoryBudget, bytes: usize) {
        RESERVED.with_borrow_mut(|reserved| reserved.push((address(budget), bytes)));
    }

    /// Run `work` on this thread, and return its result with the bytes of each
    /// reservation that it made from `budget` or shrunk one to. Unlike the free bytes of a
    /// shared budget, they do not depend on the tests running next to it.
    pub(crate) fn reservations_of<T>(
        budget: &MemoryBudget,
        work: impl FnOnce() -> T,
    ) -> (T, Vec<usize>) {
        RESERVED.take();
        let result = work();
        let reserved = RESERVED
            .take()
            .into_iter()
            .filter(|(of, _)| *of == address(budget))
            .map(|(_, bytes)| bytes)
            .collect();
        (result, reserved)
    }

    /// As [`reservations_of`], with only the largest one, or 0 if there is none.
    pub(crate) fn reserved_by<T>(budget: &MemoryBudget, work: impl FnOnce() -> T) -> (T, usize) {
        let (result, reserved) = reservations_of(budget, work);
        (result, reserved.into_iter().max().unwrap_or(0))
    }

    #[test]
    fn a_budget_is_never_exceeded() {
        let budget = MemoryBudget::new(10);
        let used = AtomicUsize::new(0);
        let hold = || {
            assert!(used.fetch_add(4, Ordering::SeqCst) + 4 <= budget.total);
            thread::yield_now();
            used.fetch_sub(4, Ordering::SeqCst);
        };
        thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| (0..100).for_each(|_| budget.with(4, hold)));
            }
        });
        assert_eq!(
            budget.free(),
            budget.total,
            "every reservation is given back"
        );
    }

    #[test]
    fn a_request_over_the_total_runs_alone() {
        let budget = MemoryBudget::new(10);
        budget.with(11, || {
            assert_eq!(budget.free(), 0);
        });
        let held = budget.reserve(1);
        thread::scope(|scope| {
            let worker = scope.spawn(|| budget.with(11, || ()));
            thread::sleep(Duration::from_millis(100));
            assert!(!worker.is_finished(), "did not wait for the whole budget");
            drop(held);
        });
    }

    #[test]
    fn a_shrunk_reservation_gives_back_the_rest_once() {
        let budget = MemoryBudget::new(10);
        // Takes the whole budget, which is less than it asks for.
        let mut held = budget.reserve(20);
        for (bytes, free) in [(15, 0), (4, 6), (8, 6)] {
            held.shrink_to(bytes);
            assert_eq!(budget.free(), free, "shrunk to {bytes}");
        }
        drop(held);
        assert_eq!(budget.free(), 10);
    }

    #[test]
    fn a_large_request_is_served_before_later_small_ones() {
        let budget = MemoryBudget::new(10);
        let order = Mutex::new(Vec::new());
        let held = budget.reserve(5);
        thread::scope(|scope| {
            for (number, bytes) in [(1, 10), (2, 1)] {
                let (budget, order) = (&budget, &order);
                scope.spawn(move || {
                    budget.with(bytes, || order.lock().expect("lock order").push(number));
                });
                while budget.state.lock().expect("lock budget").next != number + 1 {
                    thread::yield_now();
                }
            }
            drop(held);
        });
        assert_eq!(*order.lock().expect("lock order"), [1, 2]);
    }
}

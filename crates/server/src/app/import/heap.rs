//! The one global allocator of the server's unit tests: it counts the heap each thread
//! holds and all it is given, so that a test of an import can bound what reading a file
//! takes while it runs, not only what it gives back.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

thread_local! {
    /// The bytes this thread holds now (less what it frees of other threads'), and the
    /// most it held since [`peak_of`] began. A `const` `Cell` of no destructor: reaching
    /// it allocates nothing and never fails, even as the thread ends.
    static COUNTS: Cell<(isize, isize)> = const { Cell::new((0, 0)) };
    /// All the bytes this thread was given, freed or not.
    static GIVEN: Cell<usize> = const { Cell::new(0) };
}

#[derive(Debug)]
struct Counting;

// SAFETY: every call forwards to `System` with the layout and pointer it is given, and
// counting touches only thread-local `Cell`s, which allocate nothing.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size(), 0);
        // SAFETY: the caller keeps the contract of `GlobalAlloc::alloc` for `layout`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(layout.size(), 0);
        // SAFETY: the caller keeps the contract of `GlobalAlloc::alloc_zeroed`.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count(0, layout.size());
        // SAFETY: `ptr` was allocated by `System` with `layout`, as the caller keeps.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // Both blocks may be held at once, while one is copied into the other.
        count(new_size, 0);
        count(0, layout.size());
        // SAFETY: the caller keeps the contract of `GlobalAlloc::realloc`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

fn count(taken: usize, freed: usize) {
    GIVEN.with(|given| given.set(given.get().saturating_add(taken)));
    let taken = isize::try_from(taken).unwrap_or(isize::MAX);
    let freed = isize::try_from(freed).unwrap_or(isize::MAX);
    COUNTS.with(|counts| {
        let (held, peak) = counts.get();
        let held = held.saturating_add(taken).saturating_sub(freed);
        counts.set((held, peak.max(held)));
    });
}

/// What `run` gives, and the most bytes of heap this thread held while it ran, past what
/// it held before (what it gives is held at its end).
pub(super) fn peak_of<T>(run: impl FnOnce() -> T) -> (T, usize) {
    let before = COUNTS.with(|counts| {
        let (held, _) = counts.get();
        counts.set((held, held));
        held
    });
    let given = run();
    let peak = COUNTS.with(|counts| counts.get().1);
    (given, usize::try_from(peak - before).unwrap_or(0))
}

/// What `run` gives, and all the bytes of heap this thread was given while it ran, those
/// it freed included: what it made, however little of it it held at once.
pub(super) fn made_by<T>(run: impl FnOnce() -> T) -> (T, usize) {
    let before = GIVEN.with(Cell::get);
    let given = run();
    (given, GIVEN.with(Cell::get).saturating_sub(before))
}

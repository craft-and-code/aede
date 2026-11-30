//! Opt-in test/profiling allocator. Never enabled by ordinary output features.
//!
//! Install `Allocator` as the executable's global allocator, then enter a scope
//! on the callback thread. No clock, mutex, heap storage or logging is used here.
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};

/// Thread-local allocation observations, not whole-process RSS or retained DSP memory.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub allocations: u64,
    pub deallocations: u64,
    pub allocated_bytes: u64,
    pub freed_bytes: u64,
    pub peak_outstanding_bytes: u64,
}
thread_local! {
    static ACTIVE: Cell<Option<Snapshot>> = const { Cell::new(None) };
}
fn record(size: usize, freed: bool) {
    let _ = ACTIVE.try_with(|active| {
        if let Some(mut stats) = active.get() {
            if freed {
                stats.deallocations = stats.deallocations.saturating_add(1);
                stats.freed_bytes = stats.freed_bytes.saturating_add(size as u64);
            } else {
                stats.allocations = stats.allocations.saturating_add(1);
                stats.allocated_bytes = stats.allocated_bytes.saturating_add(size as u64);
                stats.peak_outstanding_bytes = stats
                    .peak_outstanding_bytes
                    .max(stats.allocated_bytes.saturating_sub(stats.freed_bytes));
            }
            active.set(Some(stats));
        }
    });
}
/// Transparent System delegation; no pointer/header or allocation layout is changed.
pub struct Allocator;
// SAFETY: every operation forwards the caller's unchanged pointer/layout to System.
// The const thread-local counters neither allocate nor access the supplied memory.
unsafe impl GlobalAlloc for Allocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: GlobalAlloc's caller supplies a valid allocation layout.
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            record(layout.size(), false);
        }
        pointer
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the System contract is identical to this allocator's contract.
        let pointer = unsafe { System.alloc_zeroed(layout) };
        if !pointer.is_null() {
            record(layout.size(), false);
        }
        pointer
    }
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        record(layout.size(), true);
        // SAFETY: the pointer and original layout are forwarded unchanged.
        unsafe { System.dealloc(pointer, layout) };
    }
    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: GlobalAlloc's caller satisfies System's identical realloc contract.
        let next = unsafe { System.realloc(pointer, layout, size) };
        if !next.is_null() {
            record(layout.size(), true);
            record(size, false);
        }
        next
    }
}
/// Non-nestable, current-thread scope. Drop also retires it during unwinding.
pub struct Scope {
    _thread: std::marker::PhantomData<std::rc::Rc<()>>,
}
impl Scope {
    pub fn enter() -> Result<Self, &'static str> {
        ACTIVE.with(|active| {
            if active.get().is_some() {
                return Err("allocation audit scopes cannot nest");
            }
            active.set(Some(Snapshot::default()));
            Ok(Self {
                _thread: std::marker::PhantomData,
            })
        })
    }
    pub fn finish(self) -> Snapshot {
        ACTIVE.with(|active| active.take().unwrap_or_default())
    }
}
impl Drop for Scope {
    fn drop(&mut self) {
        let _ = ACTIVE.try_with(|active| active.set(None));
    }
}
#[cfg(test)]
#[path = "realtime_audit_tests.rs"]
mod tests;

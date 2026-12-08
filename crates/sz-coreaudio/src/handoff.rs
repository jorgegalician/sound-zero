//! Wait-free SPSC triple-buffered graph handoff between Main thread and Real-Time Audio thread.
//! Disjoint ownership invariant `{front, back, spare} == {0, 1, 2}` is formally proved in
//! `formal/smt/verify_invariants.smt2` (Proof 5).
//!
//! Guarantees:
//! - Audio thread (`with_current_rt`): 0 heap allocations, 0 drops, 0 locks, 1 wait-free atomic swap.
//! - Main thread (`publish`): old `CompiledGraph`s are always dropped on the Main thread.

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicU8, Ordering};

const INDEX_MASK: u8 = 0b0011;
const DIRTY_BIT: u8 = 0b0100;

/// Single-producer (Main), single-consumer (Audio) wait-free triple buffer.
#[derive(Debug)]
pub struct TripleBuffer<T> {
    slots: [UnsafeCell<Option<T>>; 3],
    /// Lower 2 bits = `spare` slot index (`0..=2`); bit 2 = `dirty` flag.
    shared: AtomicU8,
    back_idx: UnsafeCell<u8>,
    front_idx: UnsafeCell<u8>,
}

// SAFETY: `back_idx` is accessed exclusively by the Main thread (`publish`),
// `front_idx` exclusively by the Audio thread (`with_current_rt`), and the 3 slots
// are partitioned disjointly across `{front, back, spare}` (proved by Z3 Proof 5).
unsafe impl<T: Send> Sync for TripleBuffer<T> {}
unsafe impl<T: Send> Send for TripleBuffer<T> {}

impl<T> TripleBuffer<T> {
    pub fn new(initial: T) -> Self {
        Self {
            slots: [
                UnsafeCell::new(Some(initial)),
                UnsafeCell::new(None),
                UnsafeCell::new(None),
            ],
            shared: AtomicU8::new(2), // front=0, back=1, spare=2, dirty=0
            back_idx: UnsafeCell::new(1),
            front_idx: UnsafeCell::new(0),
        }
    }

    /// Publishes a new value from the Main thread. Drops any replaced old value on the Main thread.
    ///
    /// # Safety
    /// Must only be called from a single producer thread (Main thread).
    pub unsafe fn publish(&self, value: T) {
        let back = unsafe { *self.back_idx.get() };
        if let Some(slot) = self.slots.get(usize::from(back)) {
            // SAFETY: `back` is disjoint from `front` and `spare`.
            unsafe {
                *slot.get() = Some(value);
            }
        }
        let prev = self.shared.swap(back | DIRTY_BIT, Ordering::AcqRel);
        let new_back = prev & INDEX_MASK;
        unsafe {
            *self.back_idx.get() = new_back;
        }
    }

    /// Runs `f` with mutable access to the latest published value on the Audio thread.
    /// Wait-free, zero allocations, zero drops (Invariant I2).
    ///
    /// # Safety
    /// Must only be called from a single consumer thread (Audio thread).
    pub unsafe fn with_current_rt<R>(&self, f: impl FnOnce(&mut T) -> R) -> Option<R> {
        let mut front = unsafe { *self.front_idx.get() };
        if (self.shared.load(Ordering::Relaxed) & DIRTY_BIT) != 0 {
            let prev = self.shared.swap(front, Ordering::AcqRel);
            front = prev & INDEX_MASK;
            unsafe {
                *self.front_idx.get() = front;
            }
        }
        let slot = self.slots.get(usize::from(front))?;
        // SAFETY: `front` is disjoint from `back` and `spare`.
        let opt = unsafe { &mut *slot.get() };
        opt.as_mut().map(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triple_buffer_swaps_cleanly_without_losing_latest() {
        let buf = TripleBuffer::new(10_u32);
        let v0 = unsafe { buf.with_current_rt(|v| *v) };
        assert_eq!(v0, Some(10));

        unsafe { buf.publish(20) };
        unsafe { buf.publish(30) };
        let v1 = unsafe { buf.with_current_rt(|v| *v) };
        assert_eq!(v1, Some(30));

        // Subsequent RT read without new publish keeps 30.
        let v2 = unsafe { buf.with_current_rt(|v| *v) };
        assert_eq!(v2, Some(30));
    }
}

//! Lock-free SPSC diagnostic ring buffer for real-time audio telemetry (Layer 5).
//! Thread: Producer = Audio thread; Consumer = Main/UI thread.

#![forbid(unsafe_code)]

use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum DiagKind {
    None = 0,
    RingUnderrun = 1,
    RingOverrun = 2,
    SafetyOffsetRaised = 3,
    SampleRateChanged = 4,
}

impl DiagKind {
    const fn from_u32(v: u32) -> Self {
        match v {
            1 => Self::RingUnderrun,
            2 => Self::RingOverrun,
            3 => Self::SafetyOffsetRaised,
            4 => Self::SampleRateChanged,
            _ => Self::None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiagEvent {
    pub kind: DiagKind,
    pub value: u64,
}

/// Fixed-capacity lock-free ring for RT-to-main diagnostics.
/// Never allocates, never blocks; drops newest event if full and increments `dropped_count`.
#[derive(Debug)]
pub struct DiagRing<const N: usize> {
    kinds: [AtomicU32; N],
    values: [AtomicU64; N],
    write_idx: AtomicU64,
    read_idx: AtomicU64,
    dropped: AtomicU64,
}

impl<const N: usize> DiagRing<N> {
    pub const fn new() -> Self {
        const {
            assert!(
                N > 0 && N.is_power_of_two(),
                "DiagRing capacity must be power of two"
            );
        }
        Self {
            kinds: [const { AtomicU32::new(0) }; N],
            values: [const { AtomicU64::new(0) }; N],
            write_idx: AtomicU64::new(0),
            read_idx: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
        }
    }

    /// Real-time safe push (audio thread only). Never allocates or waits.
    pub fn push_rt(&self, event: DiagEvent) {
        let w = self.write_idx.load(Ordering::Relaxed);
        let r = self.read_idx.load(Ordering::Acquire);
        if w.wrapping_sub(r) >= (N as u64) {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        }
        #[allow(clippy::cast_possible_truncation)]
        let slot = (w as usize) & (N - 1);
        if let (Some(k), Some(v)) = (self.kinds.get(slot), self.values.get(slot)) {
            k.store(event.kind as u32, Ordering::Relaxed);
            v.store(event.value, Ordering::Relaxed);
            self.write_idx.store(w.wrapping_add(1), Ordering::Release);
        }
    }

    /// Main-thread pop.
    pub fn pop(&self) -> Option<DiagEvent> {
        let r = self.read_idx.load(Ordering::Relaxed);
        let w = self.write_idx.load(Ordering::Acquire);
        if r == w {
            return None;
        }
        #[allow(clippy::cast_possible_truncation)]
        let slot = (r as usize) & (N - 1);
        let (k, v) = (self.kinds.get(slot)?, self.values.get(slot)?);
        let kind = DiagKind::from_u32(k.load(Ordering::Relaxed));
        let value = v.load(Ordering::Relaxed);
        self.read_idx.store(r.wrapping_add(1), Ordering::Release);
        Some(DiagEvent { kind, value })
    }

    pub fn dropped_count(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}

impl<const N: usize> Default for DiagRing<N> {
    fn default() -> Self {
        Self::new()
    }
}

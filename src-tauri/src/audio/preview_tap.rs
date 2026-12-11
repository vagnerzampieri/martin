//! A copy of the microphone samples for the live preview, taken only while
//! the preview is on. Off, it costs the audio callback one atomic load.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
pub struct PreviewTap {
    enabled: Arc<AtomicBool>,
    /// The samples and the generation of the latest `enable`, behind one
    /// lock so a stopping preview never turns off a newer one.
    buffer: Arc<Mutex<(Vec<i16>, u64)>>,
}

impl PreviewTap {
    /// Returns this enable's generation, which `disable` must present.
    pub fn enable(&self) -> u64 {
        let mut guard = self
            .buffer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.1 += 1;
        self.enabled.store(true, Ordering::Relaxed);
        guard.1
    }

    /// Turns the tap off and clears it, unless a newer `enable` happened.
    pub fn disable(&self, generation: u64) {
        let mut guard = self
            .buffer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.1 != generation {
            return;
        }
        self.enabled.store(false, Ordering::Relaxed);
        guard.0.clear();
    }

    pub fn offer(&self, data: &[i16]) {
        if !self.enabled.load(Ordering::Relaxed) {
            return;
        }
        if let Ok(mut guard) = self.buffer.lock() {
            guard.0.extend_from_slice(data);
        }
    }

    pub fn offer_f32(&self, data: &[f32]) {
        if !self.enabled.load(Ordering::Relaxed) {
            return;
        }
        if let Ok(mut guard) = self.buffer.lock() {
            guard
                .0
                .extend(data.iter().map(|&s| (s * i16::MAX as f32) as i16));
        }
    }

    pub fn take(&self) -> Vec<i16> {
        self.buffer
            .lock()
            .map(|mut guard| std::mem::take(&mut guard.0))
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_tap_collects_nothing() {
        let tap = PreviewTap::default();
        tap.offer(&[1, 2]);
        assert!(tap.take().is_empty());
    }

    #[test]
    fn enabled_tap_collects_until_disabled() {
        let tap = PreviewTap::default();
        let generation = tap.enable();
        tap.offer(&[1, 2]);
        assert_eq!(tap.take(), vec![1, 2]);
        tap.offer(&[3]);
        tap.disable(generation);
        assert!(tap.take().is_empty());
    }

    #[test]
    fn a_stale_disable_leaves_a_newer_enable_on() {
        let tap = PreviewTap::default();
        let old = tap.enable();
        let _new = tap.enable();
        tap.disable(old);
        tap.offer(&[1]);
        assert_eq!(tap.take(), vec![1]);
    }

    #[test]
    fn offer_f32_converts_like_the_wav_writer() {
        let tap = PreviewTap::default();
        tap.enable();
        tap.offer_f32(&[1.0, -1.0]);
        assert_eq!(tap.take(), vec![i16::MAX, -i16::MAX]);
    }
}

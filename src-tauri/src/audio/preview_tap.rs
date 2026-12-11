//! A copy of the microphone samples for the live preview, taken only while
//! the preview is on. Off, it costs the audio callback one atomic load.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
pub struct PreviewTap {
    enabled: Arc<AtomicBool>,
    buffer: Arc<Mutex<Vec<i16>>>,
}

impl PreviewTap {
    pub fn enable(&self) {
        self.enabled.store(true, Ordering::Relaxed);
    }

    pub fn disable(&self) {
        self.enabled.store(false, Ordering::Relaxed);
        if let Ok(mut buffer) = self.buffer.lock() {
            buffer.clear();
        }
    }

    pub fn offer(&self, data: &[i16]) {
        if !self.enabled.load(Ordering::Relaxed) {
            return;
        }
        if let Ok(mut buffer) = self.buffer.lock() {
            buffer.extend_from_slice(data);
        }
    }

    pub fn offer_f32(&self, data: &[f32]) {
        if !self.enabled.load(Ordering::Relaxed) {
            return;
        }
        if let Ok(mut buffer) = self.buffer.lock() {
            buffer.extend(data.iter().map(|&s| (s * i16::MAX as f32) as i16));
        }
    }

    pub fn take(&self) -> Vec<i16> {
        self.buffer
            .lock()
            .map(|mut buffer| std::mem::take(&mut *buffer))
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
        tap.enable();
        tap.offer(&[1, 2]);
        assert_eq!(tap.take(), vec![1, 2]);
        tap.offer(&[3]);
        tap.disable();
        assert!(tap.take().is_empty());
    }

    #[test]
    fn offer_f32_converts_like_the_wav_writer() {
        let tap = PreviewTap::default();
        tap.enable();
        tap.offer_f32(&[1.0, -1.0]);
        assert_eq!(tap.take(), vec![i16::MAX, -i16::MAX]);
    }
}

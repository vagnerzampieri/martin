//! Mixes the microphone and system audio for the preview, without letting a
//! stalled source freeze the other.

use std::collections::VecDeque;

/// Interleaved i16 queues for the two sources. `lag_limit` is how many
/// samples one source may run ahead before its excess is drained alone.
pub struct LiveMixer {
    mic: VecDeque<i16>,
    system: VecDeque<i16>,
    lag_limit: usize,
    with_system: bool,
}

impl LiveMixer {
    pub fn new(lag_limit: usize, with_system: bool) -> Self {
        Self {
            mic: VecDeque::new(),
            system: VecDeque::new(),
            lag_limit,
            with_system,
        }
    }

    pub fn push_mic(&mut self, samples: &[i16]) {
        self.mic.extend(samples);
    }

    pub fn push_system(&mut self, samples: &[i16]) {
        if self.with_system {
            self.system.extend(samples);
        }
    }

    pub fn drain(&mut self) -> Vec<i16> {
        if !self.with_system {
            return self.mic.drain(..).collect();
        }
        let mut out = self.drain_excess();
        let common = self.mic.len().min(self.system.len());
        out.extend(
            self.mic
                .drain(..common)
                .zip(self.system.drain(..common))
                .map(|(m, s)| (m as i32 + s as i32).clamp(i16::MIN as i32, i16::MAX as i32) as i16),
        );
        out
    }

    /// The part of the longer queue that runs ahead of the other by more
    /// than the limit: the other source stalled, so it plays alone.
    fn drain_excess(&mut self) -> Vec<i16> {
        let (longer, shorter) = if self.mic.len() >= self.system.len() {
            (&mut self.mic, &self.system)
        } else {
            (&mut self.system, &self.mic)
        };
        let excess = (longer.len() - shorter.len()).saturating_sub(self.lag_limit);
        longer.drain(..excess).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixes_the_common_prefix() {
        let mut mixer = LiveMixer::new(100, true);
        mixer.push_mic(&[1, 2, 3]);
        mixer.push_system(&[10, 20]);
        assert_eq!(mixer.drain(), vec![11, 22]);
        mixer.push_system(&[30]);
        assert_eq!(mixer.drain(), vec![33]);
    }

    #[test]
    fn clamps_the_sum() {
        let mut mixer = LiveMixer::new(100, true);
        mixer.push_mic(&[i16::MAX]);
        mixer.push_system(&[1]);
        assert_eq!(mixer.drain(), vec![i16::MAX]);
    }

    #[test]
    fn drains_a_lagging_source_beyond_the_limit() {
        let mut mixer = LiveMixer::new(4, true);
        let mic: Vec<i16> = (1..=10).collect();
        mixer.push_mic(&mic);
        assert_eq!(mixer.drain(), vec![1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn mic_only_drains_everything() {
        let mut mixer = LiveMixer::new(4, false);
        mixer.push_mic(&[5, 6]);
        mixer.push_system(&[100]);
        assert_eq!(mixer.drain(), vec![5, 6]);
    }
}

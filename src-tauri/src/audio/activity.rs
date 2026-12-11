//! How loud each track of a recording was, every 100 ms: enough to tell
//! later which source was speaking during a transcribed segment.

/// Length of one frame of activity.
pub const FRAME_MS: i64 = 100;
const FRAMES_PER_SECOND: u32 = 10;
/// Levels are stored as RMS × 10 000 in a `u16`: fine enough to compare
/// against a speech threshold of 0.005 (level 50), two bytes per track.
const LEVEL_SCALE: f32 = 10_000.0;
const BYTES_PER_FRAME: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameLevels {
    pub mic: u16,
    pub system: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpeakerActivity {
    frames: Vec<FrameLevels>,
}

impl SpeakerActivity {
    pub fn new(frames: Vec<FrameLevels>) -> Self {
        Self { frames }
    }

    pub fn frames(&self) -> &[FrameLevels] {
        &self.frames
    }

    /// Mic level then system level, each a little-endian `u16`, per frame.
    pub fn to_blob(&self) -> Vec<u8> {
        self.frames
            .iter()
            .flat_map(|f| {
                let [m0, m1] = f.mic.to_le_bytes();
                let [s0, s1] = f.system.to_le_bytes();
                [m0, m1, s0, s1]
            })
            .collect()
    }

    pub fn from_blob(blob: &[u8]) -> Result<Self, String> {
        let (frames, rest) = blob.as_chunks::<BYTES_PER_FRAME>();
        if !rest.is_empty() {
            return Err(format!(
                "Speaker activity of {} bytes is not whole frames",
                blob.len()
            ));
        }
        let frames = frames
            .iter()
            .map(|[m0, m1, s0, s1]| FrameLevels {
                mic: u16::from_le_bytes([*m0, *m1]),
                system: u16::from_le_bytes([*s0, *s1]),
            })
            .collect();
        Ok(Self { frames })
    }
}

/// The stored level of an RMS value of samples normalized to [-1, 1].
pub fn level(rms: f32) -> u16 {
    (rms * LEVEL_SCALE).round().clamp(0.0, u16::MAX as f32) as u16
}

/// Sums the squares of each track's samples and closes a frame every
/// 100 ms of interleaved samples.
pub struct ActivityMeter {
    samples_per_frame: usize,
    count: usize,
    mic_squares: f64,
    system_squares: f64,
    frames: Vec<FrameLevels>,
}

impl ActivityMeter {
    pub fn new(sample_rate: u32, channels: u16) -> Self {
        let per_frame = (sample_rate / FRAMES_PER_SECOND) as usize * channels as usize;
        Self {
            samples_per_frame: per_frame.max(1),
            count: 0,
            mic_squares: 0.0,
            system_squares: 0.0,
            frames: Vec::new(),
        }
    }

    pub fn push(&mut self, mic: i16, system: i16) {
        self.mic_squares += normalized(mic).powi(2);
        self.system_squares += normalized(system).powi(2);
        self.count += 1;
        if self.count == self.samples_per_frame {
            self.close_frame();
        }
    }

    pub fn finish(mut self) -> SpeakerActivity {
        if self.count > 0 {
            self.close_frame();
        }
        SpeakerActivity::new(self.frames)
    }

    fn close_frame(&mut self) {
        let rms = |squares: f64| (squares / self.count as f64).sqrt() as f32;
        self.frames.push(FrameLevels {
            mic: level(rms(self.mic_squares)),
            system: level(rms(self.system_squares)),
        });
        self.count = 0;
        self.mic_squares = 0.0;
        self.system_squares = 0.0;
    }
}

fn normalized(sample: i16) -> f64 {
    sample as f64 / i16::MAX as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meter_reports_one_frame_per_100_ms() {
        let mut meter = ActivityMeter::new(1000, 1);
        for _ in 0..250 {
            meter.push(0, 0);
        }
        assert_eq!(meter.finish().frames().len(), 3);
    }

    #[test]
    fn meter_measures_rms_per_track() {
        let mut meter = ActivityMeter::new(1000, 1);
        for _ in 0..100 {
            meter.push(16384, 0);
        }
        let activity = meter.finish();
        assert_eq!(
            activity.frames(),
            &[FrameLevels {
                mic: 5000,
                system: 0
            }]
        );
    }

    #[test]
    fn meter_counts_every_channel_in_a_frame() {
        let mut meter = ActivityMeter::new(1000, 2);
        for _ in 0..200 {
            meter.push(0, 0);
        }
        assert_eq!(meter.finish().frames().len(), 1);
    }

    #[test]
    fn levels_are_clamped_to_u16() {
        assert_eq!(level(10.0), u16::MAX);
        assert_eq!(level(0.005), 50);
    }

    #[test]
    fn blob_is_four_little_endian_bytes_per_frame() {
        let activity = SpeakerActivity::new(vec![FrameLevels {
            mic: 1,
            system: 258,
        }]);
        assert_eq!(activity.to_blob(), vec![1, 0, 2, 1]);
    }

    #[test]
    fn blob_round_trips() {
        let activity = SpeakerActivity::new(vec![
            FrameLevels { mic: 7, system: 0 },
            FrameLevels {
                mic: 0,
                system: u16::MAX,
            },
        ]);
        assert_eq!(
            SpeakerActivity::from_blob(&activity.to_blob()),
            Ok(activity)
        );
    }

    #[test]
    fn blob_of_odd_length_is_rejected() {
        assert!(SpeakerActivity::from_blob(&[1, 2, 3]).is_err());
    }
}

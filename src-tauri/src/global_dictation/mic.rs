use std::sync::{Arc, Mutex};

use cpal::Stream;

use super::error::DictationError;
use crate::audio::mic_input::{MicInput, MicSamples};
use crate::dictation::convert_to_mono_16k;

type SharedSamples = Arc<Mutex<Vec<f32>>>;

pub struct MicCapture {
    stream: Stream,
    samples: SharedSamples,
    channels: u16,
    source_rate: u32,
}

// SAFETY: MicCapture contains cpal::Stream which is !Send.
// The stream is only touched from the global dictation service thread, same pattern as DictationSession.
unsafe impl Send for MicCapture {}

impl MicCapture {
    pub fn start() -> Result<Self, DictationError> {
        let input = MicInput::open_default()?;
        let samples = SharedSamples::default();
        let sink = samples.clone();
        let stream = input.start(
            move |data| append(&sink, data),
            |err| log::error!("Global dictation stream error: {}", err),
        )?;
        Ok(Self {
            stream,
            samples,
            channels: input.channels(),
            source_rate: input.sample_rate(),
        })
    }

    /// Drops the stream (releasing the microphone) and returns mono 16 kHz samples.
    pub fn stop(self) -> Vec<f32> {
        let Self {
            stream,
            samples,
            channels,
            source_rate,
        } = self;
        drop(stream);
        convert_to_mono_16k(&take_samples(&samples), channels, source_rate)
    }
}

/// A five-minute capture is ~115 MB at 48 kHz stereo; cloning would double it.
fn take_samples(samples: &SharedSamples) -> Vec<f32> {
    samples
        .lock()
        .map(|mut s| std::mem::take(&mut *s))
        .unwrap_or_default()
}

fn append(samples: &SharedSamples, incoming: MicSamples<'_>) {
    if let Ok(mut buf) = samples.lock() {
        buf.extend(incoming.iter_f32());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taking_the_samples_moves_them_out_without_a_copy() {
        let samples = SharedSamples::default();
        append(&samples, MicSamples::F32(&[0.1, 0.2]));
        assert_eq!(take_samples(&samples), vec![0.1, 0.2]);
        assert!(samples.lock().unwrap().is_empty());
    }
}

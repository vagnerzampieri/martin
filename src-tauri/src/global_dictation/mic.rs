use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, SampleFormat, Stream, StreamConfig};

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
    pub fn start() -> Result<Self, String> {
        let device = cpal::default_host()
            .default_input_device()
            .ok_or("No input device available")?;
        let config = device
            .default_input_config()
            .map_err(|e| format!("Failed to get input config: {}", e))?;
        let samples = SharedSamples::default();
        let stream = build_stream(
            &device,
            config.sample_format(),
            &config.config(),
            samples.clone(),
        )?;
        stream
            .play()
            .map_err(|e| format!("Failed to play stream: {}", e))?;
        Ok(Self {
            stream,
            samples,
            channels: config.channels(),
            source_rate: config.sample_rate().0,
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

fn build_stream(
    device: &Device,
    format: SampleFormat,
    config: &StreamConfig,
    samples: SharedSamples,
) -> Result<Stream, String> {
    let on_error = |err| log::error!("Global dictation stream error: {}", err);
    let stream = match format {
        SampleFormat::I16 => device.build_input_stream(
            config,
            move |data: &[i16], _| append(&samples, i16_to_f32(data)),
            on_error,
            None,
        ),
        SampleFormat::F32 => device.build_input_stream(
            config,
            move |data: &[f32], _| append(&samples, data.iter().copied()),
            on_error,
            None,
        ),
        format => return Err(format!("Unsupported sample format: {:?}", format)),
    };
    stream.map_err(|e| format!("Failed to build input stream: {}", e))
}

fn append(samples: &SharedSamples, incoming: impl Iterator<Item = f32>) {
    if let Ok(mut buf) = samples.lock() {
        buf.extend(incoming);
    }
}

fn i16_to_f32(data: &[i16]) -> impl Iterator<Item = f32> + '_ {
    data.iter().map(|&s| s as f32 / i16::MAX as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taking_the_samples_moves_them_out_without_a_copy() {
        let samples = SharedSamples::default();
        append(&samples, [0.1, 0.2].into_iter());
        assert_eq!(take_samples(&samples), vec![0.1, 0.2]);
        assert!(samples.lock().unwrap().is_empty());
    }

    #[test]
    fn i16_samples_are_normalized_to_unit_range() {
        let out: Vec<f32> = i16_to_f32(&[0, i16::MAX, -i16::MAX]).collect();
        assert_eq!(out, vec![0.0, 1.0, -1.0]);
    }
}

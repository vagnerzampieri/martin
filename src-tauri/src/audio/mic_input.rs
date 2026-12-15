//! The default microphone, opened the same way by recordings, in-app
//! dictation and global dictation.

use std::fmt;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, SampleFormat, Stream, StreamError, SupportedStreamConfig};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MicError {
    NoDevice,
    Failed(String),
}

impl fmt::Display for MicError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoDevice => write!(f, "No input device available"),
            Self::Failed(detail) => write!(f, "{detail}"),
        }
    }
}

impl From<MicError> for String {
    fn from(error: MicError) -> Self {
        error.to_string()
    }
}

/// One callback's interleaved samples in the device's own type, so a path
/// that wants that type gets them unconverted.
#[derive(Clone, Copy)]
pub enum MicSamples<'a> {
    I16(&'a [i16]),
    F32(&'a [f32]),
}

impl<'a> MicSamples<'a> {
    fn len(&self) -> usize {
        match self {
            Self::I16(data) => data.len(),
            Self::F32(data) => data.len(),
        }
    }

    pub fn iter_f32(self) -> impl Iterator<Item = f32> + 'a {
        (0..self.len()).map(move |i| match self {
            Self::I16(data) => data[i] as f32 / i16::MAX as f32,
            Self::F32(data) => data[i],
        })
    }

    pub fn iter_i16(self) -> impl Iterator<Item = i16> + 'a {
        (0..self.len()).map(move |i| match self {
            Self::I16(data) => data[i],
            Self::F32(data) => (data[i] * i16::MAX as f32) as i16,
        })
    }
}

pub struct MicInput {
    device: Device,
    config: SupportedStreamConfig,
}

impl MicInput {
    pub fn open_default() -> Result<Self, MicError> {
        let device = cpal::default_host()
            .default_input_device()
            .ok_or(MicError::NoDevice)?;
        let config = device
            .default_input_config()
            .map_err(|e| MicError::Failed(format!("Failed to get input config: {}", e)))?;
        Ok(Self { device, config })
    }

    pub fn sample_rate(&self) -> u32 {
        self.config.sample_rate().0
    }

    pub fn channels(&self) -> u16 {
        self.config.channels()
    }

    /// Starts capturing. Dropping the stream releases the microphone.
    pub fn start(
        &self,
        mut on_samples: impl FnMut(MicSamples<'_>) + Send + 'static,
        on_error: impl FnMut(StreamError) + Send + 'static,
    ) -> Result<Stream, MicError> {
        let config = self.config.config();
        let stream = match self.config.sample_format() {
            SampleFormat::I16 => self.device.build_input_stream(
                &config,
                move |data: &[i16], _| on_samples(MicSamples::I16(data)),
                on_error,
                None,
            ),
            SampleFormat::F32 => self.device.build_input_stream(
                &config,
                move |data: &[f32], _| on_samples(MicSamples::F32(data)),
                on_error,
                None,
            ),
            format => {
                return Err(MicError::Failed(format!(
                    "Unsupported sample format: {:?}",
                    format
                )))
            }
        }
        .map_err(|e| MicError::Failed(format!("Failed to build input stream: {}", e)))?;
        stream
            .play()
            .map_err(|e| MicError::Failed(format!("Failed to play stream: {}", e)))?;
        Ok(stream)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn i16_samples_become_f32_in_unit_range() {
        let out: Vec<f32> = MicSamples::I16(&[0, i16::MAX, -i16::MAX])
            .iter_f32()
            .collect();
        assert_eq!(out, [0.0, 1.0, -1.0]);
    }

    #[test]
    fn f32_samples_become_i16_by_truncation() {
        let out: Vec<i16> = MicSamples::F32(&[0.0, 1.0, -1.0, 0.5]).iter_i16().collect();
        assert_eq!(out, [0, i16::MAX, -i16::MAX, 16383]);
    }

    #[test]
    fn samples_already_in_the_wanted_type_are_untouched() {
        let all: Vec<i16> = (i16::MIN..=i16::MAX).collect();
        let out: Vec<i16> = MicSamples::I16(&all).iter_i16().collect();
        assert_eq!(out, all);
        let floats = [0.123, -0.987];
        let out: Vec<f32> = MicSamples::F32(&floats).iter_f32().collect();
        assert_eq!(out, floats);
    }

    #[test]
    fn errors_read_as_before() {
        assert_eq!(MicError::NoDevice.to_string(), "No input device available");
        assert_eq!(MicError::Failed("x".into()).to_string(), "x");
    }
}

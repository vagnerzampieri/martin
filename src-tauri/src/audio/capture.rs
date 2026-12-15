use cpal::Stream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use super::activity::SpeakerActivity;
use super::mic_input::{MicInput, MicSamples};
use super::mix::mix_wav_files;
use super::preview_tap::PreviewTap;
use super::system::SystemAudio;
use super::wav_writer::{AudioWavWriter, WavWriterHandle};

pub struct StopResult {
    pub mic_path: PathBuf,
    pub system_path: PathBuf,
    pub output_path: PathBuf,
    pub system_audio: Option<SystemAudio>,
}

/// A finished recording: the mixed (or mic-only) WAV and, when both tracks
/// were mixed, how loud each one was over time.
pub struct FinalizedRecording {
    pub path: PathBuf,
    pub activity: Option<SpeakerActivity>,
}

/// Heavy phase of stopping: waits for the system audio capture to finish its
/// file and mixes the WAV files. Safe to call from any thread (all fields are Send).
pub fn finalize_recording(mut result: StopResult) -> Result<FinalizedRecording, String> {
    if let Some(system_audio) = result.system_audio.take() {
        system_audio.wait();
    }

    let mut activity = None;
    if result.system_path.exists() {
        match mix_wav_files(&result.mic_path, &result.system_path, &result.output_path) {
            Ok(measured) => {
                activity = Some(measured);
                if let Err(e) = std::fs::remove_file(&result.mic_path) {
                    log::warn!(
                        "failed to remove temp mic file {:?}: {}",
                        result.mic_path,
                        e
                    );
                }
            }
            Err(e) => {
                // Mix failed (format mismatch, corrupt system audio) — fall back to mic-only
                log::warn!("mix failed ({}), using mic-only recording", e);
                std::fs::rename(&result.mic_path, &result.output_path)
                    .map_err(|e| format!("Failed to rename mic recording: {}", e))?;
            }
        }
        if let Err(e) = std::fs::remove_file(&result.system_path) {
            log::warn!(
                "failed to remove temp system file {:?}: {}",
                result.system_path,
                e
            );
        }
    } else {
        std::fs::rename(&result.mic_path, &result.output_path)
            .map_err(|e| format!("Failed to rename mic recording: {}", e))?;
    }

    Ok(FinalizedRecording {
        path: result.output_path,
        activity,
    })
}

pub struct AudioCapture {
    output_path: PathBuf,
    mic_path: PathBuf,
    system_path: PathBuf,
    streams: Vec<Stream>,
    wav_writer: Option<AudioWavWriter>,
    system_audio: Option<SystemAudio>,
    write_error: Arc<AtomicBool>,
    preview_tap: PreviewTap,
    sample_rate: u32,
    channels: u16,
}

/// What the microphone callback writes to.
struct StreamSinks {
    writer: WavWriterHandle,
    error_flag: Arc<AtomicBool>,
    tap: PreviewTap,
}

impl StreamSinks {
    /// After the first write error the recording is already broken, so the
    /// rest is ignored and the stop reports it.
    fn write(&self, samples: MicSamples<'_>) {
        if self.error_flag.load(Ordering::Acquire) {
            return;
        }
        if self.write_wav(samples).is_err() {
            self.error_flag.store(true, Ordering::Release);
            return;
        }
        match samples {
            MicSamples::I16(data) => self.tap.offer(data),
            MicSamples::F32(data) => self.tap.offer_f32(data),
        }
    }

    fn write_wav(&self, samples: MicSamples<'_>) -> Result<(), ()> {
        let mut guard = self.writer.lock().map_err(|_| ())?;
        if let Some(writer) = guard.as_mut() {
            for sample in samples.iter_i16() {
                writer.write_sample(sample).map_err(|_| ())?;
            }
        }
        Ok(())
    }
}

impl AudioCapture {
    pub fn new(output_path: PathBuf) -> Self {
        let mic_path = output_path.with_extension("mic.wav");
        let system_path = output_path.with_extension("sys.wav");
        Self {
            output_path,
            mic_path,
            system_path,
            streams: Vec::new(),
            wav_writer: None,
            system_audio: None,
            write_error: Arc::new(AtomicBool::new(false)),
            preview_tap: PreviewTap::default(),
            sample_rate: 0,
            channels: 0,
        }
    }

    pub fn preview_tap(&self) -> PreviewTap {
        self.preview_tap.clone()
    }

    /// Sample rate and channel count of both sources, once started.
    pub fn format(&self) -> (u32, u16) {
        (self.sample_rate, self.channels)
    }

    /// The system audio file, when its capture started.
    pub fn system_audio_path(&self) -> Option<PathBuf> {
        self.system_audio.as_ref().map(|_| self.system_path.clone())
    }

    pub fn start(&mut self) -> Result<(), String> {
        let mic = MicInput::open_default()?;
        let sample_rate = mic.sample_rate();
        let channels = mic.channels();
        self.sample_rate = sample_rate;
        self.channels = channels;

        let wav_writer = AudioWavWriter::new(&self.mic_path, sample_rate, channels)?;

        let sinks = StreamSinks {
            writer: wav_writer.writer_handle(),
            error_flag: self.write_error.clone(),
            tap: self.preview_tap.clone(),
        };
        let stream_error_flag = self.write_error.clone();
        let mic_stream = mic.start(
            move |samples| sinks.write(samples),
            move |err| {
                log::error!("Audio stream error: {}", err);
                stream_error_flag.store(true, Ordering::Release);
            },
        )?;
        self.streams.push(mic_stream);
        self.wav_writer = Some(wav_writer);

        // System audio is best-effort: without it the recording is mic-only.
        match SystemAudio::start(&self.system_path, sample_rate, channels) {
            Some(system_audio) => self.system_audio = Some(system_audio),
            None => {
                log::warn!("system audio capture unavailable, recording mic only");
            }
        }

        Ok(())
    }

    /// Fast phase: stops audio streams and asks the system audio capture to finish.
    /// Returns a StopResult that can be finalized on a background thread.
    pub fn stop_streams(&mut self) -> Result<StopResult, String> {
        self.streams.clear();
        if let Some(writer) = self.wav_writer.take() {
            writer.finalize()?;
        }

        if let Some(system_audio) = self.system_audio.as_mut() {
            system_audio.request_stop();
        }

        if self.write_error.load(Ordering::Acquire) {
            return Err("Audio recording encountered write errors. The recording may be incomplete or corrupted.".to_string());
        }

        Ok(StopResult {
            mic_path: self.mic_path.clone(),
            system_path: self.system_path.clone(),
            output_path: self.output_path.clone(),
            system_audio: self.system_audio.take(),
        })
    }
}

#[cfg(test)]
mod sink_tests {
    use super::*;

    /// What ends up in the WAV and in an enabled tap.
    fn written_by(name: &str, samples: MicSamples<'_>) -> (Vec<i16>, Vec<i16>) {
        let path =
            std::env::temp_dir().join(format!("martin_sink_{}_{}.wav", name, std::process::id()));
        let wav = AudioWavWriter::new(&path, 16_000, 1).unwrap();
        let tap = PreviewTap::default();
        tap.enable();
        let sinks = StreamSinks {
            writer: wav.writer_handle(),
            error_flag: Arc::default(),
            tap: tap.clone(),
        };
        sinks.write(samples);
        wav.finalize().unwrap();
        let stored = hound::WavReader::open(&path)
            .unwrap()
            .into_samples::<i16>()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        std::fs::remove_file(&path).unwrap();
        (stored, tap.take())
    }

    #[test]
    fn i16_samples_reach_the_file_and_the_tap_untouched() {
        let data = [0, 1, -1, 12_345, i16::MAX, i16::MIN];
        let (stored, tapped) = written_by("i16", MicSamples::I16(&data));
        assert_eq!(stored, data);
        assert_eq!(tapped, data);
    }

    #[test]
    fn f32_samples_reach_the_file_and_the_tap_as_i16() {
        let (stored, tapped) = written_by("f32", MicSamples::F32(&[0.0, 0.5, -1.0]));
        assert_eq!(stored, [0, 16_383, -i16::MAX]);
        assert_eq!(tapped, stored);
    }

    #[test]
    fn nothing_is_written_after_an_error() {
        let tap = PreviewTap::default();
        tap.enable();
        let sinks = StreamSinks {
            writer: Arc::default(),
            error_flag: Arc::new(AtomicBool::new(true)),
            tap: tap.clone(),
        };
        sinks.write(MicSamples::I16(&[1, 2]));
        assert!(tap.take().is_empty());
    }
}

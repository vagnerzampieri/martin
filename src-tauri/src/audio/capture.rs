use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, SampleFormat, Stream, StreamConfig};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use super::activity::SpeakerActivity;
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
        let host = cpal::default_host();

        let mic_device = host
            .default_input_device()
            .ok_or("No input device available")?;

        let mic_config = mic_device
            .default_input_config()
            .map_err(|e| format!("Failed to get input config: {}", e))?;

        let sample_rate = mic_config.sample_rate().0;
        let channels = mic_config.channels();
        self.sample_rate = sample_rate;
        self.channels = channels;

        let wav_writer = AudioWavWriter::new(&self.mic_path, sample_rate, channels)?;

        let mic_stream = Self::build_input_stream(
            &mic_device,
            &mic_config.clone().into(),
            mic_config.sample_format(),
            StreamSinks {
                writer: wav_writer.writer_handle(),
                error_flag: self.write_error.clone(),
                tap: self.preview_tap.clone(),
            },
        )?;
        mic_stream
            .play()
            .map_err(|e| format!("Failed to play mic stream: {}", e))?;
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

    fn build_input_stream(
        device: &Device,
        config: &StreamConfig,
        sample_format: SampleFormat,
        sinks: StreamSinks,
    ) -> Result<Stream, String> {
        let StreamSinks {
            writer,
            error_flag,
            tap,
        } = sinks;
        let tap_i16 = tap.clone();
        let tap_f32 = tap;
        let stream_error_flag = error_flag.clone();
        let err_callback = move |err: cpal::StreamError| {
            log::error!("Audio stream error: {}", err);
            stream_error_flag.store(true, Ordering::Release);
        };

        match sample_format {
            SampleFormat::I16 => device
                .build_input_stream(
                    config,
                    move |data: &[i16], _| {
                        if error_flag.load(Ordering::Acquire) {
                            return;
                        }
                        let Ok(mut guard) = writer.lock() else {
                            error_flag.store(true, Ordering::Release);
                            return;
                        };
                        if let Some(ref mut w) = *guard {
                            for &sample in data {
                                if w.write_sample(sample).is_err() {
                                    error_flag.store(true, Ordering::Release);
                                    return;
                                }
                            }
                        }
                        tap_i16.offer(data);
                    },
                    err_callback,
                    None,
                )
                .map_err(|e| format!("Failed to build input stream: {}", e)),
            SampleFormat::F32 => device
                .build_input_stream(
                    config,
                    move |data: &[f32], _| {
                        if error_flag.load(Ordering::Acquire) {
                            return;
                        }
                        let Ok(mut guard) = writer.lock() else {
                            error_flag.store(true, Ordering::Release);
                            return;
                        };
                        if let Some(ref mut w) = *guard {
                            for &sample in data {
                                let sample_i16 = (sample * i16::MAX as f32) as i16;
                                if w.write_sample(sample_i16).is_err() {
                                    error_flag.store(true, Ordering::Release);
                                    return;
                                }
                            }
                        }
                        tap_f32.offer_f32(data);
                    },
                    err_callback,
                    None,
                )
                .map_err(|e| format!("Failed to build input stream: {}", e)),
            format => Err(format!("Unsupported sample format: {:?}", format)),
        }
    }
}

//! Optional live transcript shown while a recording runs. It reads the
//! microphone through a tap and the system audio from the growing
//! `pw-record` file, and never stores anything.

pub mod mixer;
pub mod pipeline;
pub mod system_tail;
pub mod window;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use crate::audio::preview_tap::PreviewTap;
use pipeline::{PassResult, PipelineConfig, PreviewEvent, PreviewPipeline};

const POLL_INTERVAL: Duration = Duration::from_millis(500);

pub type PassRunner = Box<dyn FnMut(&[f32]) -> PassResult + Send>;
pub type EventSink = Box<dyn FnMut(PreviewEvent) + Send>;

/// The preview's worker thread, polling every 500 ms until stopped.
pub struct LivePreview {
    running: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    tap: PreviewTap,
    tap_generation: u64,
}

impl LivePreview {
    pub fn start(config: PipelineConfig, mut run_pass: PassRunner, mut emit: EventSink) -> Self {
        let tap = config.tap.clone();
        let tap_generation = tap.enable();
        let running = Arc::new(AtomicBool::new(true));
        let worker_running = running.clone();
        let mut pipeline = PreviewPipeline::new(config);
        let worker = std::thread::spawn(move || loop {
            std::thread::park_timeout(POLL_INTERVAL);
            if !worker_running.load(Ordering::Acquire) {
                break;
            }
            pipeline.tick(&mut *run_pass, &mut *emit);
        });
        Self {
            running,
            worker: Some(worker),
            tap,
            tap_generation,
        }
    }

    /// Returns once the worker has exited, so no event follows it.
    pub fn stop_and_join(mut self) {
        self.running.store(false, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            if worker.join().is_err() {
                log::error!("live preview worker panicked");
            }
        }
        self.tap.disable(self.tap_generation);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::preview_tap::PreviewTap;
    use pipeline::{PassResult, PipelineConfig, PreviewEvent};
    use std::sync::{Arc, Mutex};

    #[test]
    fn stop_and_join_emits_nothing_afterwards() {
        let tap = PreviewTap::default();
        let events: Arc<Mutex<Vec<PreviewEvent>>> = Arc::default();
        let sink = events.clone();
        let preview = LivePreview::start(
            PipelineConfig {
                tap: tap.clone(),
                system: None,
                sample_rate: 16000,
                channels: 1,
            },
            Box::new(|_samples: &[f32]| PassResult::Text("oi".to_string())),
            Box::new(move |event| sink.lock().unwrap().push(event)),
        );
        tap.offer(&vec![8000; 3 * 16000]);
        preview.stop_and_join();
        let after_stop = events.lock().unwrap().len();
        tap.offer(&vec![8000; 3 * 16000]);
        std::thread::sleep(std::time::Duration::from_millis(600));
        assert_eq!(events.lock().unwrap().len(), after_stop);
    }

    #[test]
    fn restarting_while_the_old_worker_finishes_a_pass_keeps_the_mic() {
        use std::sync::atomic::AtomicUsize;
        use std::sync::mpsc;

        let tap = PreviewTap::default();
        let config = |tap: &PreviewTap| PipelineConfig {
            tap: tap.clone(),
            system: None,
            sample_rate: 16000,
            channels: 1,
        };
        let (in_pass, pass_started) = mpsc::channel();
        let old = LivePreview::start(
            config(&tap),
            Box::new(move |_samples: &[f32]| {
                let _ = in_pass.send(());
                std::thread::sleep(std::time::Duration::from_millis(1000));
                PassResult::Text("a".to_string())
            }),
            Box::new(|_| {}),
        );
        tap.offer(&vec![8000; 3 * 16000]);
        pass_started.recv().unwrap();

        let stopping = std::thread::spawn(move || old.stop_and_join());
        let heard = Arc::new(AtomicUsize::new(0));
        let heard_by_runner = heard.clone();
        let new = LivePreview::start(
            config(&tap),
            Box::new(move |samples: &[f32]| {
                heard_by_runner.store(samples.len(), std::sync::atomic::Ordering::SeqCst);
                PassResult::Text("b".to_string())
            }),
            Box::new(|_| {}),
        );
        stopping.join().unwrap();

        tap.offer(&vec![8000; 3 * 16000]);
        std::thread::sleep(std::time::Duration::from_millis(1200));
        new.stop_and_join();
        assert!(heard.load(std::sync::atomic::Ordering::SeqCst) > 0);
    }
}

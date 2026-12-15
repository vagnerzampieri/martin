use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use super::clipboard::{deliver, Clipboard, Delivery, PasteKey, PendingRestore, RESTORE_DELAY_MS};
use super::error::{CopyReason, DictationError};
use super::hotkey::HotkeyEvent;
use super::mic::MicCapture;
use super::push_to_talk::{should_transcribe, Action, Phase, PushToTalk};
use super::StatePayload;

/// A Released event can get lost (portal hiccup, focus change). Past this
/// hold the capture is treated as released, so the mic never stays open.
pub const MAX_HOLD_MS: u64 = 300_000;

/// Source of mono 16 kHz samples, started on press and stopped on release.
pub trait Recorder {
    fn start(&mut self) -> Result<(), DictationError>;
    fn stop(&mut self) -> Vec<f32>;
}

#[derive(Default)]
pub struct MicRecorder {
    capture: Option<MicCapture>,
}

impl Recorder for MicRecorder {
    fn start(&mut self) -> Result<(), DictationError> {
        self.capture = Some(MicCapture::start()?);
        Ok(())
    }

    fn stop(&mut self) -> Vec<f32> {
        self.capture
            .take()
            .map(MicCapture::stop)
            .unwrap_or_default()
    }
}

pub struct DictatedText {
    pub text: String,
    /// An app job held the transcriber at release. The focused window may
    /// have changed meanwhile, so the text is only copied, never pasted.
    pub waited: bool,
}

/// Waiting for an app job to give the model back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelWait {
    Started,
    Ended,
}

pub type Transcribe =
    Box<dyn Fn(&[f32], &dyn Fn(ModelWait)) -> Result<DictatedText, DictationError> + Send>;

/// Starts loading the model and returns at once.
pub type WarmModel = Box<dyn Fn() + Send>;

/// What the service needs from the shared Whisper model.
pub struct ModelHooks {
    pub warm: WarmModel,
    pub transcribe: Transcribe,
}

pub struct Deps {
    /// UI language of the messages shown to the user.
    pub language: String,
    pub recorder: Box<dyn Recorder + Send>,
    pub warm_model: WarmModel,
    pub transcribe: Transcribe,
    pub clipboard: Box<dyn Clipboard + Send>,
    pub paste_key: Option<Box<dyn PasteKey + Send>>,
    pub emit: Box<dyn Fn(StatePayload) + Send>,
    pub notify: Box<dyn Fn(&str) + Send>,
    pub now_ms: Box<dyn Fn() -> u64 + Send>,
    pub wait: Box<dyn Fn(u64) + Send>,
}

/// The clipboard from before a paste, to be given back at `due_at`.
struct ScheduledRestore {
    due_at: u64,
    pending: PendingRestore,
}

/// Runs until the hotkey channel closes. Transcription happens on this
/// thread, so events queued meanwhile are drained and dropped before the
/// text is delivered. A clipboard restore never blocks it: it waits in
/// `restore` while the next press is already served.
pub fn run(rx: Receiver<HotkeyEvent>, mut deps: Deps) {
    let mut ptt = PushToTalk::new();
    let mut pressed_at = 0;
    let mut start_failed = false;
    let mut restore = None;
    while let Some(event) = next_event(
        &rx,
        &mut deps,
        recording_since(&ptt, pressed_at),
        &mut restore,
    ) {
        if start_failed {
            // Auto-repeat keeps sending Pressed while the key is held; don't retry the mic.
            start_failed = event != HotkeyEvent::Released;
            continue;
        }
        let action = match event {
            HotkeyEvent::Pressed => ptt.on_press(),
            HotkeyEvent::Released => ptt.on_release(),
        };
        match action {
            Action::StartCapture => {
                pressed_at = (deps.now_ms)();
                start_failed = !start_capture(&mut deps);
                if start_failed {
                    ptt.on_transcription_done();
                }
            }
            Action::StopAndTranscribe => {
                finish_capture(&mut deps, &rx, pressed_at, &mut restore);
                ptt.on_transcription_done();
            }
            Action::Ignore => {}
        }
    }
    // Before the restore, which can wait: an off switch closes the mic now.
    deps.recorder.stop();
    finish_restore(&mut deps, &mut restore);
}

fn restore_if_due(deps: &mut Deps, restore: &mut Option<ScheduledRestore>) {
    let now = (deps.now_ms)();
    if let Some(due) = restore.take_if(|r| now >= r.due_at) {
        due.pending.restore(&mut *deps.clipboard);
    }
}

/// For when the next step can't leave it pending: waits what is left of the
/// delay, then restores.
fn finish_restore(deps: &mut Deps, restore: &mut Option<ScheduledRestore>) {
    let Some(ScheduledRestore { due_at, pending }) = restore.take() else {
        return;
    };
    let left = due_at.saturating_sub((deps.now_ms)());
    if left > 0 {
        (deps.wait)(left);
    }
    pending.restore(&mut *deps.clipboard);
}

fn recording_since(ptt: &PushToTalk, pressed_at: u64) -> Option<u64> {
    (ptt.phase() == Phase::Recording).then_some(pressed_at)
}

/// Wakes up while recording, so the hold cap is enforced, and while a
/// restore is pending, even when no event arrives; the deps clock decides,
/// so tests control it.
const CHECK_INTERVAL: Duration = Duration::from_millis(100);

/// `None` once the channel closes. While recording, a hold past
/// `MAX_HOLD_MS` yields a synthetic `Released`.
fn next_event(
    rx: &Receiver<HotkeyEvent>,
    deps: &mut Deps,
    recording_since: Option<u64>,
    restore: &mut Option<ScheduledRestore>,
) -> Option<HotkeyEvent> {
    loop {
        restore_if_due(deps, restore);
        if recording_since.is_none() && restore.is_none() {
            return rx.recv().ok();
        }
        let received = rx.recv_timeout(CHECK_INTERVAL);
        let held_too_long = recording_since
            .is_some_and(|pressed_at| (deps.now_ms)().saturating_sub(pressed_at) >= MAX_HOLD_MS);
        if held_too_long {
            return Some(HotkeyEvent::Released);
        }
        match received {
            Ok(event) => return Some(event),
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return None,
        }
    }
}

fn finish_capture(
    deps: &mut Deps,
    rx: &Receiver<HotkeyEvent>,
    pressed_at: u64,
    restore: &mut Option<ScheduledRestore>,
) {
    let released_at = (deps.now_ms)();
    let held_ms = released_at.saturating_sub(pressed_at);
    let transcribed = stop_and_transcribe(deps, held_ms);
    let transcribe_ms = (deps.now_ms)().saturating_sub(released_at);
    // Drained before delivering: events queued during transcription are
    // stale, but a press after the text appears is the next dictation and
    // must not be lost.
    while rx.try_recv().is_ok() {}
    match transcribed {
        Some(Ok(dictated)) => {
            let timing = CycleTiming {
                held_ms,
                transcribe_ms,
                released_at,
            };
            // Or this delivery would take the last dictated text for the
            // user's own clipboard.
            finish_restore(deps, restore);
            *restore = deliver_text(deps, &dictated, timing);
        }
        Some(Err(error)) => {
            log::error!(
                "global dictation held={}ms transcribe={}ms outcome=failed: {}",
                held_ms,
                transcribe_ms,
                error
            );
            emit_error(deps, &error)
        }
        None => {}
    }
    emit_state(deps, "idle", None);
}

fn emit_state(deps: &Deps, state: &'static str, message: Option<String>) {
    (deps.emit)(StatePayload { state, message });
}

fn emit_error(deps: &Deps, error: &DictationError) {
    emit_state(deps, "error", Some(error.message(&deps.language)));
}

fn start_capture(deps: &mut Deps) -> bool {
    match deps.recorder.start() {
        Ok(()) => {
            // After the mic, so the load never delays the start of the speech.
            (deps.warm_model)();
            emit_state(deps, "recording", None);
            true
        }
        Err(error) => {
            log::error!("global dictation: mic start failed: {error}");
            emit_error(deps, &error);
            emit_state(deps, "idle", None);
            false
        }
    }
}

/// `None` when the capture is too short or silent to be worth transcribing.
fn stop_and_transcribe(
    deps: &mut Deps,
    held_ms: u64,
) -> Option<Result<DictatedText, DictationError>> {
    let samples = deps.recorder.stop();
    if !should_transcribe(held_ms, &samples) {
        return None;
    }
    emit_state(deps, "transcribing", None);
    let on_wait = |wait| {
        let state = match wait {
            ModelWait::Started => "waiting",
            ModelWait::Ended => "transcribing",
        };
        emit_state(deps, state, None);
    };
    Some((deps.transcribe)(&samples, &on_wait))
}

/// When one push-to-talk happened, for its timing line.
struct CycleTiming {
    held_ms: u64,
    transcribe_ms: u64,
    released_at: u64,
}

/// `delivered_at` is when the text reached the user.
fn log_cycle(timing: &CycleTiming, delivered_at: u64, chars: usize, outcome: &str) {
    log::info!(
        "global dictation held={}ms transcribe={}ms total={}ms chars={} outcome={}",
        timing.held_ms,
        timing.transcribe_ms,
        delivered_at.saturating_sub(timing.released_at),
        chars,
        outcome
    );
}

/// Returns the restore that a paste leaves pending.
fn deliver_text(
    deps: &mut Deps,
    dictated: &DictatedText,
    timing: CycleTiming,
) -> Option<ScheduledRestore> {
    let text = dictated.text.trim();
    if text.is_empty() {
        log_cycle(&timing, (deps.now_ms)(), 0, "empty");
        return None;
    }
    let key = if dictated.waited {
        None
    } else {
        deps.paste_key.as_deref().map(|k| k as &dyn PasteKey)
    };
    let delivered = deliver(text, &mut *deps.clipboard, key);
    let outcome = match &delivered {
        Ok(Delivery::Pasted(_)) => "pasted",
        Ok(Delivery::CopiedOnly { .. }) => "copied",
        Err(_) => "failed",
    };
    let delivered_at = (deps.now_ms)();
    log_cycle(&timing, delivered_at, text.chars().count(), outcome);
    match delivered {
        Ok(Delivery::Pasted(pending)) => {
            return Some(ScheduledRestore {
                due_at: delivered_at + RESTORE_DELAY_MS,
                pending,
            })
        }
        Ok(Delivery::CopiedOnly { .. }) if dictated.waited => {
            notify_copied(deps, &CopyReason::WindowMayHaveChanged)
        }
        Ok(Delivery::CopiedOnly { reason }) => notify_copied(deps, &reason),
        Err(error) => {
            log::error!("global dictation: delivery failed: {error}");
            emit_error(deps, &error)
        }
    }
    None
}

fn notify_copied(deps: &Deps, reason: &CopyReason) {
    (deps.notify)(&reason.message(&deps.language));
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
    use std::sync::mpsc::{channel, Sender};
    use std::sync::{Arc, Mutex};

    use super::super::clipboard::fakes::{FakeClipboard, FakeKey};
    use super::*;

    struct FakeRecorder {
        starts: Arc<AtomicUsize>,
        fail_first: bool,
        samples: Vec<f32>,
        /// Like the real mic: open from a successful start until stop or drop.
        open: Arc<AtomicBool>,
    }

    impl Recorder for FakeRecorder {
        fn start(&mut self) -> Result<(), DictationError> {
            let n = self.starts.fetch_add(1, Ordering::SeqCst);
            if self.fail_first && n == 0 {
                return Err(DictationError::NoMicrophone);
            }
            self.open.store(true, Ordering::SeqCst);
            Ok(())
        }

        fn stop(&mut self) -> Vec<f32> {
            self.open.store(false, Ordering::SeqCst);
            self.samples.clone()
        }
    }

    impl Drop for FakeRecorder {
        fn drop(&mut self) {
            self.open.store(false, Ordering::SeqCst);
        }
    }

    fn assert_send<T: Send>() {}

    #[test]
    fn deps_can_move_to_the_service_thread() {
        assert_send::<Deps>();
    }

    struct Harness {
        tx: Option<Sender<HotkeyEvent>>,
        service: Option<std::thread::JoinHandle<()>>,
        starts: Arc<AtomicUsize>,
        transcribes: Arc<AtomicUsize>,
        notifies: Arc<AtomicUsize>,
        key_sends: Arc<AtomicUsize>,
        states: Arc<Mutex<Vec<&'static str>>>,
        clock: Arc<AtomicU64>,
        clipboard: FakeClipboard,
        mic_open: Arc<AtomicBool>,
        /// Whether the mic was already open, once per warm-up.
        warmups: Arc<Mutex<Vec<bool>>>,
    }

    struct Setup {
        text: &'static str,
        key_fail: Option<&'static str>,
        fail_first_start: bool,
        waited: bool,
        on_transcribe: Box<dyn Fn() + Send>,
        on_wait: Box<dyn Fn(u64) + Send>,
        samples: Vec<f32>,
        transcribe_error: Option<&'static str>,
    }

    impl Default for Setup {
        fn default() -> Self {
            Self {
                text: "olá mundo",
                key_fail: None,
                fail_first_start: false,
                waited: false,
                on_transcribe: Box::new(|| {}),
                on_wait: Box::new(|_| {}),
                samples: vec![0.5; 16000],
                transcribe_error: None,
            }
        }
    }

    fn harness(setup: Setup) -> Harness {
        let Setup {
            text,
            key_fail,
            fail_first_start,
            waited,
            on_transcribe,
            on_wait,
            samples,
            transcribe_error,
        } = setup;
        let (tx, rx) = channel();
        let starts = Arc::new(AtomicUsize::new(0));
        let transcribes = Arc::new(AtomicUsize::new(0));
        let notifies = Arc::new(AtomicUsize::new(0));
        let states = Arc::new(Mutex::new(Vec::new()));
        let clock = Arc::new(AtomicU64::new(0));
        let clipboard = FakeClipboard::default();
        let key_sends = Arc::new(AtomicUsize::new(0));
        let mic_open = Arc::new(AtomicBool::new(false));
        let warmups = Arc::new(Mutex::new(Vec::new()));
        let deps = Deps {
            language: "pt".to_string(),
            recorder: Box::new(FakeRecorder {
                starts: starts.clone(),
                fail_first: fail_first_start,
                samples,
                open: mic_open.clone(),
            }),
            warm_model: {
                let warmups = warmups.clone();
                let mic_open = mic_open.clone();
                Box::new(move || {
                    let open = mic_open.load(Ordering::SeqCst);
                    warmups.lock().unwrap().push(open);
                })
            },
            transcribe: {
                let n = transcribes.clone();
                Box::new(move |_, on_wait| {
                    n.fetch_add(1, Ordering::SeqCst);
                    if waited {
                        on_wait(ModelWait::Started);
                        on_wait(ModelWait::Ended);
                    }
                    on_transcribe();
                    if let Some(message) = transcribe_error {
                        return Err(DictationError::Transcription(message.to_string()));
                    }
                    Ok(DictatedText {
                        text: text.to_string(),
                        waited,
                    })
                })
            },
            clipboard: Box::new(clipboard.clone()),
            paste_key: Some(Box::new(FakeKey {
                fail: key_fail.map(String::from),
                sent: key_sends.clone(),
            })),
            emit: {
                let s = states.clone();
                Box::new(move |p| s.lock().unwrap().push(p.state))
            },
            notify: {
                let n = notifies.clone();
                Box::new(move |_| {
                    n.fetch_add(1, Ordering::SeqCst);
                })
            },
            now_ms: {
                let c = clock.clone();
                Box::new(move || c.load(Ordering::SeqCst))
            },
            wait: on_wait,
        };
        let service = Some(std::thread::spawn(move || run(rx, deps)));
        Harness {
            tx: Some(tx),
            service,
            starts,
            transcribes,
            notifies,
            key_sends,
            states,
            clock,
            clipboard,
            mic_open,
            warmups,
        }
    }

    impl Harness {
        fn send(&self, event: HotkeyEvent) {
            self.tx.as_ref().unwrap().send(event).unwrap();
        }

        fn wait_for_states(&self, count: usize) {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while self.states.lock().unwrap().len() < count {
                let states = self.states.lock().unwrap().clone();
                assert!(
                    std::time::Instant::now() < deadline,
                    "timed out waiting for {count} states, saw {states:?}"
                );
                std::thread::yield_now();
            }
        }

        /// Pressed (with key auto-repeat), held for `hold_ms`, then released.
        /// Waits for the service to react to the press so the fake clock
        /// advances between press and release.
        fn press_hold_release(&self, hold_ms: u64) {
            let before = self.states.lock().unwrap().len();
            self.send(HotkeyEvent::Pressed);
            for _ in 0..40 {
                self.send(HotkeyEvent::Pressed);
            }
            self.wait_for_states(before + 1);
            self.clock.fetch_add(hold_ms, Ordering::SeqCst);
            self.send(HotkeyEvent::Released);
        }

        fn finish(&mut self) {
            self.tx.take();
            self.service.take().unwrap().join().unwrap();
        }
    }

    #[test]
    fn press_hold_release_pastes_once() {
        let mut h = harness(Setup::default());
        h.press_hold_release(1000);
        h.finish();
        assert_eq!(h.starts.load(Ordering::SeqCst), 1);
        assert_eq!(h.transcribes.load(Ordering::SeqCst), 1);
        assert_eq!(h.clipboard.writes()[0], "olá mundo");
        assert_eq!(h.key_sends.load(Ordering::SeqCst), 1);
        assert_eq!(
            *h.states.lock().unwrap(),
            ["recording", "transcribing", "idle"]
        );
    }

    #[test]
    fn a_press_warms_the_model_once_with_the_mic_already_open() {
        let mut h = harness(Setup::default());
        h.press_hold_release(1000);
        h.finish();
        assert_eq!(*h.warmups.lock().unwrap(), [true]);
    }

    #[test]
    fn a_failed_mic_start_does_not_warm_the_model() {
        let mut h = harness(Setup {
            fail_first_start: true,
            ..Setup::default()
        });
        h.send(HotkeyEvent::Pressed);
        h.finish();
        assert!(h.warmups.lock().unwrap().is_empty());
    }

    /// Runs one press/hold/release (or a hold past the cap) and returns
    /// whether the mic was open once the service settled, before the
    /// channel closes and the recorder is dropped.
    fn mic_open_after(setup: Setup, hold_ms: Option<u64>, settled_states: usize) -> bool {
        let mut h = harness(setup);
        match hold_ms {
            Some(ms) => h.press_hold_release(ms),
            None => {
                h.send(HotkeyEvent::Pressed);
                h.wait_for_states(1);
                h.clock.fetch_add(MAX_HOLD_MS, Ordering::SeqCst);
            }
        }
        h.wait_for_states(settled_states);
        let open = h.mic_open.load(Ordering::SeqCst);
        h.finish();
        open
    }

    #[test]
    fn mic_is_closed_after_every_capture_outcome() {
        let silent = Setup {
            samples: vec![0.0; 16000],
            ..Default::default()
        };
        let failing = Setup {
            transcribe_error: Some("boom"),
            ..Default::default()
        };
        let no_mic = Setup {
            fail_first_start: true,
            ..Default::default()
        };
        let outcomes = [
            ("pasted", Setup::default(), Some(1000), 3),
            ("short tap", Setup::default(), Some(100), 2),
            ("silent", silent, Some(1000), 2),
            ("transcription error", failing, Some(1000), 4),
            ("hold cap", Setup::default(), None, 3),
            ("start failure", no_mic, Some(1000), 2),
        ];
        for (name, setup, hold_ms, settled) in outcomes {
            assert!(
                !mic_open_after(setup, hold_ms, settled),
                "mic left open: {name}"
            );
        }
    }

    #[test]
    fn mic_is_released_when_the_hotkey_channel_closes_mid_recording() {
        let mut h = harness(Setup::default());
        h.send(HotkeyEvent::Pressed);
        h.wait_for_states(1);
        assert!(h.mic_open.load(Ordering::SeqCst));
        h.finish();
        assert!(!h.mic_open.load(Ordering::SeqCst));
        assert_eq!(h.transcribes.load(Ordering::SeqCst), 0);
        assert!(h.clipboard.writes().is_empty());
    }

    #[test]
    fn silent_capture_is_not_transcribed() {
        let mut h = harness(Setup {
            samples: vec![0.0; 16000],
            ..Default::default()
        });
        h.press_hold_release(1000);
        h.finish();
        assert_eq!(h.transcribes.load(Ordering::SeqCst), 0);
        assert_eq!(*h.states.lock().unwrap(), ["recording", "idle"]);
        assert!(h.clipboard.writes().is_empty());
    }

    #[test]
    fn transcription_error_emits_error_then_idle_and_touches_nothing() {
        let mut h = harness(Setup {
            transcribe_error: Some("boom"),
            ..Default::default()
        });
        h.press_hold_release(1000);
        h.finish();
        assert_eq!(
            *h.states.lock().unwrap(),
            ["recording", "transcribing", "error", "idle"]
        );
        assert!(h.clipboard.writes().is_empty());
        assert_eq!(h.clipboard.primary(), None);
        assert_eq!(h.key_sends.load(Ordering::SeqCst), 0);
        assert_eq!(h.notifies.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn short_tap_does_not_transcribe() {
        let mut h = harness(Setup::default());
        h.press_hold_release(100);
        h.finish();
        assert_eq!(h.transcribes.load(Ordering::SeqCst), 0);
        assert_eq!(h.states.lock().unwrap().last(), Some(&"idle"));
    }

    #[test]
    fn events_during_transcription_are_ignored() {
        let late: Arc<Mutex<Option<Sender<HotkeyEvent>>>> = Arc::new(Mutex::new(None));
        let hook = late.clone();
        let mut h = harness(Setup {
            on_transcribe: Box::new(move || {
                // Taking the sender drops it, so the channel can close afterwards.
                if let Some(tx) = hook.lock().unwrap().take() {
                    tx.send(HotkeyEvent::Pressed).unwrap();
                    tx.send(HotkeyEvent::Released).unwrap();
                }
            }),
            ..Default::default()
        });
        *late.lock().unwrap() = h.tx.clone();
        h.press_hold_release(1000);
        h.finish();
        assert_eq!(h.starts.load(Ordering::SeqCst), 1);
        assert_eq!(h.clipboard.writes().len(), 1);
    }

    /// Lets a hook that is built before the harness move its clock.
    fn clock_slot() -> Arc<Mutex<Option<Arc<AtomicU64>>>> {
        Arc::new(Mutex::new(None))
    }

    fn advance(slot: &Arc<Mutex<Option<Arc<AtomicU64>>>>, ms: u64) {
        if let Some(clock) = slot.lock().unwrap().as_ref() {
            clock.fetch_add(ms, Ordering::SeqCst);
        }
    }

    #[test]
    fn a_failed_transcription_logs_the_cycle_and_the_error() {
        crate::test_log::install();
        let mut h = harness(Setup {
            transcribe_error: Some("cycle-failure-marker"),
            ..Default::default()
        });
        h.press_hold_release(1000);
        h.finish();
        let lines = crate::test_log::lines_containing("cycle-failure-marker");
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].starts_with("ERROR"), "{lines:?}");
        assert!(lines[0].contains("outcome=failed"), "{lines:?}");
        assert!(lines[0].contains("held=1000ms"), "{lines:?}");
        assert!(lines[0].contains("The transcription failed."), "{lines:?}");
    }

    #[test]
    fn pasted_total_stops_when_the_text_is_pasted() {
        crate::test_log::install();
        let slot = clock_slot();
        let (on_transcribe_slot, on_wait_slot) = (slot.clone(), slot.clone());
        let mut h = harness(Setup {
            on_transcribe: Box::new(move || advance(&on_transcribe_slot, 4321)),
            on_wait: Box::new(move |_| advance(&on_wait_slot, 500)),
            ..Default::default()
        });
        *slot.lock().unwrap() = Some(h.clock.clone());
        h.press_hold_release(1000);
        h.finish();
        let lines = crate::test_log::lines_containing("transcribe=4321ms");
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains("total=4321ms"), "{lines:?}");
        assert!(lines[0].contains("outcome=pasted"), "{lines:?}");
    }

    /// A clipboard that held "original" and has just received a paste.
    fn harness_after_a_paste() -> Harness {
        let h = harness(Setup::default());
        *h.clipboard.content.lock().unwrap() = Some("original".to_string());
        h.press_hold_release(1000);
        h.wait_for_states(3);
        assert_eq!(h.clipboard.content(), Some("olá mundo".to_string()));
        h
    }

    fn wait_for_clipboard(h: &Harness, expected: &str) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while h.clipboard.content().as_deref() != Some(expected) {
            assert!(std::time::Instant::now() < deadline, "never restored");
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_press_before_the_restore_opens_the_mic_at_once() {
        let mut h = harness_after_a_paste();
        h.send(HotkeyEvent::Pressed);
        h.wait_for_states(4);
        assert!(h.mic_open.load(Ordering::SeqCst));
        assert_eq!(h.clipboard.content(), Some("olá mundo".to_string()));
        h.clock.fetch_add(RESTORE_DELAY_MS, Ordering::SeqCst);
        wait_for_clipboard(&h, "original");
        assert!(h.mic_open.load(Ordering::SeqCst));
        h.finish();
    }

    #[test]
    fn the_clipboard_is_restored_after_the_delay_and_not_before() {
        let mut h = harness_after_a_paste();
        h.clock.fetch_add(RESTORE_DELAY_MS - 1, Ordering::SeqCst);
        // Long enough for the service to wake up and look at the clock.
        std::thread::sleep(CHECK_INTERVAL * 2);
        assert_eq!(h.clipboard.content(), Some("olá mundo".to_string()));
        h.clock.fetch_add(1, Ordering::SeqCst);
        wait_for_clipboard(&h, "original");
        h.finish();
    }

    #[test]
    fn two_quick_dictations_give_back_the_original_clipboard() {
        let mut h = harness_after_a_paste();
        h.press_hold_release(400);
        h.wait_for_states(6);
        assert_eq!(h.transcribes.load(Ordering::SeqCst), 2);
        h.finish();
        assert_eq!(h.clipboard.content(), Some("original".to_string()));
        assert_eq!(
            h.clipboard.writes(),
            ["olá mundo", "original", "olá mundo", "original"]
        );
    }

    #[test]
    fn a_text_copied_while_recording_is_kept() {
        let mut h = harness_after_a_paste();
        h.send(HotkeyEvent::Pressed);
        h.wait_for_states(4);
        *h.clipboard.content.lock().unwrap() = Some("user copy".to_string());
        h.clock.fetch_add(RESTORE_DELAY_MS, Ordering::SeqCst);
        h.finish();
        assert_eq!(h.clipboard.content(), Some("user copy".to_string()));
    }

    #[test]
    fn turning_it_off_while_recording_closes_the_mic_before_the_restore_wait() {
        let mic: Arc<Mutex<Option<Arc<AtomicBool>>>> = Arc::default();
        let open_during_wait = Arc::new(Mutex::new(Vec::new()));
        let (mic_slot, seen) = (mic.clone(), open_during_wait.clone());
        let mut h = harness(Setup {
            on_wait: Box::new(move |_| {
                let open = mic_slot
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .load(Ordering::SeqCst);
                seen.lock().unwrap().push(open);
            }),
            ..Default::default()
        });
        *mic.lock().unwrap() = Some(h.mic_open.clone());
        h.press_hold_release(1000);
        h.wait_for_states(3);
        h.send(HotkeyEvent::Pressed);
        h.wait_for_states(4);
        h.finish();
        assert_eq!(*open_during_wait.lock().unwrap(), [false]);
    }

    #[test]
    fn turning_it_off_waits_for_the_paste_and_restores() {
        let waits = Arc::new(Mutex::new(Vec::new()));
        let seen = waits.clone();
        let mut h = harness(Setup {
            on_wait: Box::new(move |ms| seen.lock().unwrap().push(ms)),
            ..Default::default()
        });
        *h.clipboard.content.lock().unwrap() = Some("original".to_string());
        h.press_hold_release(1000);
        h.wait_for_states(3);
        h.clock.fetch_add(200, Ordering::SeqCst);
        h.finish();
        assert_eq!(*waits.lock().unwrap(), [RESTORE_DELAY_MS - 200]);
        assert_eq!(h.clipboard.content(), Some("original".to_string()));
    }

    #[test]
    fn empty_transcription_is_not_delivered() {
        let mut h = harness(Setup {
            text: "  ",
            ..Default::default()
        });
        h.press_hold_release(1000);
        h.finish();
        assert_eq!(h.transcribes.load(Ordering::SeqCst), 1);
        assert!(h.clipboard.writes().is_empty());
    }

    #[test]
    fn copied_only_triggers_notification() {
        let mut h = harness(Setup {
            key_fail: Some("denied"),
            ..Default::default()
        });
        h.press_hold_release(1000);
        h.finish();
        assert_eq!(h.notifies.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn waiting_for_the_transcriber_copies_without_pasting() {
        let mut h = harness(Setup {
            waited: true,
            ..Default::default()
        });
        h.press_hold_release(1000);
        h.finish();
        assert_eq!(
            *h.states.lock().unwrap(),
            [
                "recording",
                "transcribing",
                "waiting",
                "transcribing",
                "idle"
            ]
        );
        assert_eq!(h.key_sends.load(Ordering::SeqCst), 0);
        assert_eq!(h.clipboard.content(), Some("olá mundo".to_string()));
        assert_eq!(h.notifies.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn hold_without_release_stops_at_the_cap_and_delivers() {
        let mut h = harness(Setup::default());
        h.send(HotkeyEvent::Pressed);
        h.wait_for_states(1);
        h.clock.fetch_add(MAX_HOLD_MS, Ordering::SeqCst);
        h.wait_for_states(3);
        assert_eq!(
            *h.states.lock().unwrap(),
            ["recording", "transcribing", "idle"]
        );
        assert_eq!(h.clipboard.writes()[0], "olá mundo");
        h.finish();
    }

    #[test]
    fn recorder_start_error_emits_error_and_recovers() {
        let mut h = harness(Setup {
            fail_first_start: true,
            ..Default::default()
        });
        h.send(HotkeyEvent::Pressed);
        h.send(HotkeyEvent::Released);
        h.wait_for_states(2);
        h.press_hold_release(1000);
        h.finish();
        assert_eq!(h.states.lock().unwrap()[..2], ["error", "idle"]);
        assert_eq!(h.clipboard.writes()[0], "olá mundo");
    }

    #[test]
    fn start_error_is_not_retried_while_key_held() {
        let mut h = harness(Setup {
            fail_first_start: true,
            ..Default::default()
        });
        h.send(HotkeyEvent::Pressed);
        for _ in 0..20 {
            h.send(HotkeyEvent::Pressed);
        }
        h.send(HotkeyEvent::Released);
        h.wait_for_states(2);
        h.press_hold_release(1000);
        h.finish();
        assert_eq!(h.starts.load(Ordering::SeqCst), 2);
        let states = h.states.lock().unwrap();
        assert_eq!(states.iter().filter(|s| **s == "error").count(), 1);
        assert_eq!(h.clipboard.writes().len(), 1);
    }
}

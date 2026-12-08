use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt;

use super::clipboard::{ArboardClipboard, PasteKey};
use super::hotkey::{self, HotkeyBackend, HotkeyEvent, PLUGIN_SHORTCUT};
use super::paste_key::{self, EnigoPasteKey, PasteBackend};
use super::service::{self, Deps, MicRecorder, Transcribe};
use super::{StatePayload, STATE_EVENT, STATUS_EVENT};
use crate::db::store::Store;
use crate::AppState;

pub const ENABLED_KEY: &str = "global_dictation.enabled";
pub const LANGUAGE_KEY: &str = "global_dictation.language";
const TOKEN_KEY: &str = "global_dictation.remote_desktop_token";

/// Serializes enable/disable so a startup restore and a click on the toggle
/// cannot register the shortcut twice.
static TOGGLE_LOCK: tauri::async_runtime::Mutex<()> = tauri::async_runtime::Mutex::const_new(());

/// Startup retries cover a portal or session bus that is not up yet at login.
pub const RESTORE_DELAYS_MS: [u64; 5] = [0, 2_000, 4_000, 8_000, 16_000];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    User,
    Startup,
}

/// Only the user turns the feature off; a failed startup restore keeps the
/// preference so the next login tries again.
pub fn enabled_value_after_failure(trigger: Trigger) -> Option<&'static str> {
    match trigger {
        Trigger::User => Some("false"),
        Trigger::Startup => None,
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct GlobalDictationStatus {
    pub enabled: bool,
    pub backend: Option<String>,
    pub shortcut: String,
    pub error: Option<String>,
}

pub fn global_status_from(
    enabled: bool,
    backend: Option<&str>,
    error: Option<String>,
) -> GlobalDictationStatus {
    GlobalDictationStatus {
        enabled,
        backend: backend.filter(|_| enabled).map(str::to_string),
        shortcut: PLUGIN_SHORTCUT.to_string(),
        error,
    }
}

fn backend_name(backend: &HotkeyBackend) -> &'static str {
    match backend {
        HotkeyBackend::Portal => "portal",
        HotkeyBackend::Plugin => "plugin",
    }
}

enum ActiveHotkey {
    #[cfg(target_os = "linux")]
    Portal {
        _session: hotkey::PortalHotkey,
    },
    Plugin(AppHandle),
}

impl Drop for ActiveHotkey {
    fn drop(&mut self) {
        match self {
            #[cfg(target_os = "linux")]
            Self::Portal { .. } => {}
            Self::Plugin(app) => {
                if let Err(e) = hotkey::stop_plugin(app) {
                    eprintln!("[martin] global dictation: unregister shortcut failed: {e}");
                }
            }
        }
    }
}

/// Owns the hotkey backend, which owns the only `Sender<HotkeyEvent>`.
/// Dropping it stops the backend, the channel closes and `service::run`
/// returns.
pub struct GlobalDictationHandle {
    _hotkey: ActiveHotkey,
    backend: HotkeyBackend,
    warning: Option<String>,
}

impl GlobalDictationHandle {
    fn status(&self) -> GlobalDictationStatus {
        global_status_from(
            true,
            Some(backend_name(&self.backend)),
            self.warning.clone(),
        )
    }
}

/// Lives in `AppState`. `last_error` keeps the reason a startup restore
/// failed, so the UI can show it while the preference stays on.
#[derive(Default)]
pub struct GlobalDictationState {
    handle: Mutex<Option<GlobalDictationHandle>>,
    last_error: Mutex<Option<String>>,
}

impl GlobalDictationState {
    fn set_last_error(&self, error: Option<String>) {
        if let Ok(mut last) = self.last_error.lock() {
            *last = error;
        }
    }

    fn is_running(&self) -> bool {
        self.handle.lock().is_ok_and(|slot| slot.is_some())
    }

    fn stop(&self) {
        let handle = self.handle.lock().ok().and_then(|mut slot| slot.take());
        drop(handle);
    }
}

pub fn status(app: &AppHandle) -> GlobalDictationStatus {
    let state = &app.state::<AppState>().global_dictation;
    if let Ok(Some(handle)) = state.handle.lock().as_deref() {
        return handle.status();
    }
    let last_error = state.last_error.lock().ok().and_then(|e| e.clone());
    global_status_from(false, None, last_error)
}

/// A startup retry is pointless once the user turned the feature off or
/// already turned it on.
pub fn restore_wanted(app: &AppHandle) -> bool {
    let state = app.state::<AppState>();
    let enabled = read_setting(&state.store, ENABLED_KEY);
    enabled == Ok(Some("true".to_string())) && !state.global_dictation.is_running()
}

/// Emitted under the toggle lock, so events arrive in toggle order.
fn emit_status(app: &AppHandle) {
    if let Err(e) = app.emit(STATUS_EVENT, status(app)) {
        eprintln!("[martin] global dictation: status emit failed: {e}");
    }
}

pub async fn disable(app: &AppHandle, language: &str) -> Result<GlobalDictationStatus, String> {
    let _toggle = TOGGLE_LOCK.lock().await;
    let result = disable_locked(app, language);
    emit_status(app);
    result
}

fn disable_locked(app: &AppHandle, language: &str) -> Result<GlobalDictationStatus, String> {
    let state = app.state::<AppState>();
    state.global_dictation.stop();
    state.global_dictation.set_last_error(None);
    write_setting(&state.store, LANGUAGE_KEY, language)?;
    write_setting(&state.store, ENABLED_KEY, "false")?;
    Ok(global_status_from(false, None, None))
}

/// Starts the hotkey backend, the paste key and the service thread. A
/// failing hotkey backend leaves the feature off; a failing paste key does
/// not, because the text still reaches the clipboard.
pub async fn enable(
    app: &AppHandle,
    language: &str,
    transcribe: Transcribe,
    trigger: Trigger,
) -> Result<GlobalDictationStatus, String> {
    let _toggle = TOGGLE_LOCK.lock().await;
    let result = enable_locked(app, language, transcribe, trigger).await;
    emit_status(app);
    result
}

async fn enable_locked(
    app: &AppHandle,
    language: &str,
    transcribe: Transcribe,
    trigger: Trigger,
) -> Result<GlobalDictationStatus, String> {
    if trigger == Trigger::Startup && !restore_wanted(app) {
        return Ok(status(app));
    }
    app.state::<AppState>().global_dictation.stop();
    let store = app.state::<AppState>().store.clone();
    write_setting(&store, LANGUAGE_KEY, language)?;
    let started = start(app, &store, language, transcribe).await;
    let state = app.state::<AppState>();
    match started {
        Ok(handle) => {
            let status = handle.status();
            *state
                .global_dictation
                .handle
                .lock()
                .map_err(|e| e.to_string())? = Some(handle);
            state.global_dictation.set_last_error(None);
            write_setting(&store, ENABLED_KEY, "true")?;
            Ok(status)
        }
        Err(reason) => {
            if let Some(value) = enabled_value_after_failure(trigger) {
                write_setting(&store, ENABLED_KEY, value)?;
            }
            state.global_dictation.set_last_error(Some(reason.clone()));
            Ok(global_status_from(false, None, Some(reason)))
        }
    }
}

async fn start(
    app: &AppHandle,
    store: &Arc<Mutex<Store>>,
    language: &str,
    transcribe: Transcribe,
) -> Result<GlobalDictationHandle, String> {
    let clipboard = ArboardClipboard::new().map_err(|e| format!("Clipboard unavailable: {e}"))?;
    let backend = hotkey::choose_hotkey_backend(std::env::consts::OS, wayland_display().as_deref());
    let (tx, rx) = channel();
    let hotkey = start_hotkey(app, &backend, tx)
        .await
        .map_err(|e| format!("Shortcut unavailable on this desktop: {e}"))?;
    let (paste_key, warning) = match connect_paste_key(store).await {
        Ok(key) => (Some(key), None),
        Err(e) => (
            None,
            Some(format!("Paste key unavailable, text is only copied: {e}")),
        ),
    };
    let deps = Deps {
        recorder: Box::new(MicRecorder::default()),
        transcribe,
        clipboard: Box::new(clipboard),
        paste_key,
        emit: emitter(app),
        notify: copied_notifier(app, language),
        now_ms: monotonic_ms(),
        wait: Box::new(|ms| std::thread::sleep(Duration::from_millis(ms))),
    };
    std::thread::Builder::new()
        .name("global-dictation".to_string())
        .spawn(move || service::run(rx, deps))
        .map_err(|e| format!("Failed to start global dictation: {e}"))?;
    Ok(GlobalDictationHandle {
        _hotkey: hotkey,
        backend,
        warning,
    })
}

fn wayland_display() -> Option<String> {
    std::env::var("WAYLAND_DISPLAY").ok()
}

async fn start_hotkey(
    app: &AppHandle,
    backend: &HotkeyBackend,
    tx: Sender<HotkeyEvent>,
) -> Result<ActiveHotkey, String> {
    match backend {
        #[cfg(target_os = "linux")]
        HotkeyBackend::Portal => hotkey::start_portal(tx)
            .await
            .map(|session| ActiveHotkey::Portal { _session: session }),
        #[cfg(not(target_os = "linux"))]
        HotkeyBackend::Portal => Err("the shortcut portal exists only on Linux".to_string()),
        HotkeyBackend::Plugin => {
            hotkey::start_plugin(app, tx)?;
            Ok(ActiveHotkey::Plugin(app.clone()))
        }
    }
}

async fn connect_paste_key(store: &Arc<Mutex<Store>>) -> Result<Box<dyn PasteKey + Send>, String> {
    match paste_key::choose_paste_backend(std::env::consts::OS, wayland_display().as_deref()) {
        #[cfg(target_os = "linux")]
        PasteBackend::Portal => connect_portal_paste_key(store).await,
        #[cfg(not(target_os = "linux"))]
        PasteBackend::Portal => Err("the remote desktop portal exists only on Linux".to_string()),
        PasteBackend::Enigo => Ok(Box::new(EnigoPasteKey::new()?)),
    }
}

#[cfg(target_os = "linux")]
async fn connect_portal_paste_key(
    store: &Arc<Mutex<Store>>,
) -> Result<Box<dyn PasteKey + Send>, String> {
    let saved_token = read_setting(store, TOKEN_KEY)?;
    let (key, token) = paste_key::PortalPasteKey::connect(saved_token).await?;
    if let Some(token) = token {
        if let Err(e) = write_setting(store, TOKEN_KEY, &token) {
            eprintln!("[martin] global dictation: saving restore token failed: {e}");
        }
    }
    Ok(Box::new(key))
}

fn emitter(app: &AppHandle) -> Box<dyn Fn(StatePayload) + Send> {
    let app = app.clone();
    Box::new(move |payload| {
        if payload.state == "error" {
            if let Some(message) = &payload.message {
                notify(&app, message);
            }
        }
        if let Err(e) = app.emit(STATE_EVENT, payload) {
            eprintln!("[martin] global dictation: emit failed: {e}");
        }
    })
}

fn copied_notifier(app: &AppHandle, language: &str) -> Box<dyn Fn(&str) + Send> {
    let app = app.clone();
    let language = language.to_string();
    Box::new(move |reason| notify(&app, &copied_only_message(&language, reason)))
}

pub fn copied_only_message(language: &str, reason: &str) -> String {
    match language {
        "pt" => format!("Texto copiado. Cole com Ctrl+V. ({reason})"),
        _ => format!("Text copied. Paste it with Ctrl+V. ({reason})"),
    }
}

pub fn notify(app: &AppHandle, body: &str) {
    let shown = app
        .notification()
        .builder()
        .title("Martin")
        .body(body)
        .show();
    if let Err(e) = shown {
        eprintln!("[martin] notification failed: {e}");
    }
}

fn monotonic_ms() -> Box<dyn Fn() -> u64 + Send> {
    let started = Instant::now();
    Box::new(move || started.elapsed().as_millis() as u64)
}

pub fn read_setting(store: &Arc<Mutex<Store>>, key: &str) -> Result<Option<String>, String> {
    store.lock().map_err(|e| e.to_string())?.get_setting(key)
}

fn write_setting(store: &Arc<Mutex<Store>>, key: &str, value: &str) -> Result<(), String> {
    store
        .lock()
        .map_err(|e| e.to_string())?
        .set_setting(key, value)
}

/// Retries `attempt` until it yields a value, sleeping between tries, and
/// gives up after `max_attempts`.
pub fn poll_until<T>(
    max_attempts: u32,
    mut attempt: impl FnMut() -> Result<Option<T>, String>,
    sleep: impl Fn(),
) -> Result<T, String> {
    for tries in 1..=max_attempts {
        if let Some(value) = attempt()? {
            return Ok(value);
        }
        if tries < max_attempts {
            sleep();
        }
    }
    Err("Timed out waiting for the transcriber".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_reports_shortcut_per_backend() {
        let portal = global_status_from(true, Some("portal"), None);
        assert!(portal.enabled);
        assert_eq!(portal.backend.as_deref(), Some("portal"));
        assert_eq!(portal.shortcut, "Ctrl+Alt+Space");

        let plugin = global_status_from(true, Some("plugin"), None);
        assert_eq!(plugin.backend.as_deref(), Some("plugin"));
        assert_eq!(plugin.shortcut, "Ctrl+Alt+Space");

        let disabled = global_status_from(false, Some("portal"), Some("denied".to_string()));
        assert!(!disabled.enabled);
        assert_eq!(disabled.backend, None);
        assert_eq!(disabled.shortcut, "Ctrl+Alt+Space");
        assert_eq!(disabled.error.as_deref(), Some("denied"));
    }

    #[test]
    fn poll_until_returns_value_once_available() {
        let mut calls = 0;
        let sleeps = std::cell::Cell::new(0);
        let value = poll_until(
            5,
            || {
                calls += 1;
                Ok((calls == 3).then_some("transcriber"))
            },
            || sleeps.set(sleeps.get() + 1),
        );
        assert_eq!(value, Ok("transcriber"));
        assert_eq!(sleeps.get(), 2);
    }

    #[test]
    fn poll_until_gives_up_after_max_attempts() {
        let mut calls = 0;
        let value: Result<(), String> = poll_until(
            4,
            || {
                calls += 1;
                Ok(None)
            },
            || {},
        );
        assert!(value.is_err());
        assert_eq!(calls, 4);
    }

    #[test]
    fn poll_until_stops_on_error() {
        let mut calls = 0;
        let value: Result<(), String> = poll_until(
            4,
            || {
                calls += 1;
                Err("model missing".to_string())
            },
            || {},
        );
        assert_eq!(value, Err("model missing".to_string()));
        assert_eq!(calls, 1);
    }

    #[test]
    fn copied_only_message_follows_language() {
        assert_eq!(
            copied_only_message("pt", "denied"),
            "Texto copiado. Cole com Ctrl+V. (denied)"
        );
        assert_eq!(
            copied_only_message("en", "denied"),
            "Text copied. Paste it with Ctrl+V. (denied)"
        );
    }

    #[test]
    fn startup_restore_retries_five_times_over_about_thirty_seconds() {
        assert_eq!(RESTORE_DELAYS_MS.len(), 5);
        assert_eq!(RESTORE_DELAYS_MS[0], 0);
        assert_eq!(RESTORE_DELAYS_MS.iter().sum::<u64>(), 30_000);
        assert!(RESTORE_DELAYS_MS.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn only_a_user_toggle_persists_disabled_on_failure() {
        assert_eq!(enabled_value_after_failure(Trigger::User), Some("false"));
        assert_eq!(enabled_value_after_failure(Trigger::Startup), None);
    }
}

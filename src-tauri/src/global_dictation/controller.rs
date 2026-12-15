use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt;

use super::clipboard::{ArboardClipboard, PasteKey};
use super::error::DictationError;
use super::hotkey::{self, HotkeyBackend, HotkeyEvent, InUse};
use super::paste_key::{self, EnigoPasteKey, PasteBackend};
use super::service::{self, Deps, MicRecorder, ModelHooks};
use super::shortcut::Binding;
use super::{StatePayload, STATE_EVENT, STATUS_EVENT};
use crate::db::store::Store;
use crate::transcribe::cpu::check_cpu_support;
use crate::AppState;

pub const ENABLED_KEY: &str = "global_dictation.enabled";
pub const LANGUAGE_KEY: &str = "global_dictation.language";
const SHORTCUT_KEY: &str = "global_dictation.shortcut";
const PORTAL_ID_KEY: &str = "global_dictation.portal_shortcut_id";
const TOKEN_KEY: &str = "global_dictation.remote_desktop_token";

/// Serializes enable, disable and shortcut changes so a startup restore and a click on the toggle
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
    /// Empty when no combination is set or the desktop does not tell it.
    pub shortcut: String,
    /// Waiting for the desktop's dialog, so no other change can start.
    pub changing: bool,
    pub error: Option<String>,
}

pub fn global_status_from(
    enabled: bool,
    backend: Option<&str>,
    shortcut: String,
    error: Option<String>,
) -> GlobalDictationStatus {
    GlobalDictationStatus {
        enabled,
        backend: backend.filter(|_| enabled).map(str::to_string),
        shortcut,
        changing: false,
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
    Portal(hotkey::PortalHotkey),
    Plugin(PluginHotkey),
}

impl ActiveHotkey {
    async fn release(self) {
        match self {
            #[cfg(target_os = "linux")]
            Self::Portal(hotkey) => hotkey.release().await,
            Self::Plugin(hotkey) => drop(hotkey),
        }
    }
}

struct PluginHotkey {
    app: AppHandle,
    shortcut: String,
}

impl Drop for PluginHotkey {
    fn drop(&mut self) {
        if let Err(e) = hotkey::stop_plugin(&self.app, &self.shortcut) {
            log::warn!("global dictation: unregister shortcut failed: {e}");
        }
    }
}

/// Owns every `Sender<HotkeyEvent>`: its own and the hotkey backend's.
/// Dropping it stops the backend, the channel closes and `service::run`
/// returns.
pub struct GlobalDictationHandle {
    /// Empty only while the shortcut is being changed.
    hotkey: Option<ActiveHotkey>,
    events: Sender<HotkeyEvent>,
    backend: HotkeyBackend,
    in_use: InUse,
    language: String,
    warning: Option<String>,
}

impl GlobalDictationHandle {
    fn status(&self) -> GlobalDictationStatus {
        GlobalDictationStatus {
            changing: self.hotkey.is_none(),
            ..global_status_from(
                true,
                Some(backend_name(&self.backend)),
                self.in_use.clone().unwrap_or_default(),
                self.warning(),
            )
        }
    }

    fn warning(&self) -> Option<String> {
        let no_shortcut = self
            .in_use
            .is_none()
            .then(|| DictationError::NoShortcut.message(&self.language));
        let warnings: Vec<String> = no_shortcut
            .into_iter()
            .chain(self.warning.clone())
            .collect();
        (!warnings.is_empty()).then(|| warnings.join(" "))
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

    /// Runs `f` on the running dictation, if there is one.
    fn with_handle<T>(&self, f: impl FnOnce(&mut GlobalDictationHandle) -> T) -> Option<T> {
        self.handle.lock().ok()?.as_mut().map(f)
    }

    fn stop(&self) {
        let handle = self.handle.lock().ok().and_then(|mut slot| slot.take());
        drop(handle);
    }
}

pub fn status(app: &AppHandle) -> GlobalDictationStatus {
    let state = app.state::<AppState>();
    let dictation = &state.global_dictation;
    if let Some(status) = dictation.with_handle(|handle| handle.status()) {
        return status;
    }
    let last_error = dictation.last_error.lock().ok().and_then(|e| e.clone());
    off_status(&state.store, last_error)
}

fn off_status(store: &Arc<Mutex<Store>>, error: Option<String>) -> GlobalDictationStatus {
    global_status_from(false, None, read_binding(store).shortcut, error)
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
        log::warn!("global dictation: status emit failed: {e}");
    }
}

pub async fn disable(
    app: &AppHandle,
    language: &str,
) -> Result<GlobalDictationStatus, DictationError> {
    let _toggle = TOGGLE_LOCK.lock().await;
    let result = disable_locked(app, language);
    emit_status(app);
    result
}

fn disable_locked(
    app: &AppHandle,
    language: &str,
) -> Result<GlobalDictationStatus, DictationError> {
    let state = app.state::<AppState>();
    state.global_dictation.stop();
    state.global_dictation.set_last_error(None);
    write_setting(&state.store, LANGUAGE_KEY, language)?;
    write_setting(&state.store, ENABLED_KEY, "false")?;
    Ok(off_status(&state.store, None))
}

/// Replaces only the hotkey: the service and the paste permission stay.
/// `requested` is what the user pressed in the app; the portal ignores it,
/// because the desktop asks for the combination itself.
pub async fn change_shortcut(
    app: &AppHandle,
    language: &str,
    requested: &str,
) -> Result<GlobalDictationStatus, DictationError> {
    let _toggle = TOGGLE_LOCK.lock().await;
    let result = change_shortcut_locked(app, language, requested).await;
    emit_status(app);
    result
}

async fn change_shortcut_locked(
    app: &AppHandle,
    language: &str,
    requested: &str,
) -> Result<GlobalDictationStatus, DictationError> {
    let state = app.state::<AppState>();
    let dictation = &state.global_dictation;
    let Some((backend, events)) = dictation.with_handle(|h| (h.backend, h.events.clone())) else {
        return Ok(status(app));
    };
    let current = read_binding(&state.store);
    let wanted = match backend {
        HotkeyBackend::Portal => current.with_new_portal_id(),
        HotkeyBackend::Plugin => current.with_shortcut(requested)?,
    };
    if let Some(hotkey) = dictation.with_handle(|h| h.hotkey.take()).flatten() {
        emit_status(app);
        hotkey.release().await;
        // The key could be down, and its release would never come.
        let _ = events.send(HotkeyEvent::Released);
    }
    let changed = start_hotkey(app, backend, events.clone(), &wanted).await;
    let refusal = match changed {
        Ok(started) => {
            install_hotkey(dictation, started, &state.store, &wanted)?;
            return Ok(status(app));
        }
        Err(e) => e,
    };
    log::warn!("global dictation: shortcut not changed: {refusal}");
    match start_hotkey(app, backend, events, &current).await {
        Ok(started) => {
            install_hotkey(dictation, started, &state.store, &current)?;
            let mut status = status(app);
            let unchanged = DictationError::ShortcutUnchanged.message(language);
            status.error = Some(match status.error {
                Some(warning) => format!("{unchanged} {warning}"),
                None => unchanged,
            });
            Ok(status)
        }
        Err(e) => {
            dictation.stop();
            not_enabled(app, DictationError::Shortcut(e), language, Trigger::User)
        }
    }
}

fn install_hotkey(
    dictation: &GlobalDictationState,
    (hotkey, in_use): (ActiveHotkey, InUse),
    store: &Arc<Mutex<Store>>,
    binding: &Binding,
) -> Result<(), DictationError> {
    dictation.with_handle(|handle| {
        handle.hotkey = Some(hotkey);
        handle.in_use = in_use.clone();
    });
    save_binding(store, binding, &in_use)
}

fn read_binding(store: &Arc<Mutex<Store>>) -> Binding {
    let read = |key| {
        read_setting(store, key).unwrap_or_else(|e| {
            log::warn!("global dictation: reading {key} failed: {e}");
            None
        })
    };
    Binding::from_settings(read(PORTAL_ID_KEY), read(SHORTCUT_KEY))
}

fn save_binding(
    store: &Arc<Mutex<Store>>,
    binding: &Binding,
    in_use: &InUse,
) -> Result<(), DictationError> {
    write_setting(store, PORTAL_ID_KEY, &binding.portal_id)?;
    match in_use.as_deref() {
        Some(shortcut) if !shortcut.is_empty() => write_setting(store, SHORTCUT_KEY, shortcut),
        _ => Ok(()),
    }
}

/// Starts the hotkey backend, the paste key and the service thread. A
/// failing hotkey backend leaves the feature off; a failing paste key does
/// not, because the text still reaches the clipboard.
pub async fn enable(
    app: &AppHandle,
    language: &str,
    model: ModelHooks,
    trigger: Trigger,
) -> Result<GlobalDictationStatus, DictationError> {
    let _toggle = TOGGLE_LOCK.lock().await;
    let result = enable_locked(app, language, model, trigger).await;
    emit_status(app);
    result
}

async fn enable_locked(
    app: &AppHandle,
    language: &str,
    model: ModelHooks,
    trigger: Trigger,
) -> Result<GlobalDictationStatus, DictationError> {
    if trigger == Trigger::Startup && !restore_wanted(app) {
        return Ok(status(app));
    }
    app.state::<AppState>().global_dictation.stop();
    let store = app.state::<AppState>().store.clone();
    write_setting(&store, LANGUAGE_KEY, language)?;
    let started = start(app, &store, language, model).await;
    let state = app.state::<AppState>();
    match started {
        Ok(handle) => {
            let status = handle.status();
            *state
                .global_dictation
                .handle
                .lock()
                .map_err(|e| DictationError::Start(e.to_string()))? = Some(handle);
            state.global_dictation.set_last_error(None);
            write_setting(&store, ENABLED_KEY, "true")?;
            Ok(status)
        }
        Err(error) => not_enabled(app, error, language, trigger),
    }
}

fn not_enabled(
    app: &AppHandle,
    error: DictationError,
    language: &str,
    trigger: Trigger,
) -> Result<GlobalDictationStatus, DictationError> {
    log::warn!("global dictation not enabled: {error}");
    let state = app.state::<AppState>();
    let reason = error.message(language);
    if let Some(value) = enabled_value_after_failure(trigger) {
        write_setting(&state.store, ENABLED_KEY, value)?;
    }
    state.global_dictation.set_last_error(Some(reason.clone()));
    Ok(off_status(&state.store, Some(reason)))
}

async fn start(
    app: &AppHandle,
    store: &Arc<Mutex<Store>>,
    language: &str,
    model: ModelHooks,
) -> Result<GlobalDictationHandle, DictationError> {
    check_cpu_support().map_err(|_| DictationError::Cpu)?;
    let clipboard = ArboardClipboard::new().map_err(DictationError::ClipboardUnavailable)?;
    let backend = hotkey::choose_hotkey_backend(std::env::consts::OS, wayland_display().as_deref());
    let (tx, rx) = channel();
    let binding = read_binding(store);
    let (hotkey, in_use) = start_hotkey(app, backend, tx.clone(), &binding)
        .await
        .map_err(DictationError::Shortcut)?;
    save_binding(store, &binding, &in_use)?;
    let (paste_key, warning) = match connect_paste_key(store).await {
        Ok(key) => (Some(key), None),
        Err(e) => {
            let error = DictationError::PasteKey(e);
            log::warn!("global dictation: {error}");
            (None, Some(error.message(language)))
        }
    };
    let deps = Deps {
        language: language.to_string(),
        recorder: Box::new(MicRecorder::default()),
        warm_model: model.warm,
        transcribe: model.transcribe,
        clipboard: Box::new(clipboard),
        paste_key,
        emit: emitter(app),
        notify: notifier(app),
        now_ms: monotonic_ms(),
        wait: Box::new(|ms| std::thread::sleep(Duration::from_millis(ms))),
    };
    std::thread::Builder::new()
        .name("global-dictation".to_string())
        .spawn(move || service::run(rx, deps))
        .map_err(|e| DictationError::Start(e.to_string()))?;
    Ok(GlobalDictationHandle {
        hotkey: Some(hotkey),
        events: tx,
        backend,
        in_use,
        language: language.to_string(),
        warning,
    })
}

fn wayland_display() -> Option<String> {
    std::env::var("WAYLAND_DISPLAY").ok()
}

async fn start_hotkey(
    app: &AppHandle,
    backend: HotkeyBackend,
    tx: Sender<HotkeyEvent>,
    binding: &Binding,
) -> Result<(ActiveHotkey, InUse), String> {
    match backend {
        #[cfg(target_os = "linux")]
        HotkeyBackend::Portal => {
            let (hotkey, in_use) =
                hotkey::start_portal(binding, tx, follow_desktop(app, binding)).await?;
            Ok((ActiveHotkey::Portal(hotkey), in_use))
        }
        #[cfg(not(target_os = "linux"))]
        HotkeyBackend::Portal => Err("the shortcut portal exists only on Linux".to_string()),
        HotkeyBackend::Plugin => {
            let shortcut = binding.plugin_shortcut().to_string();
            hotkey::start_plugin(app, &shortcut, tx)?;
            let hotkey = PluginHotkey {
                app: app.clone(),
                shortcut: shortcut.clone(),
            };
            Ok((ActiveHotkey::Plugin(hotkey), Some(shortcut)))
        }
    }
}

/// Keeps the status true when the combination is changed in the desktop's
/// own settings while the app runs.
#[cfg(target_os = "linux")]
fn follow_desktop(app: &AppHandle, binding: &Binding) -> impl Fn(InUse) + Send + 'static {
    let app = app.clone();
    let binding = binding.clone();
    move |in_use| {
        let state = app.state::<AppState>();
        state
            .global_dictation
            .with_handle(|handle| handle.in_use = in_use.clone());
        if let Err(e) = save_binding(&state.store, &binding, &in_use) {
            log::warn!("global dictation: {e}");
        }
        emit_status(&app);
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
            log::warn!("global dictation: saving restore token failed: {e}");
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
            log::warn!("global dictation: emit failed: {e}");
        }
    })
}

fn notifier(app: &AppHandle) -> Box<dyn Fn(&str) + Send> {
    let app = app.clone();
    Box::new(move |message| notify(&app, message))
}

pub fn notify(app: &AppHandle, body: &str) {
    let shown = app
        .notification()
        .builder()
        .title("Martin")
        .body(body)
        .show();
    if let Err(e) = shown {
        log::warn!("notification failed: {e}");
    }
}

fn monotonic_ms() -> Box<dyn Fn() -> u64 + Send> {
    let started = Instant::now();
    Box::new(move || started.elapsed().as_millis() as u64)
}

pub fn read_setting(store: &Arc<Mutex<Store>>, key: &str) -> Result<Option<String>, String> {
    store.lock().map_err(|e| e.to_string())?.get_setting(key)
}

fn write_setting(store: &Arc<Mutex<Store>>, key: &str, value: &str) -> Result<(), DictationError> {
    store
        .lock()
        .map_err(|e| DictationError::Settings(e.to_string()))?
        .set_setting(key, value)
        .map_err(DictationError::Settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store() -> (Arc<Mutex<Store>>, tempfile::NamedTempFile) {
        let file = tempfile::NamedTempFile::new().unwrap();
        let store = Store::new(file.path()).unwrap();
        (Arc::new(Mutex::new(store)), file)
    }

    fn handle(in_use: InUse, warning: Option<&str>) -> GlobalDictationHandle {
        GlobalDictationHandle {
            hotkey: None,
            events: channel().0,
            backend: HotkeyBackend::Portal,
            in_use,
            language: "en".to_string(),
            warning: warning.map(str::to_string),
        }
    }

    #[test]
    fn a_running_dictation_reports_the_shortcut_in_use() {
        let status = handle(Some("Ctrl+Shift+F9".to_string()), None).status();
        assert!(status.enabled);
        assert_eq!(status.backend.as_deref(), Some("portal"));
        assert_eq!(status.shortcut, "Ctrl+Shift+F9");
        assert_eq!(status.error, None);
    }

    #[test]
    fn a_shortcut_removed_on_the_desktop_is_a_warning_next_to_the_others() {
        let status = handle(None, Some("no paste")).status();
        assert!(status.enabled);
        assert_eq!(status.shortcut, "");
        let warning = status.error.unwrap();
        assert!(warning.starts_with(&DictationError::NoShortcut.message("en")));
        assert!(warning.ends_with("no paste"));
        // A desktop that does not name the combination still has one.
        assert_eq!(handle(Some(String::new()), None).status().error, None);
    }

    #[test]
    fn while_off_the_status_shows_the_last_shortcut() {
        let (store, _file) = temp_store();
        let status = off_status(&store, Some("denied".to_string()));
        assert!(!status.enabled);
        assert_eq!(status.backend, None);
        assert_eq!(status.shortcut, "Ctrl+Alt+Space");
        assert_eq!(status.error.as_deref(), Some("denied"));

        let binding = read_binding(&store).with_new_portal_id();
        save_binding(&store, &binding, &Some("Ctrl+Shift+F9".to_string())).unwrap();

        assert_eq!(off_status(&store, None).shortcut, "Ctrl+Shift+F9");
        assert_eq!(read_binding(&store).portal_id, "push-to-talk-2");
    }

    #[test]
    fn an_unknown_combination_does_not_replace_the_last_one() {
        let (store, _file) = temp_store();
        let binding = read_binding(&store);
        save_binding(&store, &binding, &Some("Alt+J".to_string())).unwrap();
        for in_use in [None, Some(String::new())] {
            save_binding(&store, &binding, &in_use).unwrap();
            assert_eq!(read_binding(&store).shortcut, "Alt+J");
        }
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

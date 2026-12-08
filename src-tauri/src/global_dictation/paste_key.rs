use std::sync::Mutex;

use enigo::{Direction, Enigo, Key, Keyboard, Settings};

use super::clipboard::PasteKey;

#[derive(Debug, PartialEq)]
pub enum PasteBackend {
    Portal,
    Enigo,
}

pub fn choose_paste_backend(os: &str, wayland_display: Option<&str>) -> PasteBackend {
    match wayland_display {
        Some(display) if os == "linux" && !display.is_empty() => PasteBackend::Portal,
        _ => PasteBackend::Enigo,
    }
}

#[derive(Debug, PartialEq)]
pub enum PasteChord {
    ShiftInsert,
    CtrlV,
    CmdV,
}

pub fn paste_chord_for(os: &str) -> PasteChord {
    match os {
        "linux" => PasteChord::ShiftInsert,
        "macos" => PasteChord::CmdV,
        _ => PasteChord::CtrlV,
    }
}

fn chord_keys(chord: PasteChord) -> Result<(Key, Key), String> {
    match chord {
        #[cfg(not(target_os = "macos"))]
        PasteChord::ShiftInsert => Ok((Key::Shift, Key::Insert)),
        #[cfg(target_os = "macos")]
        PasteChord::ShiftInsert => Err("Shift+Insert is not available on macOS".to_string()),
        PasteChord::CtrlV => Ok((Key::Control, Key::Unicode('v'))),
        PasteChord::CmdV => Ok((Key::Meta, Key::Unicode('v'))),
    }
}

pub struct EnigoPasteKey {
    enigo: Mutex<Enigo>,
}

impl EnigoPasteKey {
    pub fn new() -> Result<Self, String> {
        let enigo = Enigo::new(&Settings::default()).map_err(|e| e.to_string())?;
        Ok(Self {
            enigo: Mutex::new(enigo),
        })
    }
}

impl PasteKey for EnigoPasteKey {
    fn send(&self) -> Result<(), String> {
        let (modifier, key) = chord_keys(paste_chord_for(std::env::consts::OS))?;
        let mut enigo = self.enigo.lock().map_err(|e| e.to_string())?;
        let press = |enigo: &mut Enigo, key, direction| {
            enigo.key(key, direction).map_err(|e| e.to_string())
        };
        press(&mut enigo, modifier, Direction::Press)?;
        let clicked = press(&mut enigo, key, Direction::Click);
        let released = press(&mut enigo, modifier, Direction::Release);
        clicked.and(released)
    }
}

#[cfg(target_os = "linux")]
use ashpd::desktop::remote_desktop::{
    DeviceType, KeyState, NotifyKeyboardKeysymOptions, RemoteDesktop, SelectDevicesOptions,
    StartOptions,
};
#[cfg(target_os = "linux")]
use ashpd::desktop::{CreateSessionOptions, PersistMode, Session};

#[cfg(target_os = "linux")]
const KEYSYM_SHIFT_L: i32 = 0xffe1;
#[cfg(target_os = "linux")]
const KEYSYM_INSERT: i32 = 0xff63;

/// `session` is only `None` while being dropped.
#[cfg(target_os = "linux")]
pub struct PortalPasteKey {
    remote_desktop: RemoteDesktop,
    session: Option<Session<RemoteDesktop>>,
}

/// ashpd's `Session` has no `Drop`; without an explicit close the
/// RemoteDesktop session stays open after global dictation is disabled.
#[cfg(target_os = "linux")]
impl Drop for PortalPasteKey {
    fn drop(&mut self) {
        if let Some(session) = self.session.take() {
            tauri::async_runtime::spawn(async move {
                let _ = session.close().await;
            });
        }
    }
}

#[cfg(target_os = "linux")]
impl PortalPasteKey {
    /// Returns the connection and the restore token to persist, so the
    /// next start skips the permission dialog.
    pub async fn connect(restore_token: Option<String>) -> Result<(Self, Option<String>), String> {
        let remote_desktop = RemoteDesktop::new().await.map_err(|e| e.to_string())?;
        let session = remote_desktop
            .create_session(CreateSessionOptions::default())
            .await
            .map_err(|e| e.to_string())?;
        remote_desktop
            .select_devices(
                &session,
                SelectDevicesOptions::default()
                    .set_devices(DeviceType::KEYBOARD)
                    .set_persist_mode(PersistMode::ExplicitlyRevoked)
                    .set_restore_token(restore_token.as_deref()),
            )
            .await
            .map_err(|e| e.to_string())?;
        let started = remote_desktop
            .start(&session, None, StartOptions::default())
            .await
            .map_err(|e| e.to_string())?
            .response()
            .map_err(|e| e.to_string())?;
        let token = started.restore_token().map(str::to_string);
        Ok((
            Self {
                remote_desktop,
                session: Some(session),
            },
            token,
        ))
    }

    async fn notify(&self, keysym: i32, state: KeyState) -> Result<(), String> {
        let session = self
            .session
            .as_ref()
            .ok_or("remote desktop session closed")?;
        self.remote_desktop
            .notify_keyboard_keysym(
                session,
                keysym,
                state,
                NotifyKeyboardKeysymOptions::default(),
            )
            .await
            .map_err(|e| e.to_string())
    }
}

/// Shift must be released even when Insert fails, or it stays held on the
/// user's whole desktop session.
#[cfg(target_os = "linux")]
async fn shift_insert<F, Fut>(notify: F) -> Result<(), String>
where
    F: Fn(i32, KeyState) -> Fut,
    Fut: std::future::Future<Output = Result<(), String>>,
{
    notify(KEYSYM_SHIFT_L, KeyState::Pressed).await?;
    let pressed = notify(KEYSYM_INSERT, KeyState::Pressed).await;
    let released = notify(KEYSYM_INSERT, KeyState::Released).await;
    let shift_released = notify(KEYSYM_SHIFT_L, KeyState::Released).await;
    pressed.and(released).and(shift_released)
}

#[cfg(target_os = "linux")]
impl PasteKey for PortalPasteKey {
    // `block_on` panics inside a tokio worker, so call `send` from a plain std
    // thread; `connect` must be awaited on the Tauri async runtime because the
    // zbus connection is bound to it.
    fn send(&self) -> Result<(), String> {
        tauri::async_runtime::block_on(shift_insert(|keysym, state| self.notify(keysym, state)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wayland_linux_uses_portal() {
        assert_eq!(
            choose_paste_backend("linux", Some("wayland-0")),
            PasteBackend::Portal
        );
    }

    #[test]
    fn x11_linux_uses_enigo() {
        assert_eq!(choose_paste_backend("linux", None), PasteBackend::Enigo);
        assert_eq!(choose_paste_backend("linux", Some("")), PasteBackend::Enigo);
    }

    #[test]
    fn non_linux_uses_enigo() {
        assert_eq!(
            choose_paste_backend("windows", Some("x")),
            PasteBackend::Enigo
        );
        assert_eq!(choose_paste_backend("macos", None), PasteBackend::Enigo);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn shift_is_released_even_when_insert_fails() {
        use std::sync::Mutex;

        let calls = Mutex::new(Vec::new());
        let result = tauri::async_runtime::block_on(shift_insert(|keysym, state| {
            calls.lock().unwrap().push((keysym, state));
            let outcome = if keysym == KEYSYM_INSERT {
                Err("insert failed".to_string())
            } else {
                Ok(())
            };
            async move { outcome }
        }));

        assert_eq!(result, Err("insert failed".to_string()));
        let calls = calls.into_inner().unwrap();
        assert_eq!(calls.len(), 4);
        assert_eq!(calls[3], (KEYSYM_SHIFT_L, KeyState::Released));
    }

    #[test]
    fn paste_chords_per_os() {
        assert_eq!(paste_chord_for("linux"), PasteChord::ShiftInsert);
        assert_eq!(paste_chord_for("windows"), PasteChord::CtrlV);
        assert_eq!(paste_chord_for("macos"), PasteChord::CmdV);
    }
}

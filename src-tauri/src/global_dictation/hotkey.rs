use std::sync::mpsc::Sender;

use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum HotkeyEvent {
    Pressed,
    Released,
}

#[derive(Debug, PartialEq)]
pub enum HotkeyBackend {
    Portal,
    Plugin,
}

pub const PORTAL_SHORTCUT_ID: &str = "push-to-talk";
pub const PORTAL_TRIGGER: &str = "<Control><Alt>space";
pub const PLUGIN_SHORTCUT: &str = "Ctrl+Alt+Space";

pub fn choose_hotkey_backend(os: &str, wayland_display: Option<&str>) -> HotkeyBackend {
    match wayland_display {
        Some(display) if os == "linux" && !display.is_empty() => HotkeyBackend::Portal,
        _ => HotkeyBackend::Plugin,
    }
}

pub fn start_plugin(app: &tauri::AppHandle, tx: Sender<HotkeyEvent>) -> Result<(), String> {
    app.global_shortcut()
        .on_shortcut(PLUGIN_SHORTCUT, move |_app, _shortcut, event| {
            let hotkey_event = match event.state() {
                ShortcutState::Pressed => HotkeyEvent::Pressed,
                ShortcutState::Released => HotkeyEvent::Released,
            };
            let _ = tx.send(hotkey_event);
        })
        .map_err(|e| e.to_string())
}

pub fn stop_plugin(app: &tauri::AppHandle) -> Result<(), String> {
    app.global_shortcut()
        .unregister(PLUGIN_SHORTCUT)
        .map_err(|e| e.to_string())
}

#[cfg(target_os = "linux")]
pub use portal::{start_portal, PortalHotkey};

#[cfg(target_os = "linux")]
mod portal {
    use std::path::PathBuf;
    use std::sync::mpsc::Sender;

    use ashpd::desktop::global_shortcuts::{BindShortcutsOptions, GlobalShortcuts, NewShortcut};
    use ashpd::desktop::{CreateSessionOptions, Session};
    use futures_util::{stream, StreamExt};
    use tauri::async_runtime::JoinHandle;

    use super::{HotkeyEvent, PORTAL_SHORTCUT_ID, PORTAL_TRIGGER};
    use crate::global_dictation::desktop_entry;

    const APP_ID: &str = "com.nuuvem.martin";

    pub struct PortalHotkey {
        session: Option<Session<GlobalShortcuts>>,
        forwarder: JoinHandle<()>,
    }

    impl Drop for PortalHotkey {
        fn drop(&mut self) {
            self.forwarder.abort();
            if let Some(session) = self.session.take() {
                tauri::async_runtime::spawn(async move {
                    let _ = session.close().await;
                });
            }
        }
    }

    fn applications_dir() -> Result<PathBuf, String> {
        if let Some(data_home) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
            return Ok(PathBuf::from(data_home).join("applications"));
        }
        let home = std::env::var_os("HOME").ok_or("HOME is not set")?;
        Ok(PathBuf::from(home).join(".local/share/applications"))
    }

    fn install_desktop_entry() -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        desktop_entry::ensure(&applications_dir()?, &exe)?;
        Ok(())
    }

    pub async fn start_portal(tx: Sender<HotkeyEvent>) -> Result<PortalHotkey, String> {
        install_desktop_entry()?;
        let app_id = APP_ID.try_into().map_err(|e| format!("{e}"))?;
        ashpd::register_host_app(app_id)
            .await
            .map_err(|e| e.to_string())?;

        let shortcuts = GlobalShortcuts::new().await.map_err(|e| e.to_string())?;
        let session = shortcuts
            .create_session(CreateSessionOptions::default())
            .await
            .map_err(|e| e.to_string())?;
        bind(&shortcuts, &session).await?;

        let activated = shortcuts
            .receive_activated()
            .await
            .map_err(|e| e.to_string())?
            .filter_map(|a| async move {
                (a.shortcut_id() == PORTAL_SHORTCUT_ID).then_some(HotkeyEvent::Pressed)
            });
        let deactivated = shortcuts
            .receive_deactivated()
            .await
            .map_err(|e| e.to_string())?
            .filter_map(|d| async move {
                (d.shortcut_id() == PORTAL_SHORTCUT_ID).then_some(HotkeyEvent::Released)
            });

        // Auto-repeat makes the portal emit Activated every ~30 ms while the
        // key is held; the state machine ignores the repeats, so forward all.
        let forwarder = tauri::async_runtime::spawn(async move {
            let _shortcuts = shortcuts;
            let mut events = Box::pin(stream::select(activated, deactivated));
            while let Some(event) = events.next().await {
                if tx.send(event).is_err() {
                    break;
                }
            }
        });

        Ok(PortalHotkey {
            session: Some(session),
            forwarder,
        })
    }

    async fn bind(
        shortcuts: &GlobalShortcuts,
        session: &Session<GlobalShortcuts>,
    ) -> Result<(), String> {
        let shortcut = NewShortcut::new(PORTAL_SHORTCUT_ID, "Martin: hold to dictate")
            .preferred_trigger(PORTAL_TRIGGER);
        shortcuts
            .bind_shortcuts(session, &[shortcut], None, BindShortcutsOptions::default())
            .await
            .map_err(|e| e.to_string())?
            .response()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_backend_selection() {
        assert_eq!(
            choose_hotkey_backend("linux", Some("wayland-0")),
            HotkeyBackend::Portal
        );
        assert_eq!(choose_hotkey_backend("linux", None), HotkeyBackend::Plugin);
        assert_eq!(
            choose_hotkey_backend("linux", Some("")),
            HotkeyBackend::Plugin
        );
        assert_eq!(
            choose_hotkey_backend("windows", Some("x")),
            HotkeyBackend::Plugin
        );
    }
}

use std::sync::mpsc::Sender;

use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum HotkeyEvent {
    Pressed,
    Released,
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum HotkeyBackend {
    Portal,
    Plugin,
}

/// The combination in use. `None` when the user removed it on the desktop;
/// empty when the desktop does not say which one it is.
pub type InUse = Option<String>;

pub fn choose_hotkey_backend(os: &str, wayland_display: Option<&str>) -> HotkeyBackend {
    match wayland_display {
        Some(display) if os == "linux" && !display.is_empty() => HotkeyBackend::Portal,
        _ => HotkeyBackend::Plugin,
    }
}

pub fn start_plugin(
    app: &tauri::AppHandle,
    shortcut: &str,
    tx: Sender<HotkeyEvent>,
) -> Result<(), String> {
    app.global_shortcut()
        .on_shortcut(shortcut, move |_app, _shortcut, event| {
            let hotkey_event = match event.state() {
                ShortcutState::Pressed => HotkeyEvent::Pressed,
                ShortcutState::Released => HotkeyEvent::Released,
            };
            let _ = tx.send(hotkey_event);
        })
        .map_err(|e| e.to_string())
}

pub fn stop_plugin(app: &tauri::AppHandle, shortcut: &str) -> Result<(), String> {
    app.global_shortcut()
        .unregister(shortcut)
        .map_err(|e| e.to_string())
}

/// The portal ties the app ID to the D-Bus connection and ashpd shares one
/// connection per process, so a second Register fails with "Connection
/// already associated with an application ID". A failure leaves `registered`
/// empty, so the next enable tries again.
#[cfg(any(target_os = "linux", test))]
async fn register_host_app_once<F, Fut>(
    registered: &tokio::sync::OnceCell<()>,
    register: F,
) -> Result<(), String>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<(), String>>,
{
    registered.get_or_try_init(register).await.copied()
}

#[cfg(target_os = "linux")]
pub use portal::{start_portal, PortalHotkey};

#[cfg(target_os = "linux")]
mod portal {
    use std::path::PathBuf;
    use std::sync::mpsc::Sender;

    use ashpd::desktop::global_shortcuts::{
        Activated, BindShortcutsOptions, Deactivated, GlobalShortcuts, NewShortcut, Shortcut,
    };
    use ashpd::desktop::{CreateSessionOptions, Session};
    use futures_util::{stream, StreamExt};
    use tauri::async_runtime::JoinHandle;

    use super::{register_host_app_once, HotkeyEvent, InUse};
    use crate::global_dictation::desktop_entry;
    use crate::global_dictation::shortcut::{from_trigger_description, Binding};

    const APP_ID: &str = "com.nuuvem.martin";

    static HOST_APP_REGISTERED: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();

    pub struct PortalHotkey {
        session: Option<Session<GlobalShortcuts>>,
        forwarder: JoinHandle<()>,
        watcher: JoinHandle<()>,
    }

    impl PortalHotkey {
        /// Waits for the desktop to let go of the combination, so another
        /// session can take it.
        pub async fn release(mut self) {
            if let Some(session) = self.session.take() {
                if let Err(e) = session.close().await {
                    log::warn!("global dictation: closing the shortcut session failed: {e}");
                }
            }
        }
    }

    impl Drop for PortalHotkey {
        fn drop(&mut self) {
            self.forwarder.abort();
            self.watcher.abort();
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

    async fn register_host_app() -> Result<(), String> {
        let app_id = APP_ID.try_into().map_err(|e| format!("{e}"))?;
        ashpd::register_host_app(app_id)
            .await
            .map_err(|e| e.to_string())
    }

    /// `on_change` runs when the desktop changes the combination later on.
    pub async fn start_portal(
        binding: &Binding,
        tx: Sender<HotkeyEvent>,
        on_change: impl Fn(InUse) + Send + 'static,
    ) -> Result<(PortalHotkey, InUse), String> {
        install_desktop_entry()?;
        register_host_app_once(&HOST_APP_REGISTERED, register_host_app).await?;

        let shortcuts = GlobalShortcuts::new().await.map_err(|e| e.to_string())?;
        let session = shortcuts
            .create_session(CreateSessionOptions::default())
            .await
            .map_err(|e| e.to_string())?;
        match listen(shortcuts, &session, binding, tx, on_change).await {
            Ok((forwarder, watcher, in_use)) => {
                let hotkey = PortalHotkey {
                    session: Some(session),
                    forwarder,
                    watcher,
                };
                Ok((hotkey, in_use))
            }
            Err(e) => {
                let _ = session.close().await;
                Err(e)
            }
        }
    }

    async fn listen(
        shortcuts: GlobalShortcuts,
        session: &Session<GlobalShortcuts>,
        binding: &Binding,
        tx: Sender<HotkeyEvent>,
        on_change: impl Fn(InUse) + Send + 'static,
    ) -> Result<(JoinHandle<()>, JoinHandle<()>, InUse), String> {
        let in_use = bind(&shortcuts, session, binding).await?;

        let activated = shortcuts
            .receive_activated()
            .await
            .map_err(|e| e.to_string())?
            .filter_map(is_ours(
                &binding.portal_id,
                HotkeyEvent::Pressed,
                |a: &Activated| a.shortcut_id().to_string(),
            ));
        let deactivated = shortcuts
            .receive_deactivated()
            .await
            .map_err(|e| e.to_string())?
            .filter_map(is_ours(
                &binding.portal_id,
                HotkeyEvent::Released,
                |d: &Deactivated| d.shortcut_id().to_string(),
            ));
        let mut changes = Box::pin(
            shortcuts
                .receive_shortcuts_changed()
                .await
                .map_err(|e| e.to_string())?,
        );
        let id = binding.portal_id.clone();
        let watcher = tauri::async_runtime::spawn(async move {
            while let Some(change) = changes.next().await {
                on_change(in_use_in(change.shortcuts(), &id));
            }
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

        Ok((forwarder, watcher, in_use))
    }

    fn is_ours<S>(
        id: &str,
        event: HotkeyEvent,
        id_of: fn(&S) -> String,
    ) -> impl FnMut(S) -> std::future::Ready<Option<HotkeyEvent>> {
        let id = id.to_string();
        move |signal| std::future::ready((id_of(&signal) == id).then_some(event))
    }

    fn in_use_in(shortcuts: &[Shortcut], id: &str) -> InUse {
        shortcuts
            .iter()
            .find(|shortcut| shortcut.id() == id)
            .map(|shortcut| from_trigger_description(shortcut.trigger_description()))
    }

    async fn bind(
        shortcuts: &GlobalShortcuts,
        session: &Session<GlobalShortcuts>,
        binding: &Binding,
    ) -> Result<InUse, String> {
        let trigger = binding.portal_trigger();
        let shortcut = NewShortcut::new(&binding.portal_id, "Martin: hold to dictate")
            .preferred_trigger(trigger.as_str());
        let bound = shortcuts
            .bind_shortcuts(session, &[shortcut], None, BindShortcutsOptions::default())
            .await
            .map_err(|e| e.to_string())?
            .response()
            .map_err(|e| e.to_string())?;
        Ok(in_use_in(bound.shortcuts(), &binding.portal_id))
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

    fn counting_register(
        calls: &std::cell::Cell<u32>,
        outcome: Result<(), String>,
    ) -> impl std::future::Future<Output = Result<(), String>> + '_ {
        calls.set(calls.get() + 1);
        std::future::ready(outcome)
    }

    #[test]
    fn host_app_is_registered_once_per_process() {
        let registered = tokio::sync::OnceCell::new();
        let calls = std::cell::Cell::new(0);
        tauri::async_runtime::block_on(async {
            for _ in 0..3 {
                let result =
                    register_host_app_once(&registered, || counting_register(&calls, Ok(()))).await;
                assert_eq!(result, Ok(()));
            }
        });
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn a_failed_host_app_registration_is_retried() {
        let registered = tokio::sync::OnceCell::new();
        let calls = std::cell::Cell::new(0);
        tauri::async_runtime::block_on(async {
            let failed = register_host_app_once(&registered, || {
                counting_register(&calls, Err("portal not up".to_string()))
            })
            .await;
            assert_eq!(failed, Err("portal not up".to_string()));
            let retried =
                register_host_app_once(&registered, || counting_register(&calls, Ok(()))).await;
            assert_eq!(retried, Ok(()));
            let after =
                register_host_app_once(&registered, || counting_register(&calls, Ok(()))).await;
            assert_eq!(after, Ok(()));
        });
        assert_eq!(calls.get(), 2);
    }
}

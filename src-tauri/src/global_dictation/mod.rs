use serde::Serialize;

pub mod clipboard;
pub mod controller;
#[cfg(target_os = "linux")]
pub mod desktop_entry;
pub mod error;
pub mod hotkey;
pub mod launch;
pub mod mic;
pub mod paste_key;
pub mod push_to_talk;
pub mod service;
pub mod shortcut;

pub const STATE_EVENT: &str = "global-dictation://state";
/// Carries a `GlobalDictationStatus` after every enable, disable, shortcut
/// change and startup restore attempt, so the toggle follows changes it did not make.
pub const STATUS_EVENT: &str = "global-dictation://status";

#[derive(Clone, Serialize)]
pub struct StatePayload {
    pub state: &'static str,
    pub message: Option<String>,
}

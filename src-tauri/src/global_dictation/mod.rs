use serde::Serialize;

pub mod clipboard;
pub mod paste_key;
pub mod push_to_talk;

pub const STATE_EVENT: &str = "global-dictation://state";

#[derive(Clone, Serialize)]
pub struct StatePayload {
    pub state: &'static str,
    pub message: Option<String>,
}

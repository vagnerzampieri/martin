//! Capture of what the computer is playing, behind one type per platform.
//! Every build has exactly one `SystemAudio`; platforms without an
//! implementation get one that is never available, so recording falls back
//! to the microphone only.

#[cfg(target_os = "linux")]
mod pipewire;
#[cfg(target_os = "linux")]
pub use pipewire::SystemAudio;

// Also compiled in Linux tests, so the stub stays type-checked and tested
// on the only platform this project builds today.
#[cfg(any(not(target_os = "linux"), test))]
#[cfg_attr(target_os = "linux", allow(dead_code))]
mod unsupported;
#[cfg(not(target_os = "linux"))]
pub use unsupported::SystemAudio;

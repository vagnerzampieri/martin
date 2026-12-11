//! Where Martin's logs go: the terminal and a rotated file in the app's log
//! folder. Logs carry sizes, ids and durations, never transcript content.

use log::LevelFilter;
use tauri_plugin_log::{RotationStrategy, Target, TargetKind, TimezoneStrategy};

/// The plugin's default is one 40 KB file, deleted when full: a long meeting
/// would push its own start out. Five files of 1 MB keep hours of history.
pub const MAX_LOG_FILE_BYTES: u128 = 1_000_000;
/// `KeepSome(n)` keeps n rotated files besides the one being written, so 4
/// here means 5 files on disk.
pub const ARCHIVED_LOG_FILES: usize = 4;

const LOG_FILE_NAME: &str = "martin";
const LEVEL_ENV: &str = "MARTIN_LOG";

/// Dependencies that flood the file at Info during a normal run.
const NOISY_CRATES: [&str; 4] = ["reqwest", "hyper", "hyper_util", "rustls"];

/// The desktop menu runs the debug binary, so build type can't pick the
/// level: Debug is an explicit opt-in through `MARTIN_LOG=debug`.
pub fn level_from_env(value: Option<&str>) -> LevelFilter {
    match value {
        Some(v) if v.trim().eq_ignore_ascii_case("debug") => LevelFilter::Debug,
        _ => LevelFilter::Info,
    }
}

pub fn plugin<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    let level = level_from_env(std::env::var(LEVEL_ENV).ok().as_deref());
    let builder = tauri_plugin_log::Builder::new()
        .targets([
            Target::new(TargetKind::Stdout),
            Target::new(TargetKind::LogDir {
                file_name: Some(LOG_FILE_NAME.to_string()),
            }),
        ])
        .level(level)
        .rotation_strategy(RotationStrategy::KeepSome(ARCHIVED_LOG_FILES))
        .max_file_size(MAX_LOG_FILE_BYTES)
        .timezone_strategy(TimezoneStrategy::UseLocal);
    NOISY_CRATES
        .iter()
        .fold(builder, |b, name| b.level_for(*name, LevelFilter::Warn))
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_defaults_to_info() {
        assert_eq!(level_from_env(None), LevelFilter::Info);
    }

    #[test]
    fn martin_log_debug_turns_on_debug() {
        assert_eq!(level_from_env(Some("debug")), LevelFilter::Debug);
        assert_eq!(level_from_env(Some(" DEBUG ")), LevelFilter::Debug);
    }

    #[test]
    fn any_other_value_stays_at_info() {
        assert_eq!(level_from_env(Some("trace")), LevelFilter::Info);
        assert_eq!(level_from_env(Some("")), LevelFilter::Info);
    }
}

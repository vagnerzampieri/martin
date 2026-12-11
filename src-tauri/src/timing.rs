//! Numbers for the timing lines in the log.

use std::time::Duration;

/// How long a transcription took per second of audio: below 1.0 is faster
/// than real time. `None` when the audio length can't divide.
pub fn real_time_factor(audio_secs: f64, took: Duration) -> Option<f64> {
    if !audio_secs.is_finite() || audio_secs <= 0.0 {
        return None;
    }
    Some(took.as_secs_f64() / audio_secs)
}

/// The factor as the log shows it.
pub fn format_factor(factor: Option<f64>) -> String {
    factor.map_or_else(|| "n/a".to_string(), |f| format!("{:.2}", f))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_time_factor_is_elapsed_over_audio() {
        assert_eq!(real_time_factor(60.0, Duration::from_secs(30)), Some(0.5));
    }

    #[test]
    fn real_time_factor_of_zero_audio_is_none() {
        assert_eq!(real_time_factor(0.0, Duration::from_secs(1)), None);
    }

    #[test]
    fn format_factor_rounds_or_says_na() {
        assert_eq!(format_factor(Some(0.4567)), "0.46");
        assert_eq!(format_factor(None), "n/a");
    }

    #[test]
    fn real_time_factor_of_non_finite_audio_is_none() {
        assert_eq!(real_time_factor(f64::NAN, Duration::from_secs(1)), None);
        assert_eq!(
            real_time_factor(f64::INFINITY, Duration::from_secs(1)),
            None
        );
    }
}

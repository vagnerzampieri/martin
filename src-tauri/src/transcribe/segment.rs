use serde::Serialize;

/// A piece of a transcription with its position in the source audio.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Segment {
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
}

/// whisper.cpp reports segment timestamps in units of 10 ms.
const MS_PER_WHISPER_TICK: i64 = 10;

impl Segment {
    pub fn from_whisper(t0: i64, t1: i64, text: &str) -> Self {
        Self {
            start_ms: t0 * MS_PER_WHISPER_TICK,
            end_ms: t1 * MS_PER_WHISPER_TICK,
            text: text.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_whisper_converts_centiseconds_to_ms() {
        assert_eq!(
            Segment::from_whisper(150, 320, " Olá"),
            Segment {
                start_ms: 1500,
                end_ms: 3200,
                text: " Olá".into(),
            }
        );
    }
}

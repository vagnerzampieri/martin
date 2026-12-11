use serde::Serialize;

/// Who spoke a segment of a recording made with both sources: the person
/// recording (microphone) or everyone else (system audio).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Speaker {
    You,
    Others,
}

impl Speaker {
    pub fn as_str(self) -> &'static str {
        match self {
            Speaker::You => "you",
            Speaker::Others => "others",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "you" => Some(Speaker::You),
            "others" => Some(Speaker::Others),
            _ => None,
        }
    }
}

/// A piece of a transcription with its position in the source audio.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Segment {
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
    pub speaker: Option<Speaker>,
}

/// whisper.cpp reports segment timestamps in units of 10 ms.
const MS_PER_WHISPER_TICK: i64 = 10;

impl Segment {
    pub fn from_whisper(t0: i64, t1: i64, text: &str) -> Self {
        Self {
            start_ms: t0 * MS_PER_WHISPER_TICK,
            end_ms: t1 * MS_PER_WHISPER_TICK,
            text: text.to_string(),
            speaker: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speaker_serializes_lowercase() {
        assert_eq!(serde_json::to_value(Speaker::Others).unwrap(), "others");
        assert_eq!(serde_json::to_value(Speaker::You).unwrap(), "you");
    }

    #[test]
    fn speaker_parses_what_it_stores() {
        for speaker in [Speaker::You, Speaker::Others] {
            assert_eq!(Speaker::parse(speaker.as_str()), Some(speaker));
        }
        assert_eq!(Speaker::parse("alguém"), None);
    }

    #[test]
    fn from_whisper_converts_centiseconds_to_ms() {
        assert_eq!(
            Segment::from_whisper(150, 320, " Olá"),
            Segment {
                start_ms: 1500,
                end_ms: 3200,
                text: " Olá".into(),
                speaker: None,
            }
        );
    }
}

//! Labels the segments of a two-source recording as You or Others, from
//! how loud each track was while the segment was spoken.

use crate::audio::activity::{level, FrameLevels, SpeakerActivity, FRAME_MS};
use crate::transcribe::segment::{Segment, Speaker};

/// RMS at or above which a track counts as speaking: the same level
/// `vad::SILENCE_THRESHOLD` uses for silence. Not yet calibrated on real
/// recordings.
pub const ACTIVITY_THRESHOLD: f32 = 0.005;

/// Each segment labelled by the track that was active for most of it. The
/// system track carries no room echo, so system activity means Others even
/// when the mic hears it too. A recording where only one speaker occurs
/// (an in-person class, a webinar the person never spoke in) gets no labels.
pub fn label_segments(segments: &[Segment], activity: &SpeakerActivity) -> Vec<Segment> {
    let threshold = level(ACTIVITY_THRESHOLD);
    let labels: Vec<Option<Speaker>> = segments
        .iter()
        .map(|segment| speaker_of(covered_frames(segment, activity.frames()), threshold))
        .collect();
    let both_speak =
        labels.contains(&Some(Speaker::You)) && labels.contains(&Some(Speaker::Others));
    segments
        .iter()
        .zip(labels)
        .map(|(segment, speaker)| Segment {
            speaker: speaker.filter(|_| both_speak),
            ..segment.clone()
        })
        .collect()
}

/// The frames from the segment's start to its end, inclusive, clipped to
/// the frames that exist; empty for reversed or out-of-range times.
fn covered_frames<'a>(segment: &Segment, frames: &'a [FrameLevels]) -> &'a [FrameLevels] {
    if segment.start_ms < 0 || segment.end_ms < segment.start_ms {
        return &[];
    }
    let first = (segment.start_ms / FRAME_MS) as usize;
    let last = ((segment.end_ms / FRAME_MS) as usize).min(frames.len().saturating_sub(1));
    if first >= frames.len() {
        return &[];
    }
    &frames[first..=last]
}

fn speaker_of(frames: &[FrameLevels], threshold: u16) -> Option<Speaker> {
    let others = frames.iter().filter(|f| f.system >= threshold).count();
    let you = frames
        .iter()
        .filter(|f| f.system < threshold && f.mic >= threshold)
        .count();
    if others > 0 && others >= you {
        Some(Speaker::Others)
    } else if you > others {
        Some(Speaker::You)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::activity::FrameLevels;

    const LOUD: u16 = 400;

    fn frames(levels: &[(u16, u16)]) -> SpeakerActivity {
        SpeakerActivity::new(
            levels
                .iter()
                .map(|&(mic, system)| FrameLevels { mic, system })
                .collect(),
        )
    }

    fn seg(start_ms: i64, end_ms: i64) -> Segment {
        Segment {
            start_ms,
            end_ms,
            text: "fala".into(),
            speaker: None,
        }
    }

    fn speakers(segments: &[Segment]) -> Vec<Option<Speaker>> {
        segments.iter().map(|s| s.speaker).collect()
    }

    #[test]
    fn system_voice_is_others_and_mic_only_voice_is_you() {
        let activity = frames(&[(0, LOUD), (0, LOUD), (LOUD, 0), (LOUD, 0)]);
        let labelled = label_segments(&[seg(0, 100), seg(200, 300)], &activity);
        assert_eq!(
            speakers(&labelled),
            vec![Some(Speaker::Others), Some(Speaker::You)]
        );
    }

    #[test]
    fn echo_on_the_mic_is_still_others() {
        let activity = frames(&[(LOUD, LOUD), (LOUD, LOUD), (LOUD, 0)]);
        let labelled = label_segments(&[seg(0, 100), seg(200, 200)], &activity);
        assert_eq!(
            speakers(&labelled),
            vec![Some(Speaker::Others), Some(Speaker::You)]
        );
    }

    #[test]
    fn a_tie_goes_to_others() {
        let activity = frames(&[(0, LOUD), (LOUD, 0), (LOUD, 0)]);
        let labelled = label_segments(&[seg(0, 100), seg(200, 200)], &activity);
        assert_eq!(labelled[0].speaker, Some(Speaker::Others));
    }

    #[test]
    fn a_segment_with_no_active_frame_gets_no_label() {
        let activity = frames(&[(0, LOUD), (LOUD, 0), (10, 10)]);
        let labelled = label_segments(&[seg(0, 0), seg(100, 100), seg(200, 200)], &activity);
        assert_eq!(labelled[2].speaker, None);
    }

    #[test]
    fn only_you_in_the_recording_means_no_labels() {
        let activity = frames(&[(LOUD, 0), (LOUD, 0)]);
        let labelled = label_segments(&[seg(0, 100)], &activity);
        assert_eq!(speakers(&labelled), vec![None]);
    }

    #[test]
    fn only_others_in_the_recording_means_no_labels() {
        let activity = frames(&[(0, LOUD), (0, LOUD)]);
        let labelled = label_segments(&[seg(0, 100)], &activity);
        assert_eq!(speakers(&labelled), vec![None]);
    }

    #[test]
    fn segments_past_the_activity_or_reversed_get_no_label() {
        let activity = frames(&[(0, LOUD), (LOUD, 0)]);
        let labelled = label_segments(
            &[seg(0, 0), seg(100, 100), seg(5_000, 6_000), seg(100, 0)],
            &activity,
        );
        assert_eq!(
            speakers(&labelled),
            vec![Some(Speaker::Others), Some(Speaker::You), None, None]
        );
    }

    #[test]
    fn frames_cover_start_to_end_inclusive() {
        // Frames 0..=2 are covered by 0..=250 ms: two You, one Others.
        let activity = frames(&[(LOUD, 0), (LOUD, 0), (0, LOUD), (0, LOUD), (0, LOUD)]);
        let labelled = label_segments(&[seg(0, 250), seg(300, 400)], &activity);
        assert_eq!(
            speakers(&labelled),
            vec![Some(Speaker::You), Some(Speaker::Others)]
        );
    }

    #[test]
    fn the_threshold_is_the_silence_level() {
        assert_eq!(crate::audio::activity::level(ACTIVITY_THRESHOLD), 50);
        let activity = frames(&[(49, 50), (50, 49)]);
        let labelled = label_segments(&[seg(0, 0), seg(100, 100)], &activity);
        assert_eq!(
            speakers(&labelled),
            vec![Some(Speaker::Others), Some(Speaker::You)]
        );
    }
}

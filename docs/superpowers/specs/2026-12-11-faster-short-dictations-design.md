# Faster short dictations — design

Issue #21. Small change.

## Intent

Whisper's encoder always processes a 30 s window, so a 3 s global dictation
waits as long as a 30 s one. Sizing the window to the clip (`audio_ctx`) cuts
that wait. The issue asked to adopt it only if the word error rate (WER) does
not get worse, measured against known text.

## Measurement

240 sentences from the Common Voice Portuguese test split (CC0, two sets of
120 from different parts of the split, about 95 speakers), ggml-small, the
same parameters as `transcribe_samples`, each clip transcribed with the full
window and with `audio_ctx = min(1500, 100·secs + 100)`, in alternating order.
WER is case-insensitive with punctuation removed.

| | Full window | Sized window |
|---|---|---|
| WER, set A (120 clips, 822 words) | 21.05% | 21.17% |
| WER, set B (120 clips, 805 words) | 16.27% | 16.65% |
| WER, both | 18.68% | 18.93% |
| Median latency per clip | 2.7 s | 0.9 s |

The difference (+0.25 points) is inside the noise: the bootstrap 95% interval
is −1.3 to +1.9 points, and 28 clips got better, 31 worse, 181 identical.
Set A suggested short clips (< 4 s) suffer; set B showed the opposite, so no
duration cut-off is supported. A minimum window of 10 s or 15 s did not help
short clips in set A either. No clip came back empty in either setting.

Decision (Vagner, 2026-12-11): adopt, since the data shows no measurable loss
and the wait drops about threefold; the release's manual test checks it with
a real voice.

## Design

- Only the global dictation path changes. In-app dictation and the live
  preview keep the full window.
- `audio_ctx = min(1500, 100·secs + 100)` for clips of 2 s or more. Clips
  under 2 s keep the full window, as the issue proposed (the earlier
  measurement saw a ~1 s clip come back empty; the Common Voice sets have
  almost none that short, so this rule is the issue's, not measured here).
- When the sized window returns empty text, the clip is transcribed again
  with the full window.
- The benchmark is kept: an ignored test plus two scripts under
  `scripts/audio-ctx-benchmark/`, with these numbers in its README.

## Approaches considered

1. Sized window for every clip (chosen, with the two guards above).
2. Sized window only from 4 s up: set A favoured it, set B contradicted it.
3. A minimum window for short clips: no gain in set A.

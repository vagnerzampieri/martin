"""Word error rate of the full and sized windows from audio_ctx_benchmark output.

Usage: python3 wer.py RESULTS.tsv [RESULTS.tsv...]
Columns: name, secs, reference, full text, sized text, full ms, sized ms.
Case-insensitive, punctuation removed.
"""
import random
import re
import statistics
import sys
import unicodedata


def words(text):
    text = unicodedata.normalize("NFC", text.lower())
    return re.sub(r"[^\w\s]", " ", text).split()


def edits(reference, hypothesis):
    previous = list(range(len(hypothesis) + 1))
    for i, ref_word in enumerate(reference, 1):
        current = [i] + [0] * len(hypothesis)
        for j, hyp_word in enumerate(hypothesis, 1):
            current[j] = min(
                previous[j] + 1,
                current[j - 1] + 1,
                previous[j - 1] + (ref_word != hyp_word),
            )
        previous = current
    return previous[-1]


def main(paths):
    clips = []
    for path in paths:
        with open(path, encoding="utf-8") as results:
            for line in results:
                c = line.rstrip("\n").split("\t")
                reference = words(c[2])
                clips.append((len(reference), edits(reference, words(c[3])),
                              edits(reference, words(c[4])), int(c[5]), int(c[6])))
    total = sum(c[0] for c in clips)
    full = sum(c[1] for c in clips)
    sized = sum(c[2] for c in clips)
    print(f"{len(clips)} clips, {total} words")
    print(f"WER full {full / total:.2%}  sized {sized / total:.2%}  diff {(sized - full) / total:+.2%}")
    print(f"median ms full {statistics.median(c[3] for c in clips):.0f}"
          f"  sized {statistics.median(c[4] for c in clips):.0f}")
    print(f"clips better {sum(c[2] < c[1] for c in clips)}  worse {sum(c[2] > c[1] for c in clips)}"
          f"  same {sum(c[2] == c[1] for c in clips)}")
    random.seed(1)
    diffs = []
    for _ in range(10_000):
        sample = [random.choice(clips) for _ in clips]
        diffs.append((sum(c[2] for c in sample) - sum(c[1] for c in sample)) / sum(c[0] for c in sample))
    diffs.sort()
    print(f"95% interval of the difference: {diffs[250]:+.2%} to {diffs[9750]:+.2%}")


if __name__ == "__main__":
    main(sys.argv[1:])

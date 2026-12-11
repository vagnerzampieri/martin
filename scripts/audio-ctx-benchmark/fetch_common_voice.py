"""Download Common Voice Portuguese test clips with their sentences.

Usage: python3 fetch_common_voice.py OUT_DIR OFFSET [OFFSET...]
Writes 30 clips per offset as NNN.mp3 plus transcripts.tsv (name, sentence).
"""
import json
import os
import sys
import urllib.request

ROWS = (
    "https://datasets-server.huggingface.co/rows?dataset=brunosdorneles/common_voice_pt"
    "&config=default&split=test&offset={offset}&length=30"
)


def main(out_dir, offsets):
    os.makedirs(out_dir, exist_ok=True)
    rows = []
    for offset in offsets:
        with urllib.request.urlopen(ROWS.format(offset=offset), timeout=60) as response:
            rows += [r["row"] for r in json.load(response)["rows"]]
    with open(os.path.join(out_dir, "transcripts.tsv"), "w", encoding="utf-8") as listing:
        for i, row in enumerate(rows):
            name = f"{i:03d}.mp3"
            urllib.request.urlretrieve(row["audio"][0]["src"], os.path.join(out_dir, name))
            listing.write(f"{name}\t{row['sentence'].strip()}\n")
    speakers = len({r["client_id"] for r in rows})
    print(f"{len(rows)} clips, {speakers} speakers")


if __name__ == "__main__":
    main(sys.argv[1], [int(o) for o in sys.argv[2:]])

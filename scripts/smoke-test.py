#!/usr/bin/env python3
"""Opens an installed martin, clicks Transcribe on a short clip and checks the text.

Meant for CI machines: it drives the real mouse and needs a machine where
martin was never opened. Needs Pillow and PyAutoGUI.

Usage: smoke-test.py APP MODEL CLIP SCREENSHOT_DIR
"""

import os
import shutil
import signal
import sqlite3
import subprocess
import sys
import time
import wave
from contextlib import closing, suppress
from pathlib import Path

IDENTIFIER = "com.nuuvem.martin"
# The Transcribe button is the only thing on the first screen filled with
# --success (src/styles/global.css).
BUTTON_COLOR = (0x4A, 0xDE, 0x80)
COLOR_TOLERANCE = 40
MIN_BUTTON_PIXELS = 300
EXPECTED_WORD = "country"


def data_dir():
    if sys.platform == "win32":
        return Path(os.environ["APPDATA"]) / IDENTIFIER
    if sys.platform == "darwin":
        return Path.home() / "Library/Application Support" / IDENTIFIER
    base = os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share"
    return Path(base) / IDENTIFIER


def find_button(image):
    """Centre of the Transcribe button as fractions of the image, or None.

    It is the largest area of its colour and much wider than tall. Icons in the
    macOS Dock can have the same colour, but they are square.
    """
    pixels = image.convert("RGB")
    width, height = pixels.size
    data = pixels.tobytes()
    matching = {
        (i // 3 % width, i // 3 // width)
        for i in range(0, len(data), 3)
        if all(abs(data[i + c] - BUTTON_COLOR[c]) <= COLOR_TOLERANCE for c in range(3))
    }
    largest = []
    while matching:
        area = [matching.pop()]
        for x, y in area:
            for neighbour in ((x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)):
                if neighbour in matching:
                    matching.remove(neighbour)
                    area.append(neighbour)
        largest = max(largest, area, key=len)
    if len(largest) < MIN_BUTTON_PIXELS:
        return None
    xs, ys = zip(*largest)
    if max(xs) - min(xs) < 2 * (max(ys) - min(ys)):
        return None
    return (min(xs) + max(xs)) / 2 / width, (min(ys) + max(ys)) / 2 / height


def wait_for(what, check, seconds, app):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if app.poll() is not None:
            raise SystemExit(f"martin exited with code {app.returncode} while waiting for {what}")
        result = check()
        if result:
            return result
        time.sleep(1)
    raise SystemExit(f"gave up after {seconds} s waiting for {what}")


def query(db, sql, *params):
    if not db.exists():
        return []
    try:
        with closing(sqlite3.connect(db, timeout=10)) as conn, conn:
            return conn.execute(sql, params).fetchall()
    except sqlite3.OperationalError as error:
        if "no such table" in str(error):
            return []
        raise


def start(app_path):
    # An AppImage runs martin as a child process, so the group is stopped.
    return subprocess.Popen([app_path], start_new_session=True)


def stop(app):
    if sys.platform == "win32":
        app.terminate()
    else:
        with suppress(ProcessLookupError, PermissionError):
            os.killpg(app.pid, signal.SIGTERM)
    try:
        app.wait(20)
    except subprocess.TimeoutExpired:
        app.kill()
        app.wait()


def main(app_path, model, clip, screenshots):
    import pyautogui
    from PIL import ImageGrab

    pyautogui.FAILSAFE = False
    data = data_dir()
    db = data / "martin.db"
    if db.exists():
        raise SystemExit(f"{db} already exists; this test only runs where martin was never opened")
    screenshots.mkdir(parents=True, exist_ok=True)
    (data / "models").mkdir(parents=True)
    shutil.copy(model, data / "models/ggml-small.bin")

    def screenshot(name):
        ImageGrab.grab().save(screenshots / f"{name}.png")

    app = start(app_path)
    try:
        wait_for(
            "the database",
            lambda: query(db, "SELECT 1 FROM sqlite_master WHERE name = 'pending_recordings'"),
            60,
            app,
        )
        time.sleep(10)
        screenshot("1-first-start")
    finally:
        stop(app)

    recording = data / "smoke.wav"
    shutil.copy(clip, recording)
    with wave.open(str(clip)) as wav:
        duration = wav.getnframes() / wav.getframerate()
    query(
        db,
        "INSERT INTO pending_recordings (file_path, duration_secs) VALUES (?, ?)",
        str(recording),
        duration,
    )

    app = start(app_path)
    try:
        try:
            x, y = wait_for("the Transcribe button", lambda: find_button(ImageGrab.grab()), 60, app)
            time.sleep(2)
            screenshot("2-pending")
            # A screenshot can have more pixels than the mouse has positions.
            width, height = pyautogui.size()
            pyautogui.moveTo(int(x * width), int(y * height), duration=0.3)
            pyautogui.click()
            rows = wait_for(
                "the transcription",
                lambda: query(db, "SELECT text FROM transcriptions WHERE status = 'complete'"),
                300,
                app,
            )
            time.sleep(3)
        finally:
            screenshot("3-last")
        text = rows[0][0]
        # The clip is a public speech shipped with whisper.cpp, not user data.
        print(f"transcribed: {text}")
        if EXPECTED_WORD not in text.lower():
            raise SystemExit(f"expected {EXPECTED_WORD!r} in the transcription")
        if recording.exists() or query(db, "SELECT 1 FROM pending_recordings"):
            raise SystemExit("the recording is still pending after its transcription")
        if app.poll() is not None:
            raise SystemExit("martin closed after the transcription")
    finally:
        stop(app)


if __name__ == "__main__":
    if len(sys.argv) != 5:
        raise SystemExit(__doc__)
    main(sys.argv[1], *map(Path, sys.argv[2:]))

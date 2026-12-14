"""Tests for voice input (step 4). Run: python -m pytest tests"""
import shutil
import sys
import threading
import time
from pathlib import Path

import numpy as np
import pytest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "app"))

from listen import FRAME, SR, Endpointer, Listener, WhisperTranscriber, clean_transcript  # noqa: E402

rng = np.random.default_rng(0)


def noise(secs, amp=0.003):
    return [(rng.standard_normal(FRAME) * amp).astype(np.float32) for _ in range(int(secs * SR / FRAME))]


def speech(secs, amp=0.15):
    t = np.arange(FRAME) / SR
    return [(amp * np.sin(2 * np.pi * 180 * t) * (1 + 0.3 * rng.standard_normal(FRAME))).astype(np.float32)
            for _ in range(int(secs * SR / FRAME))]


def run(ep, frames):
    for i, f in enumerate(frames):
        r = ep.feed(f)
        if r:
            return r, i
    return None, len(frames)


# --- endpointing ---------------------------------------------------------------

def test_stops_after_pause():
    ep = Endpointer(silence_seconds=0.9, wait_seconds=6, max_seconds=15)
    frames = noise(0.5) + speech(1.5) + noise(2)
    r, i = run(ep, frames)
    end_of_speech = len(noise(0.5) + speech(1.5))
    assert r == "done" and ep.started
    assert 0.85 <= (i - end_of_speech) * FRAME / SR <= 1.0       # ~0.9 s after you stop


def test_short_pauses_inside_a_sentence_dont_cut_you():
    ep = Endpointer(0.9, 6, 15)
    r, _ = run(ep, noise(0.5) + speech(1) + noise(0.5) + speech(1) + noise(0.3))
    assert r is None  # still listening: the 0.5 s pause was not the end


def test_no_speech_gives_up():
    ep = Endpointer(0.9, wait_seconds=2, max_seconds=15)
    r, i = run(ep, noise(5))
    assert r == "no_speech" and abs(i * FRAME / SR - 2) < 0.1


def test_noisy_room_calibration():
    ep = Endpointer(0.9, 6, 15)
    r, _ = run(ep, noise(3, amp=0.03))   # loud fan / street noise only
    assert r is None and not ep.started  # noise alone never counts as you talking
    ep = Endpointer(0.9, 6, 15)
    r, _ = run(ep, noise(0.5, 0.03) + speech(1, 0.3) + noise(1.5, 0.03))
    assert r == "done"


def test_max_length():
    ep = Endpointer(0.9, 6, max_seconds=3)
    r, i = run(ep, noise(0.3) + speech(10))
    assert r == "max" and abs(i * FRAME / SR - 3) < 0.1


@pytest.mark.parametrize("raw,out", [
    ("  Ultron, mets un minuteur de 10 minutes. ", "Ultron, mets un minuteur de 10 minutes."),
    ("Merci.", ""), ("Thank you for watching!", ""), ("Sous-titres réalisés par la communauté d'Amara.org", ""),
    ("...", ""), ("", ""), ("Merci Ultron, ouvre Spotify", "Merci Ultron, ouvre Spotify"),
])
def test_clean_transcript(raw, out):
    assert clean_transcript(raw) == out


# --- Listener with a fake microphone and fake Whisper ----------------------------

class FakeMic:
    def __init__(self, frames, realtime=False):
        self.frames, self.realtime = frames, realtime

    def __call__(self, stop: threading.Event):
        for f in self.frames:
            if stop.is_set():
                return
            if self.realtime:
                time.sleep(FRAME / SR / 4)
            yield f


def make(frames, text="mets un minuteur de dix minutes", lang="fr", realtime=False, fail=False):
    got = {}

    def transcriber():
        def tr(audio):
            got["audio"] = audio
            if fail:
                raise RuntimeError("boom")
            return text, lang
        return tr

    li = Listener(Path("/x"), {"silence_seconds": 0.9}, transcriber_factory=transcriber,
                  frames_factory=FakeMic(frames, realtime))
    li.load_async()
    assert wait_for(lambda: li.status == "ready")
    return li, got


def wait_for(cond, timeout=3.0):
    end = time.time() + timeout
    while time.time() < end:
        if cond():
            return True
        time.sleep(0.01)
    return False


def test_full_session():
    li, got = make(noise(0.4) + speech(1.2) + noise(1.5), realtime=True)
    r = li.start()
    assert r["ok"] and li.state == "listening"
    assert wait_for(lambda: li.result is not None)
    assert li.result["reason"] == "ok" and li.result["text"] == "mets un minuteur de dix minutes"
    assert li.result["seq"] == r["seq"] and li.state == "idle"
    assert got["audio"].dtype == np.float32 and got["audio"].size > SR  # > 1 s recorded


def test_silence_session_and_hallucination():
    li, got = make(noise(8))
    li.start()
    assert wait_for(lambda: li.result is not None)
    assert li.result["reason"] == "no_speech" and "audio" not in got   # Whisper not even run
    li2, _ = make(noise(0.4) + speech(1) + noise(1.5), text="Merci.")
    li2.start()
    assert wait_for(lambda: li2.result is not None)
    assert li2.result["reason"] == "no_speech" and li2.result["text"] == ""


def test_stop_early_and_cancel():
    li, got = make(noise(0.4) + speech(10), realtime=True)
    li.start()
    time.sleep(0.4)
    li.stop()                                     # "I'm done talking"
    assert wait_for(lambda: li.result is not None)
    assert li.result["reason"] == "ok"
    li.start()
    time.sleep(0.4)
    li.cancel()
    assert wait_for(lambda: li.result is not None and li.result["seq"] == 2)
    assert li.result["reason"] == "cancelled"


def test_busy_and_errors():
    li, _ = make(noise(0.4) + speech(10), realtime=True)
    assert li.start()["ok"]
    assert li.start() == {"ok": False, "error": "busy"}
    li.cancel()
    assert wait_for(lambda: li.state == "idle")
    bad, _ = make(noise(0.4) + speech(1) + noise(1.5), fail=True)
    bad.start()
    assert wait_for(lambda: bad.result is not None)
    assert bad.result["reason"] == "error" and "boom" in bad.result["error"]


def test_mic_error():
    def broken_mic(stop):
        raise OSError("Error querying device -1")
        yield  # noqa
    li = Listener(Path("/x"), {}, transcriber_factory=lambda: (lambda a: ("", "fr")), frames_factory=broken_mic)
    li.load_async()
    wait_for(lambda: li.status == "ready")
    li.start()
    assert wait_for(lambda: li.result is not None)
    assert li.result["reason"] == "mic_error"


def test_language_only_french_or_english():
    class FakeModel:
        def detect_language(self, audio):
            return "ar", 0.6, [("ar", 0.6), ("en", 0.1), ("fr", 0.25), ("es", 0.05)]
    tr = WhisperTranscriber.__new__(WhisperTranscriber)
    tr.model, tr.languages = FakeModel(), ["fr", "en"]
    assert tr.pick_language(np.zeros(SR, np.float32)) == "fr"   # Darija-ish accent → still French


# --- through the API ---------------------------------------------------------------

def test_api_listening(tmp_path):
    from api import Api
    (tmp_path / "config").mkdir()
    for f in ("settings.yaml", "apps.yaml"):
        shutil.copy(ROOT / "config" / f, tmp_path / "config" / f)
    a = Api(tmp_path)
    assert a.start_listening() == {"ok": False, "error": "idle"}   # model not loaded in tests
    a._listener = Listener(Path("/x"), {}, transcriber_factory=lambda: (lambda au: ("ouvre youtube", "fr")),
                           frames_factory=FakeMic(noise(0.4) + speech(1) + noise(1.5)))
    a._listener.load_async()
    wait_for(lambda: a._listener.status == "ready")
    r = a.start_listening()
    assert r["ok"]
    assert wait_for(lambda: a.listen_status()["result"] is not None)
    text = a.listen_status()["result"]["text"]
    a.open_url = lambda url: None
    reply = a.send_message(text, source="voice")
    assert "YouTube" in reply["reply"] and reply["lang"] == "fr"
    assert a._store.messages_after(0)[-2]["source"] == "voice"
    a.set_pin("2580"); a.lock()
    assert a.start_listening()["error"] == "locked"

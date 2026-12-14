"""Tests for the deep voice (step 3). Run: python -m pytest tests"""
import sys
import time
from pathlib import Path

import numpy as np
import pytest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "app"))

from voice import OUT_SR, Voice, clean_text, ultronize  # noqa: E402


def dominant_freq(x: np.ndarray, sr: int) -> float:
    spec = np.abs(np.fft.rfft(x * np.hanning(x.size)))
    return float(np.fft.rfftfreq(x.size, 1 / sr)[np.argmax(spec)])


def tone(freq=200.0, secs=1.0, sr=22050):
    t = np.arange(int(sr * secs)) / sr
    return (0.5 * np.sin(2 * np.pi * freq * t)).astype(np.float32)


# --- DSP ---------------------------------------------------------------------

def test_pitch_goes_down():
    x = tone(200)
    y = ultronize(x, 22050, pitch=0.84, bass=0, metal=0, reverb=0, tail=0)
    assert abs(dominant_freq(y, OUT_SR) - 168) < 3      # 200 Hz × 0.84


def test_duration_restored_by_faster_synthesis():
    # Piper is asked to speak `pitch` times faster, the resampling slows it back:
    fast = tone(200, secs=0.84)                          # what Piper returns with length_scale 0.84
    y = ultronize(fast, 22050, pitch=0.84, bass=0, metal=0, reverb=0, tail=0)
    assert abs(y.size / OUT_SR - 1.0) < 0.01             # back to ~1 second


def test_output_is_safe_audio():
    x = tone(150) * 3  # deliberately too loud
    for metal in (0, 0.3, 1):
        y = ultronize(x, 22050, metal=metal, reverb=0.5, bass=1, volume=0.9)
        assert np.isfinite(y).all() and np.max(np.abs(y)) <= 0.9 and y.dtype == np.float32
        assert abs(y[-1]) < 1e-3  # faded out: no click at the end


def test_other_sample_rates_and_empty():
    assert ultronize(tone(200, sr=16000), 16000).size > 0          # "low" quality voices
    assert ultronize(np.zeros(0, np.float32), 22050).size == 0


def test_clean_text():
    assert clean_text("**Done**, sir! 😀 See https://x.y", "en") == "Done , sir! See"
    assert clean_text("Rappel à 19:05", "fr") == "Rappel à 19 heures 05"
    assert clean_text("à 18:00 « Focus »", "fr") == "à 18 heures Focus"


# --- Voice with a fake engine/player (no speakers needed) ---------------------

class FakeEngine:
    def __init__(self, langs=("en", "fr"), delay=0.0):
        self.langs, self.delay, self.calls = list(langs), delay, []

    def languages(self):
        return self.langs

    def load(self, lang):
        return lang

    def synth(self, text, lang, length_scale):
        self.calls.append((text, lang, round(length_scale, 3)))
        for _ in text.split(". "):
            time.sleep(self.delay)
            yield tone(180, 0.2), 22050


class FakePlayer:
    def __init__(self):
        self.chunks, self.level = [], 0.0

    def push(self, a):
        self.chunks.append(a)

    def clear(self):
        self.chunks.clear()

    def busy(self):
        return bool(self.chunks)

    def close_if_idle(self, seconds=3.0):
        pass


def make_voice(engine=None, **cfg):
    eng = engine or FakeEngine()
    v = Voice(Path("/nonexistent"), cfg, engine_factory=lambda: eng, player_factory=FakePlayer)
    v.start()
    for _ in range(100):
        if v.status != "loading":
            break
        time.sleep(0.01)
    return v, eng


def wait_for(cond, timeout=2.0):
    end = time.time() + timeout
    while time.time() < end:
        if cond():
            return True
        time.sleep(0.01)
    return False


def test_say_streams_sentences_with_settings():
    v, eng = make_voice(pitch=0.8, speed=1.0)
    assert v.ready
    assert v.say("Good evening, sir. Systems online.", "en")
    assert wait_for(lambda: len(v._player.chunks) == 2)
    assert eng.calls[0] == ("Good evening, sir. Systems online.", "en", 0.8)
    assert v.speaking


def test_stop_interrupts():
    v, eng = make_voice(FakeEngine(delay=0.05))
    v.say("One. Two. Three. Four. Five. Six.", "en")
    assert wait_for(lambda: len(v._player.chunks) >= 1)
    v.stop()
    time.sleep(0.15)
    assert len(v._player.chunks) <= 1  # at most the chunk that was being made


def test_new_sentence_replaces_old_one():
    v, eng = make_voice(FakeEngine(delay=0.03))
    v.say("Long. Long. Long. Long. Long. Long. Long. Long.", "en")
    time.sleep(0.04)
    v.say("Bonjour, monsieur.", "fr")
    assert wait_for(lambda: any(c[1] == "fr" for c in eng.calls))


def test_not_installed_and_disabled():
    v, _ = make_voice(FakeEngine(langs=()))
    assert v.status == "not_installed" and not v.say("hello")
    off = Voice(Path("/nonexistent"), {"enabled": False})
    off.start()
    assert off.status == "off" and not off.say("hello")


def test_real_piper_if_voice_downloaded():
    """Runs only on a machine where setup.bat has downloaded the voices."""
    model = ROOT / "models" / "voices" / "en_GB-alan-medium.onnx"
    if not model.exists():
        pytest.skip("voice model not downloaded")
    from voice import PiperEngine
    eng = PiperEngine({"en": model})
    chunks = list(eng.synth("Hello, sir.", "en", 0.84))
    assert chunks and chunks[0][0].size > 1000


# --- through the API -----------------------------------------------------------

def test_api_voice_and_stop_command(tmp_path):
    import shutil
    from api import Api
    (tmp_path / "config").mkdir()
    for f in ("settings.yaml", "apps.yaml"):
        shutil.copy(ROOT / "config" / f, tmp_path / "config" / f)
    a = Api(tmp_path)
    assert a.say("hello", "en") is False                 # voice not installed here → JS falls back
    assert a.get_state()["voice"]["status"] in ("idle", "not_installed")
    r = a.send_message("tais-toi")
    assert r["silent"] and r["lang"] == "fr" and "monsieur" in r["reply"]
    r = a.send_message("stop")
    assert r["silent"] and r["reply"] == "Of course, sir."
    assert a.voice_level() == {"speaking": False, "level": 0.0}


def test_sounddevice_player_buffering(monkeypatch):
    """The streaming player with a fake sound card: gapless chunks, loudness level, stop."""
    import types
    started = []

    class FakeStream:
        def __init__(self, **kw):
            self.cb = kw["callback"]
        def start(self):
            started.append(self)
        def stop(self):
            pass
        def close(self):
            pass

    monkeypatch.setitem(sys.modules, "sounddevice", types.SimpleNamespace(OutputStream=FakeStream))
    from voice import SoundDevicePlayer
    p = SoundDevicePlayer()
    p.push(np.full(1500, 0.5, np.float32))
    p.push(np.full(1000, 0.25, np.float32))
    out = np.zeros((1024, 1), np.float32)
    started[0].cb(out, 1024, None, None)
    assert np.all(out[:, 0] == 0.5) and p.level > 0
    started[0].cb(out, 1024, None, None)             # crosses the chunk boundary without a gap
    assert np.all(out[:476, 0] == 0.5) and np.all(out[476:, 0] == 0.25)
    assert p.busy()
    p.clear()
    started[0].cb(out, 1024, None, None)
    assert not p.busy() and np.all(out == 0)

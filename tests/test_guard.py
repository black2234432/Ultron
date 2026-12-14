"""Tests for step 5: wake word, voice ID and the 3-strike lock. Run: python -m pytest tests"""
import shutil
import sys
import threading
import time
import wave
from pathlib import Path

import numpy as np
import pytest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "app"))

import guard  # noqa: E402
from guard import (ENROLL_PROMPTS, Gatekeeper, Voiceprint, WakeWatcher, build_voiceprint,  # noqa: E402
                   dtw_start, mfcc, trim)
from listen import FRAME, SR  # noqa: E402

rng = np.random.default_rng(1)
DATA = ROOT / "tests" / "data"


# ----------------------------------------------------------------------------- synthetic "voices"

def tone(secs, f0=160.0, f1=None, amp=0.2):
    """A buzzy voiced sound gliding from f0 to f1 (stands in for a word)."""
    t = np.arange(int(secs * SR)) / SR
    f = np.linspace(f0, f1 or f0, t.size)
    ph = 2 * np.pi * np.cumsum(f) / SR
    sig = sum(np.sin(k * ph) / k for k in range(1, 8))
    env = np.minimum(1, np.minimum(t / 0.04, (t[-1] - t) / 0.04 + 1e-3))
    return (amp * sig * env / 2).astype(np.float32)


def silence(secs):
    return (rng.standard_normal(int(secs * SR)) * 0.002).astype(np.float32)


def word_ultron(pitch=1.0, speed=1.0):
    """Our pretend "Ultron": three glides."""
    s = speed
    return np.concatenate([tone(0.22 / s, 220 * pitch, 140 * pitch), tone(0.12 / s, 900 * pitch, 900 * pitch, 0.08),
                           tone(0.3 / s, 140 * pitch, 260 * pitch)])


def other_words(pitch=1.0):
    return np.concatenate([tone(0.3, 300 * pitch, 300 * pitch), tone(0.25, 500 * pitch, 180 * pitch),
                           tone(0.4, 200 * pitch, 420 * pitch), tone(0.3, 380 * pitch, 380 * pitch)])


def frames_of(audio):
    n = audio.size // FRAME
    return [audio[i * FRAME:(i + 1) * FRAME] for i in range(n)]


class FakeMic:
    def __init__(self, audio, realtime=False):
        self.frames, self.realtime = frames_of(audio), realtime

    def __call__(self, stop):
        for f in self.frames:
            if stop.is_set():
                return
            if self.realtime:
                time.sleep(FRAME / SR / 6)
            yield f


class FakeSpeaker:
    """'Voiceprint' = shape of the spectrum below 1 kHz, enough to tell our pretend voices apart."""

    def embed(self, audio):
        a = np.asarray(audio, np.float32)
        spec = np.abs(np.fft.rfft(a, 2 * SR))[:1600] ** 2     # 0.5 Hz bins, 0-800 Hz
        bands = np.sqrt(spec.reshape(40, 40).sum(1))
        v = bands - bands.mean()
        return (v / (np.linalg.norm(v) + 1e-9)).astype(np.float32)


def wait_for(cond, timeout=3.0):
    end = time.time() + timeout
    while time.time() < end:
        if cond():
            return True
        time.sleep(0.01)
    return False


def enrollment_clips(pitch=1.0):
    clips = []
    for i, p in enumerate(ENROLL_PROMPTS):
        sp = (0.9, 1.0, 1.1)[i % 3]
        if p["kind"] == "wake":
            clips.append(np.concatenate([silence(0.2), word_ultron(pitch, sp), silence(0.2)]))
        elif p["kind"] == "cmd":
            clips.append(np.concatenate([silence(0.2), word_ultron(pitch, sp), silence(0.1), other_words(pitch), silence(0.2)]))
        else:
            clips.append(np.concatenate([silence(0.2), other_words(pitch), tone(0.5, 250 * pitch), silence(0.2)]))
    return clips


# ----------------------------------------------------------------------------- features

def test_mfcc_and_trim():
    a = np.concatenate([silence(0.5), word_ultron(), silence(0.5)])
    t = trim(a)
    assert 0.6 * SR < t.size < 0.9 * SR
    f = mfcc(t)
    assert f.shape[1] == 12 and abs(f.mean()) < 1e-3
    assert trim(silence(0.5)).size == 0 or trim(silence(0.5)).size < 0.2 * SR


def test_dtw_recognises_the_word_at_the_start():
    tpl = mfcc(trim(word_ultron()))
    same_slow = dtw_start(tpl, mfcc(trim(np.concatenate([word_ultron(speed=0.85), other_words()]))))
    same_fast = dtw_start(tpl, mfcc(trim(word_ultron(speed=1.15))))
    different = dtw_start(tpl, mfcc(trim(other_words())))
    assert same_slow < different and same_fast < different
    assert dtw_start(tpl, mfcc(np.zeros(100, np.float32))) == float("inf")


# ----------------------------------------------------------------------------- voiceprint

def test_build_voiceprint_and_file(tmp_path):
    vp = build_voiceprint(enrollment_clips(), FakeSpeaker())
    m = vp.meta
    assert len(vp.templates) == 3
    assert m["match_pos"] < m["match_neg"] and m["match_pos"] <= m["match"] < m["match_neg"]
    assert 0.28 <= m["threshold"] <= 0.5
    # owner vs stranger
    sp = FakeSpeaker()
    me = vp.similarity(sp.embed(np.concatenate([word_ultron(1.0, 1.05), other_words(1.0)])))
    them = vp.similarity(sp.embed(np.concatenate([word_ultron(2.0), other_words(2.0)])))
    assert me >= m["threshold"] > them
    # the start of a sentence
    assert vp.wake_distance(np.concatenate([silence(0.3), word_ultron(), other_words()])) <= m["match"]
    assert vp.wake_distance(np.concatenate([silence(0.3), other_words()])) > m["match"]
    # saved locally and read back
    p = tmp_path / "data" / "voiceprint.npz"
    vp.save(p)
    back = Voiceprint.load(p)
    assert np.allclose(back.profile, vp.profile) and len(back.templates) == 3 and back.meta["match"] == m["match"]
    assert Voiceprint.load(tmp_path / "nothing.npz") is None


# ----------------------------------------------------------------------------- always-on watcher

def test_watcher_reports_only_sentences_that_start_with_ultron():
    got = []
    vp = build_voiceprint(enrollment_clips(), FakeSpeaker())
    audio = np.concatenate([silence(1.0), other_words(), silence(1.2),            # chatter: ignored
                            word_ultron(), silence(0.1), other_words(), silence(1.2),  # "Ultron, …"
                            word_ultron(speed=0.95), silence(1.5)])               # "Ultron" alone
    w = WakeWatcher(FakeMic(audio), lambda a, info: got.append((a.size / SR, info)), lambda: False,
                    matcher=lambda a: vp.wake_distance(a) <= vp.meta["match"])
    w.start()
    assert wait_for(lambda: len(got) == 2)
    time.sleep(0.2)
    assert len(got) == 2
    (long_s, info1), (short_s, info2) = got
    assert long_s > 1.5 and short_s < 1.3
    assert info1 == {"kws": False, "match": True}


def test_watcher_rests_while_paused():
    got = []
    audio = np.concatenate([silence(0.5), word_ultron(), silence(1.2)])
    w = WakeWatcher(FakeMic(audio), lambda a, i: got.append(a), lambda: True, matcher=lambda a: True)
    w.start()
    w.join(3)
    time.sleep(0.1)
    assert got == []


def test_watcher_keyword_spotter_path():
    got = []

    class FakeKws:
        def __init__(self):
            self.n = 0

        def feed(self, frame):
            self.n += 1
            return self.n == 60          # fires ~0.3 s into the sentence

        def reset(self):
            pass

    audio = np.concatenate([silence(1.5), other_words(), silence(1.2)])
    w = WakeWatcher(FakeMic(audio), lambda a, i: got.append(i), lambda: False, kws=FakeKws(), matcher=lambda a: False)
    w.start()
    assert wait_for(lambda: got)
    assert got[0]["kws"] is True


# ----------------------------------------------------------------------------- real models (skipped if not downloaded)

def _load_wav(p):
    with wave.open(str(p)) as w:
        return np.frombuffer(w.readframes(w.getnframes()), np.int16).astype(np.float32) / 32768


KWS_DIR = ROOT / "models" / "wake"
SPK = ROOT / "models" / "voiceid" / guard.SPEAKER_MODEL


@pytest.mark.skipif(not (KWS_DIR.exists() and any(KWS_DIR.rglob("tokens.txt"))), reason="wake model not downloaded")
def test_real_keyword_spotter():
    kws = guard.KeywordSpotter(KWS_DIR)
    assert kws.detect(_load_wav(DATA / "ultron_open_spotify.wav"))
    assert not kws.detect(_load_wav(DATA / "play_some_music.wav"))


@pytest.mark.skipif(not SPK.exists(), reason="voice ID model not downloaded")
def test_real_speaker_model():
    sp = guard.SpeakerId(SPK)
    a = _load_wav(DATA / "ultron_open_spotify.wav")
    e1, e2 = sp.embed(a), sp.embed(a[: a.size // 2])
    assert e1.shape == (512,) and abs(np.linalg.norm(e1) - 1) < 1e-3
    assert float(e1 @ e2) > 0.5


# ----------------------------------------------------------------------------- voice set-up through the Gatekeeper

def test_enrollment_flow(tmp_path):
    clips = iter(enrollment_clips())

    def mic(stop):
        audio = np.concatenate([silence(0.3), next(clips), silence(1.2)])
        yield from FakeMic(audio)(stop)

    g = Gatekeeper(tmp_path, {}, {}, frames_factory=mic, speaker_factory=FakeSpeaker, kws_factory=None)
    g.speaker = FakeSpeaker()
    g._kws_factory = lambda th: (_ for _ in ()).throw(RuntimeError("no kws in tests"))
    assert not g.enrolled and g.verify(np.zeros(SR, np.float32)) == (None, None)
    assert g.enroll_begin()["ok"] and g.enrolling
    assert g.enroll_finish() == {"ok": False, "error": "incomplete"}
    for i in range(len(ENROLL_PROMPTS)):
        assert g.enroll_record(i)["ok"]
        assert wait_for(lambda: g.recorder.state == "idle" and g.recorder.result and g.recorder.result["index"] == i)
        st = g.enroll_status()
        assert st["result"]["ok"], st
        assert "audio" not in st["result"]
    assert all(g.enroll_status()["done"])
    r = g.enroll_finish()
    assert r["ok"] and (tmp_path / "data" / "voiceprint.npz").exists()
    assert g.enrolled and not g.enrolling and g.id_active
    me, score = g.verify(np.concatenate([word_ultron(), other_words()]))
    them, score2 = g.verify(np.concatenate([word_ultron(2.0), other_words(2.0)]))
    assert me is True and them is False and score > score2
    # a second Ultron start reads the voiceprint from disk
    g2 = Gatekeeper(tmp_path, {}, {"threshold": 0.9}, speaker_factory=FakeSpeaker)
    assert g2.enrolled and g2.threshold == 0.9
    g2.forget()
    assert not (tmp_path / "data" / "voiceprint.npz").exists()


def test_enrollment_rejects_bad_clips(tmp_path):
    g = Gatekeeper(tmp_path, {}, {}, frames_factory=FakeMic(silence(7)), speaker_factory=FakeSpeaker)
    g.speaker = FakeSpeaker()
    g.enroll_begin()
    g.enroll_record(0)
    assert wait_for(lambda: g.recorder.result is not None, 10)
    assert g.enroll_status()["result"]["reason"] == "too_short"
    g._frames_factory = FakeMic(np.concatenate([silence(0.3), other_words(), other_words(), silence(1.2)]))
    g.recorder._frames_factory = g._frames_factory
    g.enroll_record(0)
    assert wait_for(lambda: g.recorder.result and g.recorder.result["seq"] == 2)
    assert g.enroll_status()["result"]["reason"] == "too_long"   # "Ultron" alone, please


# ----------------------------------------------------------------------------- the strike rules in the API

class FakeGate:
    def __init__(self):
        self.verdict = (True, 0.8)
        self.enrolled = True
        self.id_cfg = {"max_strikes": 3}
        self.enrolling = False
        self.print = None
        self.seen = []

    @property
    def id_active(self):
        return self.enrolled

    def verify(self, audio):
        self.seen.append(len(audio))
        return self.verdict if self.enrolled else (None, None)

    def snapshot(self):
        return {"status": "ready", "enrolled": self.enrolled}

    def stop(self):
        pass


class FakeListener:
    def __init__(self, text="ouvre youtube", lang="fr"):
        self.status, self.state, self.text, self.lang = "ready", "idle", text, lang
        self.result, self.last_audio, self.seq = None, None, 0

    def transcribe(self, audio):
        return self.text, self.lang

    def start(self):
        self.seq += 1
        self.last_audio = np.ones(SR, np.float32)
        self.result = {"seq": self.seq, "text": self.text, "lang": self.lang, "reason": "ok"}
        return {"ok": True, "seq": self.seq}

    def poll(self):
        return {"state": "idle", "level": 0, "seq": self.seq, "result": self.result}

    def snapshot(self):
        return {"status": "ready"}


@pytest.fixture
def api(tmp_path):
    from api import Api
    (tmp_path / "config").mkdir()
    for f in ("settings.yaml", "apps.yaml"):
        shutil.copy(ROOT / "config" / f, tmp_path / "config" / f)
    a = Api(tmp_path)
    a._gate = FakeGate()
    a._listener = FakeListener()
    a.open_url = lambda url: None
    a._pushed = []
    a._push_js = lambda name, payload: a._pushed.append((name, payload))
    a.set_pin("2580")
    return a


LONG = np.ones(int(2.2 * SR), np.float32)    # "Ultron, ouvre YouTube"
SHORT = np.ones(int(0.8 * SR), np.float32)   # "Ultron"


def test_owner_one_breath_command(api):
    api._on_wake(LONG, {"kws": True})
    assert api._pushed == [("wake", {"mode": "command", "text": "ouvre youtube", "lang": "fr", "unlocked": False})]
    assert api._strikes == 0 and not api._locked


def test_just_ultron_then_the_command_is_judged_together(api):
    api._on_wake(SHORT, {"kws": False, "match": True})
    assert api._pushed[-1] == ("wake", {"mode": "listen", "locked": False})
    assert api._gate.seen == []                       # too short to judge alone
    api.start_listening()
    res = api.listen_status()["result"]
    assert res["reason"] == "ok" and res["text"] == "ouvre youtube"
    assert api._gate.seen == [SHORT.size + SR]          # "Ultron" + the command, together
    assert api._pending_wake is None


def test_strangers_shut_the_dashboard_then_pin_only(api):
    g = api._gate
    g.verdict = (False, 0.1)
    api._on_wake(LONG, {"kws": True})
    assert api._locked and api._lock_reason == "voice" and api._strikes == 1
    assert api._pushed[-1] == ("intruder", {"final": False, "strikes": 1, "max": 3})
    st = api.get_state()
    assert st["voice_unlock"] and st["messages"] == [] and st["lock_reason"] == "voice"
    assert api.send_message("ouvre youtube")["error"] == "locked"

    # a stranger who doesn't clearly say "Ultron" (only a fuzzy match) is just ignored
    api._on_wake(LONG, {"kws": False, "match": True})
    assert api._strikes == 1

    # push-to-talk by a stranger counts too
    assert api.start_listening()["ok"]
    res = api.listen_status()["result"]
    assert res["reason"] == "unknown_voice" and res["text"] == "" and api._strikes == 2

    api._on_wake(LONG, {"kws": True})
    assert api._strikes == 3 and api._lock_reason == "strikes"
    assert api._pushed[-1] == ("intruder", {"final": True, "strikes": 3, "max": 3})
    assert not api.get_state()["voice_unlock"]

    # now even the owner's voice is ignored: PIN only
    g.verdict = (True, 0.9)
    n = len(api._pushed)
    api._on_wake(LONG, {"kws": True})
    assert api._locked and len(api._pushed) == n
    assert api.start_listening()["error"] == "locked"
    assert api._wake_paused()

    assert api.unlock("2580")["ok"]
    assert not api._locked and api._strikes == 0 and api._lock_reason is None


def test_owner_voice_unlocks_and_resets_strikes(api):
    g = api._gate
    g.verdict = (False, 0.1)
    api._on_wake(LONG, {"kws": True})
    api._on_wake(LONG, {"kws": True})
    assert api._strikes == 2 and api._locked
    g.verdict = (True, 0.85)
    api._on_wake(LONG, {"kws": True})
    assert not api._locked and api._strikes == 0
    assert api._pushed[-1] == ("wake", {"mode": "command", "text": "ouvre youtube", "lang": "fr", "unlocked": True})


def test_owner_unlocks_by_voice_through_the_lock_screen(api):
    api.lock()
    assert api.get_state()["voice_unlock"]
    assert api.start_listening()["ok"]
    res = api.listen_status()["result"]
    assert res["unlocked"] is True and res["text"] == "ouvre youtube" and not api._locked
    assert api.send_message(res["text"], source="voice")["ok"]


def test_without_voice_id_everyone_is_accepted_but_pin_still_needed(api):
    api._gate.enrolled = False
    api._on_wake(LONG, {"kws": True})
    assert api._pushed[-1][1]["mode"] == "command" and api._strikes == 0
    api.lock()
    assert not api.get_state()["voice_unlock"]
    assert api.start_listening()["error"] == "locked"


def test_wake_rests_while_ultron_speaks(api):
    class V:
        speaking = True

        def stop(self):
            pass
    real = api._voice
    api._voice = V()
    assert api._wake_paused()
    api._voice = real
    assert api._wake_paused()            # short tail after speech
    api._last_spoke = 0
    assert not api._wake_paused()


def test_voice_setup_needs_the_pin(api):
    assert api.voiceid_begin("0000")["error"] == "wrong_pin"
    assert api.voiceid_forget("0000")["error"] == "wrong_pin"


def test_show_dashboard_command(api):
    for text in ("Ultron, show yourself", "montre-toi", "ouvre le tableau de bord"):
        r = api.send_message(text)
        assert r["action"] == "dashboard" and r["silent"], text


@pytest.mark.parametrize("raw,out", [
    ("Ultron, ouvre YouTube", "ouvre YouTube"),
    ("Altron ouvre Spotify", "ouvre Spotify"),
    ("Hey Ultron! timer 5 minutes", "timer 5 minutes"),
    ("ultrons, quelle heure est-il", "quelle heure est-il"),
    ("ultra marathon", "ultra marathon"),
])
def test_strip_wake_variants(raw, out):
    from router import strip_wake
    assert strip_wake(raw) == out

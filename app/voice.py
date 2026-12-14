"""Ultron's deep voice: Piper text-to-speech (offline) + a "deep & metallic" audio filter.

How the deep voice works
------------------------
1. Piper speaks the sentence slightly *faster* than normal (length_scale × pitch).
2. We then play it back *slower* by resampling. This lowers the pitch and the
   "size" of the voice (formants) together, like a bigger chest, and brings the speed
   back to normal. No heavy audio library is needed, only numpy.
3. A light bass boost, a subtle metallic ring and a short room echo finish the effect.

Audio is streamed sentence by sentence, so Ultron starts talking quickly.
"""
from __future__ import annotations

import queue
import re
import threading
import time
from collections import deque
from pathlib import Path
from typing import Callable, Iterable

import numpy as np

OUT_SR = 22050  # playback sample rate

DEFAULTS = {
    "pitch": 0.84,     # < 1 = deeper. 0.84 ≈ 3 semitones down, 0.79 ≈ 4
    "speed": 1.0,      # > 1 = faster speech
    "bass": 0.35,      # 0..1 low-end boost
    "metal": 0.30,     # 0..1 metallic / robotic colour
    "reverb": 0.20,    # 0..1 room echo
    "volume": 0.90,    # 0..1
}


# ----------------------------------------------------------------------------- DSP

def _lowpass_fir(cutoff: float, sr: int, taps: int = 129) -> np.ndarray:
    n = np.arange(taps) - (taps - 1) / 2
    h = np.sinc(2 * cutoff / sr * n) * np.hamming(taps)
    return (h / h.sum()).astype(np.float32)


def _delay(x: np.ndarray, samples: int) -> np.ndarray:
    if samples <= 0:
        return x
    out = np.zeros_like(x)
    out[samples:] = x[:-samples]
    return out


def ultronize(x: np.ndarray, sr: int, pitch: float = DEFAULTS["pitch"], bass: float = DEFAULTS["bass"],
              metal: float = DEFAULTS["metal"], reverb: float = DEFAULTS["reverb"],
              volume: float = DEFAULTS["volume"], out_sr: int = OUT_SR, tail: float = 0.18) -> np.ndarray:
    """Turn a clean voice (float32, -1..1) into Ultron's voice at `out_sr`."""
    x = np.asarray(x, dtype=np.float32).ravel()
    if x.size == 0:
        return x
    # 1. pitch + formants down: interpret the audio at sr*pitch, resample to out_sr
    src_rate = sr * float(pitch)
    n_out = max(1, int(round(x.size * out_sr / src_rate)))
    t_out = np.arange(n_out, dtype=np.float64) * (src_rate / out_sr)
    y = np.interp(t_out, np.arange(x.size), x).astype(np.float32)

    # room for the echo to ring out
    y = np.concatenate([y, np.zeros(int(out_sr * tail), dtype=np.float32)])

    # 2. bass boost: add a low-passed copy
    if bass > 0:
        low = np.convolve(y, _lowpass_fir(220, out_sr), mode="same")
        y = y + 1.6 * bass * low

    # 3. metal: short feed-forward comb (resonant "helmet" ring) + a touch of ring modulation
    if metal > 0:
        d = int(out_sr * 0.0062)
        g = 0.55 * metal
        comb = y + g * _delay(y, d) + g * g * _delay(y, 2 * d) + g ** 3 * _delay(y, 3 * d)
        t = np.arange(y.size) / out_sr
        ring = y * np.sin(2 * np.pi * 52.0 * t).astype(np.float32)
        y = (1 - 0.35 * metal) * comb + 0.35 * metal * ring

    # 4. reverb: a few decaying early reflections
    if reverb > 0:
        wet = np.zeros_like(y)
        for ms, gain in ((23, .55), (37, .45), (53, .38), (79, .3), (113, .22), (151, .15)):
            wet += gain * _delay(y, int(out_sr * ms / 1000))
        y = y + 0.55 * reverb * wet

    # 5. level: normalise, soft-clip, gentle fade-out
    peak = float(np.max(np.abs(y))) or 1.0
    y = np.tanh(1.15 * y / peak) / np.tanh(1.15) * float(volume) * 0.92
    fade = min(y.size, int(out_sr * 0.03))
    if fade:
        y[-fade:] *= np.linspace(1, 0, fade, dtype=np.float32)
    return y.astype(np.float32)


# ----------------------------------------------------------------------------- text

_EMOJI = re.compile("[\U0001F000-\U0001FAFF☀-➿️]")
_TIME = re.compile(r"\b(\d{1,2}):(\d{2})\b")


def clean_text(text: str, lang: str) -> str:
    """Make text pleasant to speak: no markdown, no emojis, French-friendly times."""
    t = _EMOJI.sub("", text)
    t = re.sub(r"[*_#`>|~]+", " ", t)
    t = re.sub(r"https?://\S+", "", t)
    t = t.replace("«", "").replace("»", "").replace("·", ",").replace("→", ",")
    if lang == "fr":
        t = _TIME.sub(lambda m: f"{int(m.group(1))} heures {m.group(2) if m.group(2) != '00' else ''}".strip(), t)
    return re.sub(r"\s+", " ", t).strip()


# ----------------------------------------------------------------------------- engines

class PiperEngine:
    """Loads Piper voices lazily. synth(text, lang, length_scale) yields (audio, sr) per sentence."""

    def __init__(self, models: dict[str, Path]):
        try:
            from piper_tts import PiperVoice, SynthesisConfig
        except ImportError:
            from piper import PiperVoice, SynthesisConfig  # older package name
        self._Voice, self._Cfg = PiperVoice, SynthesisConfig
        self.models = {k: Path(v) for k, v in models.items() if v and Path(v).exists()}
        self._loaded: dict[str, object] = {}

    def languages(self) -> list[str]:
        return list(self.models)

    def load(self, lang: str):
        if lang not in self._loaded:
            self._loaded[lang] = self._Voice.load(str(self.models[lang]))
        return self._loaded[lang]

    def synth(self, text: str, lang: str, length_scale: float) -> Iterable[tuple[np.ndarray, int]]:
        voice = self.load(lang if lang in self.models else next(iter(self.models)))
        cfg = self._Cfg(length_scale=length_scale, noise_scale=0.6, noise_w_scale=0.8, normalize_audio=True)
        for chunk in voice.synthesize(text, syn_config=cfg):
            yield chunk.audio_float_array.astype(np.float32), chunk.sample_rate


class SoundDevicePlayer:
    """Gapless streaming output; keeps a live loudness level for the orb animation."""

    def __init__(self, sr: int = OUT_SR):
        import sounddevice as sd
        self._sd = sd
        self.sr = sr
        self._buf: deque[np.ndarray] = deque()
        self._lock = threading.Lock()
        self._stream = None
        self._idle_since = time.time()
        self.level = 0.0

    def _callback(self, outdata, frames, _time, _status):
        out = np.zeros(frames, dtype=np.float32)
        filled = 0
        with self._lock:
            while filled < frames and self._buf:
                chunk = self._buf[0]
                take = min(frames - filled, chunk.size)
                out[filled:filled + take] = chunk[:take]
                filled += take
                if take == chunk.size:
                    self._buf.popleft()
                else:
                    self._buf[0] = chunk[take:]
        outdata[:, 0] = out
        rms = float(np.sqrt(np.mean(out ** 2))) if filled else 0.0
        self.level = 0.6 * self.level + 0.4 * min(1.0, rms * 4)
        if filled:
            self._idle_since = time.time()

    def push(self, audio: np.ndarray) -> None:
        with self._lock:
            self._buf.append(audio)
        if self._stream is None:
            self._stream = self._sd.OutputStream(samplerate=self.sr, channels=1, dtype="float32",
                                                 blocksize=1024, callback=self._callback)
            self._stream.start()

    def clear(self) -> None:
        with self._lock:
            self._buf.clear()
        self.level = 0.0

    def busy(self) -> bool:
        with self._lock:
            return bool(self._buf)

    def close_if_idle(self, seconds: float = 3.0) -> None:
        if self._stream is not None and not self.busy() and time.time() - self._idle_since > seconds:
            self._stream.stop()
            self._stream.close()
            self._stream = None
            self.level = 0.0


# ----------------------------------------------------------------------------- Voice

class Voice:
    """Public interface used by the API: say(), stop(), speaking, level, status."""

    def __init__(self, models_dir: Path, cfg: dict | None = None,
                 engine_factory: Callable[[], object] | None = None,
                 player_factory: Callable[[], object] | None = None):
        cfg = cfg or {}
        self.settings = {k: float(cfg.get(k, v)) for k, v in DEFAULTS.items()}
        self.enabled = cfg.get("enabled", True)
        models_dir = Path(models_dir)
        self._models = {
            "en": models_dir / cfg.get("en", "en_GB-alan-medium.onnx"),
            "fr": models_dir / cfg.get("fr", "fr_FR-tom-medium.onnx"),
        }
        self._engine_factory = engine_factory or (lambda: PiperEngine(self._models))
        self._player_factory = player_factory or SoundDevicePlayer
        self.status = "off" if not self.enabled else "idle"
        self.error: str | None = None
        self._engine = None
        self._player = None
        self._jobs: queue.Queue = queue.Queue()
        self._gen = 0
        self._synth_active = False

    # -- lifecycle
    def start(self) -> None:
        if self.status != "idle":
            return
        self.status = "loading"
        threading.Thread(target=self._run, daemon=True, name="voice").start()

    def _init(self) -> None:
        try:
            self._engine = self._engine_factory()
            langs = self._engine.languages()
            if not langs:
                self.status = "not_installed"
                return
            for lang in langs:  # warm up so the first sentence is fast
                self._engine.load(lang)
            self._player = self._player_factory()
            self.status = "ready"
        except Exception as exc:  # noqa: BLE001 - shown on the dashboard
            self.status, self.error = "error", str(exc)
            print(f"[voice] {exc}")

    def _run(self) -> None:
        self._init()
        while self.status == "ready":
            try:
                gen, text, lang = self._jobs.get(timeout=1.0)
            except queue.Empty:
                self._player.close_if_idle()
                continue
            if gen != self._gen:
                continue
            self._synth_active = True
            try:
                s = self.settings
                ls = (1.0 / max(0.5, s["speed"])) * s["pitch"]
                for audio, sr in self._engine.synth(clean_text(text, lang), lang, ls):
                    if gen != self._gen:
                        break
                    self._player.push(ultronize(audio, sr, s["pitch"], s["bass"], s["metal"], s["reverb"], s["volume"]))
            except Exception as exc:  # noqa: BLE001
                print(f"[voice] synth failed: {exc}")
            finally:
                self._synth_active = False

    # -- public
    @property
    def ready(self) -> bool:
        return self.status == "ready"

    @property
    def speaking(self) -> bool:
        return self.ready and (self._synth_active or self._player.busy() or not self._jobs.empty())

    @property
    def level(self) -> float:
        return float(getattr(self._player, "level", 0.0)) if self.ready else 0.0

    def say(self, text: str, lang: str = "en") -> bool:
        """Speak `text`, interrupting anything Ultron is currently saying."""
        if not self.ready or not text or not text.strip():
            return False
        self.stop()
        self._jobs.put((self._gen, text, lang))
        return True

    def stop(self) -> None:
        self._gen += 1
        while not self._jobs.empty():
            try:
                self._jobs.get_nowait()
            except queue.Empty:
                break
        if self._player:
            self._player.clear()

    def snapshot(self) -> dict:
        return {"status": self.status, "error": self.error,
                "voices": {k: v.stem for k, v in self._models.items() if v.exists()}}

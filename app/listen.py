"""Ultron's ears: record from the microphone and turn speech into text, offline.

- Recording stops by itself when you stop talking (simple energy detector with an
  automatic noise-level calibration), or when you click the mic again.
- Speech-to-text: faster-whisper ("small" model, int8, CPU), French or English only:
  the language is chosen automatically between the two.
"""
from __future__ import annotations

import queue
import re
import threading
import time
from pathlib import Path
from typing import Callable, Iterator

import numpy as np

SR = 16000
FRAME = 480  # 30 ms

DEFAULTS = {
    "model": "small",          # "base" = faster, "small" = more accurate (recommended)
    "max_seconds": 15.0,       # longest single request
    "wait_seconds": 6.0,       # give up if you say nothing for this long
    "silence_seconds": 0.9,    # pause that ends your sentence
    "beam_size": 1,            # 1 = fastest; 3 = a bit more accurate, slower
    "threads": 4,
    "languages": ["fr", "en"],
}

HOTWORDS = "Ultron, Spotify, YouTube, Chrome, Rabat, Salé, minuteur, rappelle-moi, objectif"

# Things Whisper sometimes "hears" in silence or noise
HALLUCINATIONS = re.compile(
    r"^(merci( beaucoup)?|thank you( for watching| very much)?|thanks for watching|"
    r"sous-titr.*|.*amara\.org.*|subtitles by.*|you|bye|\.+|…)[\s.!?]*$",
    re.IGNORECASE,
)


# ----------------------------------------------------------------------------- endpointing

class Endpointer:
    """Decides when you started and stopped talking, from 30 ms frames."""

    def __init__(self, silence_seconds: float, wait_seconds: float, max_seconds: float):
        fps = SR / FRAME
        self.silence_frames = int(silence_seconds * fps)
        self.wait_frames = int(wait_seconds * fps)
        self.max_frames = int(max_seconds * fps)
        self.calib_frames = 8  # first 240 ms = room noise
        self.frames = 0
        self.noise: list[float] = []
        self.threshold = 0.015
        self.loud_run = 0
        self.quiet_run = 0
        self.started = False
        self.level = 0.0

    def feed(self, frame: np.ndarray) -> str | None:
        """Returns None (keep going), 'done' (speech ended) or 'no_speech' / 'max'."""
        rms = float(np.sqrt(np.mean(frame.astype(np.float32) ** 2))) if frame.size else 0.0
        self.level = 0.5 * self.level + 0.5 * min(1.0, rms * 12)
        self.frames += 1
        if self.frames <= self.calib_frames:
            self.noise.append(rms)
            if self.frames == self.calib_frames:
                self.threshold = max(0.012, float(np.median(self.noise)) * 3.0)
            return None
        if not self.started:
            self.loud_run = self.loud_run + 1 if rms > self.threshold else 0
            if self.loud_run >= 3:
                self.started = True
            elif self.frames >= self.wait_frames:
                return "no_speech"
        else:
            self.quiet_run = self.quiet_run + 1 if rms < self.threshold * 0.7 else 0
            if self.quiet_run >= self.silence_frames:
                return "done"
        if self.frames >= self.max_frames:
            return "max" if self.started else "no_speech"
        return None


# ----------------------------------------------------------------------------- microphone

def microphone_frames(stop: threading.Event, device=None) -> Iterator[np.ndarray]:
    """Yield 30 ms float32 frames from the default (or chosen) microphone until `stop` is set."""
    import sounddevice as sd

    q: queue.Queue = queue.Queue()

    def cb(indata, frames, _time, _status):
        q.put(indata[:, 0].copy())

    with sd.InputStream(samplerate=SR, channels=1, dtype="float32", blocksize=FRAME,
                        device=device, callback=cb):
        while not stop.is_set():
            try:
                yield q.get(timeout=0.5)
            except queue.Empty:
                continue


# ----------------------------------------------------------------------------- speech to text

class WhisperTranscriber:
    def __init__(self, model_dir: Path, size: str, threads: int, beam_size: int, languages: list[str]):
        from faster_whisper import WhisperModel

        local = Path(model_dir) / size
        source = str(local) if (local / "model.bin").exists() else size  # downloads if missing
        self.model = WhisperModel(source, device="cpu", compute_type="int8", cpu_threads=threads,
                                  download_root=str(model_dir))
        self.beam_size = beam_size
        self.languages = languages or ["fr", "en"]

    def pick_language(self, audio: np.ndarray) -> str:
        try:
            _, _, probs = self.model.detect_language(audio)
            scores = {code: p for code, p in probs if code in self.languages}
            if scores:
                return max(scores, key=scores.get)
        except Exception:  # noqa: BLE001 - older faster-whisper
            pass
        return self.languages[0]

    def __call__(self, audio: np.ndarray) -> tuple[str, str]:
        lang = self.pick_language(audio)
        segments, _info = self.model.transcribe(
            audio, language=lang, beam_size=self.beam_size, vad_filter=True,
            condition_on_previous_text=False, without_timestamps=True, hotwords=HOTWORDS,
        )
        return " ".join(s.text.strip() for s in segments).strip(), lang


def clean_transcript(text: str) -> str:
    text = re.sub(r"\s+", " ", text or "").strip()
    if not text or HALLUCINATIONS.match(text):
        return ""
    return text


# ----------------------------------------------------------------------------- Listener

class Listener:
    """Used by the API: start(), stop(), cancel(), poll()."""

    def __init__(self, model_dir: Path, cfg: dict | None = None,
                 transcriber_factory: Callable[[], Callable[[np.ndarray], tuple[str, str]]] | None = None,
                 frames_factory: Callable[[threading.Event], Iterator[np.ndarray]] | None = None):
        cfg = cfg or {}
        self.cfg = {**DEFAULTS, **{k: v for k, v in cfg.items() if k in DEFAULTS}}
        self.enabled = cfg.get("enabled", True)
        self.device = cfg.get("device")
        self._model_dir = Path(model_dir)
        self._transcriber_factory = transcriber_factory or (lambda: WhisperTranscriber(
            self._model_dir, self.cfg["model"], int(self.cfg["threads"]),
            int(self.cfg["beam_size"]), list(self.cfg["languages"])))
        self._frames_factory = frames_factory or (lambda stop: microphone_frames(stop, self.device))
        self.status = "idle" if self.enabled else "off"
        self.error: str | None = None
        self.state = "idle"          # idle | listening | transcribing
        self.level = 0.0
        self.seq = 0
        self.result: dict | None = None
        self._transcribe = None
        self._model_lock = threading.Lock()   # the wake word path also uses the model
        self.last_audio: np.ndarray | None = None
        self._stop = threading.Event()
        self._cancel = threading.Event()
        self._lock = threading.Lock()

    # -- lifecycle
    def load_async(self) -> None:
        if self.status != "idle":
            return
        self.status = "loading"
        threading.Thread(target=self._load, daemon=True, name="whisper-load").start()

    def _load(self) -> None:
        try:
            t0 = time.time()
            self._transcribe = self._transcriber_factory()
            self.status = "ready"
            print(f"[listen] speech model ready in {time.time() - t0:.1f}s")
        except Exception as exc:  # noqa: BLE001
            self.status, self.error = "error", str(exc)
            print(f"[listen] {exc}")

    # -- public
    def start(self) -> dict:
        with self._lock:
            if self.status != "ready":
                return {"ok": False, "error": self.status}
            if self.state != "idle":
                return {"ok": False, "error": "busy"}
            self.seq += 1
            self.state, self.result, self.level = "listening", None, 0.0
            self._stop.clear()
            self._cancel.clear()
            seq = self.seq
        threading.Thread(target=self._session, args=(seq,), daemon=True, name="listen").start()
        return {"ok": True, "seq": seq}

    def stop(self) -> None:
        """Stop recording now and transcribe what was said."""
        self._stop.set()

    def cancel(self) -> None:
        self._cancel.set()
        self._stop.set()

    def transcribe(self, audio: np.ndarray) -> tuple[str, str | None]:
        """Transcribe a clip outside a session (used for "Ultron, <command>" in one breath)."""
        if self.status != "ready":
            return "", None
        with self._model_lock:
            text, lang = self._transcribe(np.asarray(audio, dtype=np.float32))
        return clean_transcript(text), lang

    def poll(self) -> dict:
        return {"state": self.state, "level": round(self.level, 3), "seq": self.seq, "result": self.result}

    def snapshot(self) -> dict:
        return {"status": self.status, "error": self.error, "state": self.state, "model": self.cfg["model"]}

    # -- one listening session
    def _finish(self, seq: int, **result) -> None:
        self.result = {"seq": seq, **result}
        self.level = 0.0
        self.state = "idle"

    def _session(self, seq: int) -> None:
        ep = Endpointer(self.cfg["silence_seconds"], self.cfg["wait_seconds"], self.cfg["max_seconds"])
        frames: list[np.ndarray] = []
        reason = "stopped"
        try:
            for frame in self._frames_factory(self._stop):
                frames.append(frame)
                r = ep.feed(frame)
                self.level = ep.level
                if r:
                    reason = r
                    break
                if self._stop.is_set():
                    break
        except Exception as exc:  # noqa: BLE001 - e.g. no microphone / privacy setting
            return self._finish(seq, text="", lang=None, reason="mic_error", error=str(exc))
        finally:
            self._stop.set()

        if self._cancel.is_set():
            return self._finish(seq, text="", lang=None, reason="cancelled")
        if reason == "no_speech" or not ep.started:
            return self._finish(seq, text="", lang=None, reason="no_speech")

        self.state, self.level = "transcribing", 0.0
        audio = np.concatenate(frames).astype(np.float32)
        self.last_audio = audio
        try:
            t0 = time.time()
            with self._model_lock:
                text, lang = self._transcribe(audio)
            text = clean_transcript(text)
            print(f"[listen] {audio.size / SR:.1f}s of audio → {time.time() - t0:.1f}s: {text!r} ({lang})")
            self._finish(seq, text=text, lang=lang, reason="ok" if text else "no_speech",
                         seconds=round(time.time() - t0, 2))
        except Exception as exc:  # noqa: BLE001
            self._finish(seq, text="", lang=None, reason="error", error=str(exc))

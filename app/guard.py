"""Step 5: Ultron only obeys you.

Three parts, all offline:

1. Wake word "Ultron". Two detectors listen at the same time:
   - an English keyword spotter (sherpa-onnx, 3 MB, always on, very light),
   - a match against *your own* "Ultron" recordings made during voice set-up,
     so it also works with a French pronunciation.
   Only the start of a sentence counts: "Ultron, open Spotify" wakes him,
   "I watched Ultron yesterday" doesn't.

2. Voice ID. A speaker model (CAM++, 28 MB) turns a few seconds of speech into
   a "voiceprint". Each request is compared with yours; anything else is ignored.
   The voiceprint is stored only in data/voiceprint.npz.

3. The strike rule lives in api.py: an unknown voice locks the dashboard until
   you speak; after 3 failed voice checks in a row only the PIN can unlock it.
"""
from __future__ import annotations

import json
import queue
import threading
import time
from collections import deque
from pathlib import Path
from typing import Callable, Iterator

import numpy as np

from listen import SR, FRAME, Endpointer, microphone_frames

WAKE_DEFAULTS = {
    "enabled": True,
    "silence_seconds": 0.7,   # pause that ends "Ultron, …"
    "max_seconds": 10.0,
    "threads": 1,
    "kws_threshold": "auto",  # keyword spotter strictness (0.05-0.4); auto = set during voice set-up
    "match": "auto",          # your-own-"Ultron" match distance; auto = set during voice set-up
}
ID_DEFAULTS = {
    "enabled": True,
    "threshold": "auto",      # 0.25-0.7, higher = stricter; auto = set during voice set-up
    "max_strikes": 3,
}

# How the English keyword model spells the sound "Ultron" (BPE tokens of ULTRON and ALTRON).
KWS_KEYWORDS = ["▁ UL T RO N", "▁A L T RO N"]
KWS_DEFAULT_THRESHOLD = 0.15
SPEAKER_MODEL = "3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx"

# What you read during voice set-up. "wake" = the word alone; "cmd" starts with it; "other" doesn't.
ENROLL_PROMPTS = [
    {"kind": "wake", "text": "Ultron"},
    {"kind": "wake", "text": "Ultron"},
    {"kind": "wake", "text": "Ultron"},
    {"kind": "cmd", "text": "Ultron, what's the weather in Rabat today?"},
    {"kind": "cmd", "text": "Ultron, mets un minuteur de dix minutes, s'il te plaît."},
    {"kind": "other", "text": "I'd like to listen to some music while I work tonight."},
    {"kind": "other", "text": "Bonjour, c'est moi. Tu reconnais ma voix maintenant ?"},
]


def _num(v):
    return float(v) if isinstance(v, (int, float)) and not isinstance(v, bool) else None


# ----------------------------------------------------------------------------- features (numpy only)

def _mel_bank(n_fft: int = 512, n_mels: int = 26, fmin: float = 60.0, fmax: float = 7600.0) -> np.ndarray:
    mel = lambda f: 2595 * np.log10(1 + f / 700)
    hz = lambda m: 700 * (10 ** (m / 2595) - 1)
    pts = hz(np.linspace(mel(fmin), mel(fmax), n_mels + 2))
    bins = np.floor((n_fft + 1) * pts / SR).astype(int)
    fb = np.zeros((n_mels, n_fft // 2 + 1))
    for i in range(1, n_mels + 1):
        a, b, c = bins[i - 1], bins[i], bins[i + 1]
        if b > a:
            fb[i - 1, a:b] = (np.arange(a, b) - a) / (b - a)
        if c > b:
            fb[i - 1, b:c] = (c - np.arange(b, c)) / (c - b)
    return fb


_FB = _mel_bank()
_DCT = np.cos(np.pi / 26 * (np.arange(26)[None, :] + 0.5) * np.arange(1, 13)[:, None])  # c1..c12


def mfcc(audio: np.ndarray) -> np.ndarray:
    """12 cepstral coefficients per 10 ms, mean-normalised (frames x 12)."""
    a = np.asarray(audio, dtype=np.float32)
    if a.size < 400:
        a = np.pad(a, (0, 400 - a.size))
    a = np.append(a[0], a[1:] - 0.97 * a[:-1])
    n = 1 + (a.size - 400) // 160
    idx = np.arange(400)[None, :] + 160 * np.arange(n)[:, None]
    frames = a[idx] * np.hamming(400)
    power = np.abs(np.fft.rfft(frames, 512)) ** 2
    logmel = np.log(power @ _FB.T + 1e-8)
    c = logmel @ _DCT.T
    return c - c.mean(axis=0)


def trim(audio: np.ndarray, rel: float = 0.12) -> np.ndarray:
    """Cut leading/trailing silence (keeps 60 ms around the speech)."""
    a = np.asarray(audio, dtype=np.float32)
    if a.size < FRAME:
        return a
    n = a.size // 160
    rms = np.sqrt(np.mean(a[: n * 160].reshape(n, 160) ** 2, axis=1))
    thr = max(0.008, rms.max() * rel)
    on = np.flatnonzero(rms > thr)
    if on.size == 0:
        return a[:0]
    s, e = max(0, on[0] - 6), min(n, on[-1] + 7)
    return a[s * 160: e * 160]


def dtw_start(template: np.ndarray, utt: np.ndarray) -> float:
    """How well `utt` *begins* with `template` (lower = closer). Open end on the utterance."""
    n, m = len(template), len(utt)
    if n < 5 or m < 5:
        return float("inf")
    m = min(m, int(n * 2.2))
    cost = np.sqrt(((template[:, None, :] - utt[None, :m, :]) ** 2).sum(-1))
    D = np.full((n, m), np.inf)
    D[0] = np.cumsum(cost[0])
    for i in range(1, n):
        prev = D[i - 1]
        diag = np.concatenate(([np.inf], prev[:-1]))
        row = cost[i] + np.minimum(prev, diag)
        for j in range(1, m):  # horizontal moves are sequential
            v = cost[i, j] + D[i, j - 1]
            if v < row[j]:
                row[j] = v
        D[i] = row
    lo = max(1, int(n * 0.55))
    ends = np.arange(lo, m)
    if ends.size == 0:
        return float("inf")
    return float(np.min(D[n - 1, ends] / (n + ends + 1)))


# ----------------------------------------------------------------------------- models

def _find(model_dir: Path, pattern: str) -> Path | None:
    hits = sorted(Path(model_dir).rglob(pattern))
    return hits[0] if hits else None


class KeywordSpotter:
    """Streaming "Ultron" detector (sherpa-onnx zipformer, English)."""

    def __init__(self, model_dir: Path, threshold: float = KWS_DEFAULT_THRESHOLD, threads: int = 1):
        import sherpa_onnx

        files = {k: _find(model_dir, f"{k}-*.int8.onnx") or _find(model_dir, f"{k}-*.onnx")
                 for k in ("encoder", "decoder", "joiner")}
        tokens = _find(model_dir, "tokens.txt")
        if not tokens or not all(files.values()):
            raise FileNotFoundError(f"keyword model missing in {model_dir}")
        kw_file = tokens.parent / "ultron_keywords.txt"
        kw_file.write_text("".join(f"{k} :2.0 #{threshold:.3f} @ULTRON\n" for k in KWS_KEYWORDS), encoding="utf-8")
        self._kws = sherpa_onnx.KeywordSpotter(
            tokens=str(tokens), encoder=str(files["encoder"]), decoder=str(files["decoder"]),
            joiner=str(files["joiner"]), keywords_file=str(kw_file), num_threads=threads)
        self.threshold = threshold
        self._stream = self._kws.create_stream()

    def feed(self, frame: np.ndarray) -> bool:
        self._stream.accept_waveform(SR, np.asarray(frame, dtype=np.float32))
        hit = False
        while self._kws.is_ready(self._stream):
            self._kws.decode_stream(self._stream)
            if self._kws.get_result(self._stream):
                hit = True
                self._kws.reset_stream(self._stream)
        return hit

    def reset(self) -> None:
        self._stream = self._kws.create_stream()

    def detect(self, audio: np.ndarray) -> bool:
        """Offline check of a whole clip (used to calibrate during voice set-up)."""
        self.reset()
        a = np.concatenate([np.zeros(4000, np.float32), np.asarray(audio, np.float32), np.zeros(8000, np.float32)])
        hit = any(self.feed(a[i:i + FRAME]) for i in range(0, a.size, FRAME))
        self.reset()
        return hit


class SpeakerId:
    """Speech -> 512-number voiceprint (CAM++ via sherpa-onnx)."""

    def __init__(self, model_path: Path, threads: int = 1):
        import sherpa_onnx

        cfg = sherpa_onnx.SpeakerEmbeddingExtractorConfig(model=str(model_path), num_threads=threads)
        self._ex = sherpa_onnx.SpeakerEmbeddingExtractor(cfg)
        self._lock = threading.Lock()

    def embed(self, audio: np.ndarray) -> np.ndarray:
        with self._lock:
            s = self._ex.create_stream()
            s.accept_waveform(sample_rate=SR, waveform=np.asarray(audio, dtype=np.float32))
            s.input_finished()
            e = np.asarray(self._ex.compute(s), dtype=np.float32)
        return e / (np.linalg.norm(e) + 1e-9)


# ----------------------------------------------------------------------------- the voiceprint file

class Voiceprint:
    def __init__(self, profile: np.ndarray, templates: list[np.ndarray], meta: dict):
        self.profile = profile / (np.linalg.norm(profile) + 1e-9)
        self.templates = templates
        self.meta = meta

    def similarity(self, emb: np.ndarray) -> float:
        return float(self.profile @ emb)

    def wake_distance(self, audio: np.ndarray) -> float:
        if not self.templates:
            return float("inf")
        feats = mfcc(trim(audio)[: int(SR * 2.2)])
        return min(dtw_start(t, feats) for t in self.templates)

    @property
    def wake_seconds(self) -> float:
        return float(self.meta.get("wake_seconds", 0.8))

    def save(self, path: Path) -> None:
        path.parent.mkdir(parents=True, exist_ok=True)
        arrays = {f"t{i}": t for i, t in enumerate(self.templates)}
        tmp = path.with_suffix(".tmp.npz")
        np.savez(tmp, profile=self.profile, meta=np.array(json.dumps(self.meta)), **arrays)
        tmp.replace(path)

    @classmethod
    def load(cls, path: Path) -> "Voiceprint | None":
        if not Path(path).exists():
            return None
        with np.load(path, allow_pickle=False) as z:
            templates = [z[k] for k in sorted((k for k in z.files if k.startswith("t")), key=lambda k: int(k[1:]))]
            return cls(z["profile"], templates, json.loads(str(z["meta"])))


def build_voiceprint(clips: list[np.ndarray], speaker: SpeakerId,
                     kws_factory: Callable[[float], KeywordSpotter] | None = None) -> Voiceprint:
    """Turn the set-up recordings (in ENROLL_PROMPTS order) into a calibrated voiceprint."""
    kinds = [p["kind"] for p in ENROLL_PROMPTS]
    wake = [trim(c) for c, k in zip(clips, kinds) if k == "wake"]
    cmds = [trim(c) for c, k in zip(clips, kinds) if k == "cmd"]
    others = [trim(c) for c, k in zip(clips, kinds) if k == "other"]

    # voiceprint: every sentence + all the "Ultron"s glued together
    parts = cmds + others + [np.concatenate(wake)]
    embs = np.stack([speaker.embed(p) for p in parts])
    profile = embs.mean(0)
    loo = [float(embs[i] @ (lambda v: v / np.linalg.norm(v))(np.delete(embs, i, 0).mean(0))) for i in range(len(embs))]
    threshold = float(np.clip(min(loo) - 0.2, 0.28, 0.5))

    # "Ultron" templates and how close they are to each other vs to other sentences
    templates = [mfcc(w) for w in wake]
    pos = [dtw_start(templates[i], mfcc(x[: int(SR * 2.2)]))
           for i in range(len(templates)) for x in wake[:i] + wake[i + 1:] + cmds]
    neg = [dtw_start(t, mfcc(x[: int(SR * 2.2)])) for t in templates for x in others]
    pmax, nmin = max(pos), min(neg)
    match = (pmax + nmin) / 2 if pmax < nmin else pmax * 1.05
    match = float(min(match, pmax * 1.25))

    # can the English keyword spotter hear *your* "Ultron"? find the strictest setting that does
    kws_threshold, kws_hits = None, 0
    if kws_factory:
        for th in (0.3, 0.25, 0.2, 0.15, 0.1, 0.07):
            try:
                kws = kws_factory(th)
            except Exception:  # noqa: BLE001
                break
            hits = sum(kws.detect(w) for w in wake + cmds)
            if hits >= max(2, len(wake + cmds) - 2):
                kws_threshold, kws_hits = th, hits
                break
    meta = {
        "created": time.time(), "threshold": threshold, "consistency": round(min(loo), 3),
        "match": match, "match_pos": round(pmax, 3), "match_neg": round(nmin, 3),
        "kws_threshold": kws_threshold, "kws_hits": kws_hits, "kws_total": len(wake + cmds),
        "wake_seconds": float(np.mean([w.size / SR for w in wake])),
    }
    return Voiceprint(profile, templates, meta)


# ----------------------------------------------------------------------------- always-on watcher

class WakeWatcher:
    """Cuts the microphone stream into utterances and reports the ones that start with "Ultron".

    on_wake(audio, info) is called in a worker thread; info = {"kws": bool, "match": float}.
    """

    def __init__(self, frames_factory: Callable[[threading.Event], Iterator[np.ndarray]],
                 on_wake: Callable[[np.ndarray, dict], None], paused: Callable[[], bool],
                 kws: KeywordSpotter | None = None, matcher: Callable[[np.ndarray], bool] | None = None,
                 silence_seconds: float = 0.7, max_seconds: float = 10.0):
        self._frames_factory = frames_factory
        self._on_wake = on_wake
        self._paused = paused
        self.kws = kws
        self.matcher = matcher
        self.silence_frames = int(silence_seconds * SR / FRAME)
        self.max_frames = int(max_seconds * SR / FRAME)
        self._stop = threading.Event()
        self._jobs: queue.Queue = queue.Queue(maxsize=2)
        self.level = 0.0
        self.error: str | None = None
        self.running = False
        self._thread: threading.Thread | None = None

    def start(self) -> None:
        self._stop.clear()
        self._thread = threading.Thread(target=self._run, daemon=True, name="wake")
        self._thread.start()
        threading.Thread(target=self._worker, daemon=True, name="wake-worker").start()

    def stop(self) -> None:
        self._stop.set()
        try:
            self._jobs.put_nowait(None)
        except queue.Full:
            pass

    def join(self, timeout: float = 2.0) -> None:
        if self._thread:
            self._thread.join(timeout)

    def _worker(self) -> None:
        while not self._stop.is_set():
            job = self._jobs.get()
            if job is None:
                break
            try:
                self._on_wake(*job)
            except Exception as exc:  # noqa: BLE001
                print(f"[wake] {exc}")

    def _reset(self):
        if self.kws:
            self.kws.reset()

    def _run(self) -> None:
        noise = 0.006
        pre: deque = deque(maxlen=10)         # 300 ms before speech starts
        utt: list | None = None
        loud = quiet = 0
        kws_at: float | None = None
        was_paused = False
        self.running = True
        try:
            for frame in self._frames_factory(self._stop):
                if self._stop.is_set():
                    break
                if self._paused():
                    if not was_paused:
                        utt, loud, quiet, kws_at = None, 0, 0, None
                        pre.clear()
                        self._reset()
                    was_paused = True
                    continue
                was_paused = False
                rms = float(np.sqrt(np.mean(frame ** 2))) if frame.size else 0.0
                self.level = 0.6 * self.level + 0.4 * min(1.0, rms * 12)
                thr = max(0.012, noise * 3.0)
                hit = self.kws.feed(frame) if self.kws else False
                if utt is None:
                    pre.append(frame)
                    if rms > thr:
                        loud += 1
                    else:
                        loud = 0
                        noise = 0.97 * noise + 0.03 * rms
                    if hit:
                        kws_at = 0.0
                    if loud >= 3:
                        utt, quiet = list(pre), 0
                        pre.clear()
                    continue
                utt.append(frame)
                if hit and kws_at is None:
                    kws_at = len(utt) * FRAME / SR
                quiet = quiet + 1 if rms < thr * 0.7 else 0
                if quiet >= self.silence_frames or len(utt) >= self.max_frames:
                    keep = utt[: len(utt) - max(0, quiet - 5)]
                    audio = np.concatenate(keep).astype(np.float32)
                    self._evaluate(audio, kws_at)
                    utt, loud, quiet, kws_at = None, 0, 0, None
                    self._reset()
        except Exception as exc:  # noqa: BLE001 - no microphone etc.
            self.error = str(exc)
            print(f"[wake] microphone: {exc}")
        finally:
            self.running = False

    def _evaluate(self, audio: np.ndarray, kws_at: float | None) -> None:
        # the spotter reports a little after the word ends: accept hits in the first ~2.2 s
        kws = kws_at is not None and kws_at <= 2.2
        matched = bool(self.matcher(audio)) if (self.matcher and not kws) else False
        if not (kws or matched):
            return
        try:
            self._jobs.put_nowait((audio, {"kws": kws, "match": matched}))
        except queue.Full:
            pass


# ----------------------------------------------------------------------------- one-clip recorder (voice set-up)

class ClipRecorder:
    def __init__(self, frames_factory: Callable[[threading.Event], Iterator[np.ndarray]]):
        self._frames_factory = frames_factory
        self.state = "idle"     # idle | recording
        self.level = 0.0
        self.result: dict | None = None
        self._stop = threading.Event()
        self.seq = 0

    def start(self, index: int, kind: str) -> bool:
        if self.state != "idle":
            return False
        self.seq += 1
        self.state, self.result, self.level = "recording", None, 0.0
        self._stop.clear()
        threading.Thread(target=self._run, args=(self.seq, index, kind), daemon=True, name="enroll-rec").start()
        return True

    def cancel(self) -> None:
        self._stop.set()

    def _run(self, seq: int, index: int, kind: str) -> None:
        ep = Endpointer(0.8, 6.0, 8.0)
        frames, reason = [], "stopped"
        try:
            for f in self._frames_factory(self._stop):
                frames.append(f)
                r = ep.feed(f)
                self.level = ep.level
                if r:
                    reason = r
                    break
                if self._stop.is_set():
                    break
        except Exception as exc:  # noqa: BLE001
            self.result, self.state = {"seq": seq, "index": index, "ok": False, "reason": "mic_error", "error": str(exc)}, "idle"
            return
        finally:
            self._stop.set()
        audio = np.concatenate(frames).astype(np.float32) if frames else np.zeros(0, np.float32)
        speech = trim(audio)
        need = 0.3 if kind == "wake" else 1.0
        if not ep.started or speech.size < need * SR:
            res = {"ok": False, "reason": "too_short"}
        elif kind == "wake" and speech.size > 2.5 * SR:
            res = {"ok": False, "reason": "too_long"}
        elif float(np.sqrt(np.mean(speech ** 2))) < 0.01:
            res = {"ok": False, "reason": "too_quiet"}
        else:
            res = {"ok": True, "reason": "ok", "audio": audio, "seconds": round(speech.size / SR, 2)}
        self.result = {"seq": seq, "index": index, **res}
        self.level, self.state = 0.0, "idle"


# ----------------------------------------------------------------------------- everything together

class Gatekeeper:
    """Owns the wake watcher, the speaker model and the voiceprint. The lock rules are in api.py."""

    def __init__(self, root: Path, wake_cfg: dict | None = None, id_cfg: dict | None = None,
                 device=None,
                 frames_factory: Callable[[threading.Event], Iterator[np.ndarray]] | None = None,
                 speaker_factory: Callable[[], SpeakerId] | None = None,
                 kws_factory: Callable[[float], KeywordSpotter] | None = None):
        wake_cfg, id_cfg = wake_cfg or {}, id_cfg or {}
        self.wake_cfg = {**WAKE_DEFAULTS, **wake_cfg}
        self.id_cfg = {**ID_DEFAULTS, **id_cfg}
        self.root = Path(root)
        self.print_path = self.root / "data" / "voiceprint.npz"
        kws_dir = self.root / "models" / "wake"
        spk_path = self.root / "models" / "voiceid" / SPEAKER_MODEL
        threads = int(self.wake_cfg["threads"])
        self._frames_factory = frames_factory or (lambda stop: microphone_frames(stop, device))
        self._speaker_factory = speaker_factory or (lambda: SpeakerId(spk_path, threads))
        self._kws_factory = kws_factory or (lambda th: KeywordSpotter(kws_dir, th, threads))
        self._has_models = (lambda: spk_path.exists() and _find(kws_dir, "tokens.txt") is not None) \
            if speaker_factory is None else (lambda: True)

        self.status = "off" if not self.wake_cfg["enabled"] else "idle"
        self.error: str | None = None
        self.speaker: SpeakerId | None = None
        self.print: Voiceprint | None = None
        self.watcher: WakeWatcher | None = None
        self.recorder = ClipRecorder(self._frames_factory)
        self.enrolling = False
        self._clips: list = [None] * len(ENROLL_PROMPTS)
        try:
            self.print = Voiceprint.load(self.print_path)
        except Exception as exc:  # noqa: BLE001 - corrupt file: set up again
            print(f"[guard] voiceprint unreadable: {exc}")

    # -- lifecycle
    def start(self, on_wake: Callable[[np.ndarray, dict], None], paused: Callable[[], bool]) -> None:
        if self.status == "off":
            return
        if not self._has_models():
            self.status = "not_installed"
            return
        self.status = "loading"
        threading.Thread(target=self._load, args=(on_wake, paused), daemon=True, name="guard-load").start()

    def _load(self, on_wake, paused) -> None:
        try:
            self.speaker = self._speaker_factory()
            kws = self._make_kws()
            self.watcher = WakeWatcher(self._frames_factory, on_wake, paused, kws=kws, matcher=self._match,
                                       silence_seconds=float(self.wake_cfg["silence_seconds"]),
                                       max_seconds=float(self.wake_cfg["max_seconds"]))
            self.watcher.start()
            self.status = "ready"
            print("[guard] wake word + voice ID ready" + ("" if self.print else " (voice ID not set up yet)"))
        except Exception as exc:  # noqa: BLE001
            self.status, self.error = "error", str(exc)
            print(f"[guard] {exc}")

    def stop(self) -> None:
        if self.watcher:
            self.watcher.stop()

    def _make_kws(self) -> KeywordSpotter | None:
        th = _num(self.wake_cfg.get("kws_threshold"))
        if th is None and self.print and self.print.meta.get("kws_threshold"):
            th = float(self.print.meta["kws_threshold"])
        try:
            return self._kws_factory(th if th is not None else KWS_DEFAULT_THRESHOLD)
        except Exception as exc:  # noqa: BLE001 - personal match still works
            print(f"[guard] keyword spotter off: {exc}")
            return None

    def _match(self, audio: np.ndarray) -> bool:
        vp = self.print
        if not vp or not vp.templates:
            return False
        limit = _num(self.wake_cfg.get("match")) or float(vp.meta.get("match", 0))
        return limit > 0 and vp.wake_distance(audio) <= limit

    # -- voice ID
    @property
    def enrolled(self) -> bool:
        return self.print is not None

    @property
    def id_active(self) -> bool:
        return bool(self.id_cfg["enabled"]) and self.enrolled and self.speaker is not None

    @property
    def threshold(self) -> float:
        th = _num(self.id_cfg.get("threshold"))
        if th is None and self.print:
            th = float(self.print.meta.get("threshold", 0.4))
        return th if th is not None else 0.4

    def verify(self, audio: np.ndarray) -> tuple[bool | None, float | None]:
        """True = you, False = someone else, None = voice ID not available (everyone accepted)."""
        if not self.id_active:
            return None, None
        speech = trim(audio)
        if speech.size < 0.4 * SR:
            speech = np.asarray(audio, np.float32)
        score = self.print.similarity(self.speaker.embed(speech))
        return score >= self.threshold, round(score, 3)

    # -- voice set-up
    def enroll_begin(self) -> dict:
        if self.speaker is None:
            return {"ok": False, "error": self.status}
        self.enrolling = True
        self._clips = [None] * len(ENROLL_PROMPTS)
        return {"ok": True, "prompts": ENROLL_PROMPTS}

    def enroll_record(self, index: int) -> dict:
        if not self.enrolling or not 0 <= index < len(ENROLL_PROMPTS):
            return {"ok": False, "error": "not_enrolling"}
        if not self.recorder.start(index, ENROLL_PROMPTS[index]["kind"]):
            return {"ok": False, "error": "busy"}
        return {"ok": True, "seq": self.recorder.seq}

    def enroll_status(self) -> dict:
        r = self.recorder.result
        if r and r.get("ok") and r.get("audio") is not None:
            self._clips[r["index"]] = r.pop("audio")
        pub = {k: v for k, v in (r or {}).items() if k != "audio"} if r else None
        return {"state": self.recorder.state, "level": round(self.recorder.level, 3), "result": pub,
                "done": [c is not None for c in self._clips]}

    def enroll_finish(self) -> dict:
        self.enroll_status()
        if not all(c is not None for c in self._clips):
            return {"ok": False, "error": "incomplete"}
        try:
            vp = build_voiceprint(self._clips, self.speaker, self._kws_factory)
        except Exception as exc:  # noqa: BLE001
            return {"ok": False, "error": str(exc)}
        vp.save(self.print_path)
        self.print = vp
        if self.watcher:
            self.watcher.kws = self._make_kws()   # retuned to your pronunciation
        self.enrolling = False
        self._clips = [None] * len(ENROLL_PROMPTS)
        m = vp.meta
        return {"ok": True, "threshold": round(m["threshold"], 2), "consistency": m["consistency"],
                "kws_hits": m["kws_hits"], "kws_total": m["kws_total"]}

    def enroll_cancel(self) -> None:
        self.recorder.cancel()
        self.enrolling = False
        self._clips = [None] * len(ENROLL_PROMPTS)

    def forget(self) -> None:
        self.print = None
        if self.print_path.exists():
            self.print_path.unlink()

    def snapshot(self) -> dict:
        w = self.watcher
        return {
            "status": self.status if not (w and w.error) else "mic_error",
            "error": self.error or (w.error if w else None),
            "enrolled": self.enrolled,
            "id_on": self.id_active,
            "kws": bool(w and w.kws),
            "enrolling": self.enrolling,
        }

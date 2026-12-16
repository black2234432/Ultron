"""Writes guard.json and voiceprint.npz: what app/guard.py computes on synthetic clips, for core/tests/ears.rs.

Run from the repository root:  python ultron-rs/core/tests/golden/make_guard_golden.py [--check]
(--check: compare with the committed guard.json instead of writing it; numbers may differ in the last digits)
The clips are made from a formula (sines + an integer random generator) that the Rust test repeats exactly.
"""
import json
import sys
from pathlib import Path

import numpy as np

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[3] / "app"))
import guard  # noqa: E402

SR = 16000


def synth(seed: int, before: float, speech: float, after: float, f0: float) -> np.ndarray:
    """Silence, a voice-like buzz with a moving pitch and some noise, silence."""
    n0, n1, n2 = int(before * SR), int(speech * SR), int(after * SR)
    state = seed
    out = np.zeros(n0 + n1 + n2, np.float32)
    for i in range(n0 + n1 + n2):
        state = (state * 1103515245 + 12345) % 2147483648
        noise = state / 2147483648.0 - 0.5
        v = 0.002 * noise
        if n0 <= i < n0 + n1:
            t = (i - n0) / SR
            env = np.sin(np.pi * t / speech)
            f = f0 * (1.0 + 0.15 * np.sin(2 * np.pi * 2.5 * t))
            v += env * (0.3 * np.sin(2 * np.pi * f * t) + 0.15 * np.sin(2 * np.pi * 2.0 * f * t) + 0.05 * noise)
        out[i] = np.float32(v)
    return out


# the seven voice set-up clips, in ENROLL_PROMPTS order (wake x3, cmd x2, other x2)
CLIPS = [
    (1, 0.3, 0.55, 0.4, 140.0), (2, 0.25, 0.6, 0.4, 145.0), (3, 0.3, 0.5, 0.35, 138.0),
    (4, 0.3, 1.6, 0.4, 142.0), (5, 0.2, 1.8, 0.4, 150.0),
    (6, 0.3, 1.7, 0.4, 210.0), (7, 0.3, 1.5, 0.3, 95.0),
]


class FakeSpeaker:
    """A stand-in for CAM++ that both languages can compute: a few loudness/pitch numbers, normalised."""

    def embed(self, a):
        a = np.asarray(a, np.float64)
        zc = np.mean(np.abs(np.diff(np.sign(a)))) / 2 if a.size > 1 else 0.0
        e = np.array([np.mean(np.abs(a)), np.sqrt(np.mean(a ** 2)), np.max(np.abs(a)), a.size / SR, zc], np.float32)
        return e / (np.linalg.norm(e) + 1e-9)


def same(a, b, path="") -> list:
    """Differences between two JSON values, numbers compared to 1e-6 (relative)."""
    if isinstance(a, dict) and isinstance(b, dict):
        return [d for k in sorted(set(a) | set(b)) for d in same(a.get(k), b.get(k), f"{path}.{k}")]
    if isinstance(a, list) and isinstance(b, list):
        if len(a) != len(b):
            return [f"{path}: {len(a)} items vs {len(b)}"]
        return [d for i, (x, y) in enumerate(zip(a, b)) for d in same(x, y, f"{path}[{i}]")]
    if isinstance(a, (int, float)) and isinstance(b, (int, float)) and not isinstance(a, bool):
        return [] if abs(a - b) <= 1e-6 * (1 + abs(b)) else [f"{path}: {a} vs {b}"]
    return [] if a == b else [f"{path}: {a!r} vs {b!r}"]


def main():
    clips = [synth(*c) for c in CLIPS]
    out = {"clips": [list(c) for c in CLIPS], "trim": [], "mfcc": [], "dtw": []}
    for c in clips:
        t = guard.trim(c)
        start = 0 if t.size == 0 else int(np.flatnonzero(np.all(np.lib.stride_tricks.sliding_window_view(c, t.size) == t, axis=1))[0])
        out["trim"].append([start, int(t.size)])
        m = guard.mfcc(t)
        out["mfcc"].append({"frames": len(m), "first": m[0].tolist(), "last": m[-1].tolist(), "sum": float(np.abs(m).sum())})
    feats = [guard.mfcc(guard.trim(c)) for c in clips]
    for i in range(3):
        out["dtw"].append([guard.dtw_start(feats[i], guard.mfcc(guard.trim(c)[: int(SR * 2.2)])) for c in clips])
    vp = guard.build_voiceprint(clips, FakeSpeaker())
    out["meta"] = {k: v for k, v in vp.meta.items() if k != "created"}
    out["profile"] = vp.profile.tolist()
    out["wake_distance"] = [vp.wake_distance(c) for c in clips]
    if "--check" in sys.argv:
        diffs = same(out, json.loads((HERE / "guard.json").read_text(encoding="utf-8")))
        for d in diffs[:20]:
            print("differs:", d)
        print("guard.json is up to date" if not diffs else f"guard.json is out of date ({len(diffs)} differences)")
        return 1 if diffs else 0
    vp.save(HERE / "voiceprint.npz")
    (HERE / "guard.json").write_text(json.dumps(out, indent=1), encoding="utf-8")
    print("wrote", HERE / "guard.json", HERE / "voiceprint.npz")
    print(json.dumps(out["meta"], indent=1))


if __name__ == "__main__":
    sys.exit(main())

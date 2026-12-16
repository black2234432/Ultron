"""Reference values for the Rust ears, from the Python packages the Python version uses (sherpa-onnx's
kaldi-native-fbank). Run: python make_ears_golden.py <a 16 kHz wav>   -> ears.json next to this file."""
import json, sys, wave
from pathlib import Path

import kaldi_native_fbank as knf
import numpy as np


def read(path):
    with wave.open(str(path)) as w:
        assert w.getframerate() == 16000 and w.getsampwidth() == 2
        return np.frombuffer(w.readframes(w.getnframes()), np.int16).astype(np.float32) / 32768


def fbank(samples, chunks):
    o = knf.FbankOptions()
    o.frame_opts.dither = 0
    o.frame_opts.snip_edges = False
    o.mel_opts.num_bins = 80
    o.mel_opts.high_freq = -400
    f = knf.OnlineFbank(o)
    for c in np.array_split(samples, chunks):
        f.accept_waveform(16000, c.tolist())
    f.input_finished()
    return [f.get_frame(i).tolist() for i in range(f.num_frames_ready)]


def whisper(samples):
    """sherpa-onnx's Whisper input: kaldi-native-fbank's whisper features, then NormalizeWhisperFeatures."""
    o = knf.WhisperFeatureOptions()
    o.dim = 80
    f = knf.OnlineWhisperFbank(o)
    f.accept_waveform(16000, samples.tolist())
    f.input_finished()
    x = np.array([f.get_frame(i) for i in range(f.num_frames_ready)], np.float32)
    x = np.log10(np.maximum(x, 1e-10))
    x = np.maximum(x, x.max() - 8.0)
    return (x + 4.0) / 4.0


audio = read(sys.argv[1])
clip = audio[16000:16000 + 6000]                # 0.375 s of speech
out = {"fbank": {"samples": [round(float(x), 6) for x in clip],
                 "frames": [[round(v, 4) for v in fr] for fr in fbank(np.round(clip, 6), 7)]},
       "whisper": [[round(float(v), 4) for v in fr] for fr in whisper(np.round(clip, 6).astype(np.float32))]}
Path(__file__).with_name("ears.json").write_text(json.dumps(out), encoding="utf-8")
print("frames:", len(out["fbank"]["frames"]))

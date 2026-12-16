"""What Python's sherpa-onnx (the Python version's ears) says about some clips, for the Rust ears to match.

    python ears_reference.py <dir>

<dir> holds the models as Ultron keeps them:
    wake/sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01/...   (the "Ultron" keyword spotter)
    voiceid/3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx        (voice ID)
    whisper/<size>-encoder.int8.onnx, <size>-decoder.int8.onnx, <size>-tokens.txt   (sherpa-onnx's Whisper)
and, to make the clips the first time, tts/ with en_GB-alan-medium.onnx and fr_FR-tom-medium.onnx (+ .onnx.json),
Ultron's Piper voices (piper-tts says them). It writes clips/*.wav (16 kHz) and reference.json.
"""
import json
import sys
import wave
from pathlib import Path

import numpy as np
import sherpa_onnx

SR = 16000
CLIPS = [  # name, voice, language, text
    ("cmd_en", "alan", "en", "Ultron, what's the weather in Rabat today?"),
    ("cmd_fr", "tom", "fr", "Ultron, mets un minuteur de dix minutes, s'il te plaît."),
    ("wake_en", "alan", "en", "Ultron."),
    ("wake_twice_en", "alan", "en", "Ultron. Ultron."),
    ("wake_fr", "tom", "fr", "Ultron."),
    ("wake_pause_en", "alan", "en", "Ultron. Open Spotify."),
    ("other_en", "alan", "en", "I would like to listen to some music while I work tonight."),
    ("other_fr", "tom", "fr", "Bonjour, c'est moi. Tu reconnais ma voix maintenant ?"),
]
# as guard.py writes them (KWS_KEYWORDS, threshold 0.15)
KEYWORDS = "▁ UL T RO N :2.0 #{th:.3f} @ULTRON\n▁A L T RO N :2.0 #{th:.3f} @ULTRON\n"
THRESHOLDS = (0.15, 0.05)   # guard.py's default, and a lenient one so the test sees more of the search


def write_wav(path, audio):
    pcm = (np.clip(audio, -1, 1) * 32767).astype(np.int16)
    with wave.open(str(path), "wb") as w:
        w.setnchannels(1), w.setsampwidth(2), w.setframerate(SR)
        w.writeframes(pcm.tobytes())


def read_wav(path):
    with wave.open(str(path)) as w:
        return np.frombuffer(w.readframes(w.getnframes()), np.int16).astype(np.float32) / 32768


def make_clips(d: Path):
    """The clips, said by Ultron's own Piper voices (without random variation)."""
    try:
        from piper_tts import PiperVoice, SynthesisConfig
    except ImportError:  # older piper-tts
        from piper import PiperVoice, SynthesisConfig
    out = d / "clips"
    out.mkdir(exist_ok=True)
    voices = {}
    for name, voice, _lang, text in CLIPS:
        if (out / f"{name}.wav").exists():
            continue
        if voice not in voices:
            voices[voice] = PiperVoice.load(str(next((d / "tts").rglob(f"*{voice}-medium.onnx"))))
        v = voices[voice]
        cfg = SynthesisConfig(length_scale=1.0, noise_scale=0.0, noise_w_scale=0.0)
        a = np.concatenate([np.asarray(v.phoneme_ids_to_audio(v.phonemes_to_ids(p), cfg), np.float32)
                            for p in v.phonemize(text)])
        sr = v.config.sample_rate
        t = np.arange(int(len(a) * SR / sr)) * sr / SR
        a = np.interp(t, np.arange(len(a)), a).astype(np.float32)
        a = np.concatenate([np.zeros(SR // 4, np.float32), 0.6 * a / (np.abs(a).max() + 1e-9), np.zeros(SR // 2, np.float32)])
        write_wav(out / f"{name}.wav", a)


def main():
    d = Path(sys.argv[1])
    make_clips(d)
    kws_dir = next((d / "wake").glob("sherpa-onnx-kws-*"))
    pick = lambda k: str(next(kws_dir.glob(f"{k}-*.int8.onnx")))
    spotters = {}
    for th in THRESHOLDS:
        kw_file = d / f"ultron_keywords_{th}.txt"
        kw_file.write_text(KEYWORDS.format(th=th), encoding="utf-8")
        spotters[th] = sherpa_onnx.KeywordSpotter(tokens=str(kws_dir / "tokens.txt"), encoder=pick("encoder"),
                                                  decoder=pick("decoder"), joiner=pick("joiner"),
                                                  keywords_file=str(kw_file), num_threads=1)

    def kws_hits(kws, audio):
        """The keyword spotter, fed 30 ms at a time as guard.py's WakeWatcher does: when does it fire?"""
        ks = kws.create_stream()
        hits = []
        for i in range(0, audio.size, 480):
            ks.accept_waveform(SR, audio[i:i + 480])
            while kws.is_ready(ks):
                kws.decode_stream(ks)
                if kws.get_result(ks):
                    hits.append(i + 480)
                    kws.reset_stream(ks)
        return hits

    spk = sherpa_onnx.SpeakerEmbeddingExtractor(sherpa_onnx.SpeakerEmbeddingExtractorConfig(
        model=str(d / "voiceid" / "3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx"), num_threads=1))
    w = d / "whisper"
    size = next(w.glob("*-encoder.int8.onnx")).name.split("-encoder")[0]
    whisper = {lang: sherpa_onnx.OfflineRecognizer.from_whisper(
        encoder=str(w / f"{size}-encoder.int8.onnx"), decoder=str(w / f"{size}-decoder.int8.onnx"),
        tokens=str(w / f"{size}-tokens.txt"), language=lang, task="transcribe", num_threads=2)
        for lang in ("en", "fr")}

    ref = {}
    for name, _voice, lang, text in CLIPS:
        audio = read_wav(d / "clips" / f"{name}.wav")
        s = spk.create_stream()
        s.accept_waveform(SR, audio)
        s.input_finished()
        emb = np.asarray(spk.compute(s), np.float32)
        ws = whisper[lang].create_stream()
        ws.accept_waveform(SR, audio)
        whisper[lang].decode_stream(ws)
        ref[name] = {"lang": lang, "said": text, "embedding": [round(float(x), 5) for x in emb],
                     "kws_hits": {str(th): kws_hits(k, audio) for th, k in spotters.items()}, "whisper": ws.result.text.strip()}
        print(f"{name}: kws {ref[name]['kws_hits']}, whisper {ref[name]['whisper']!r}")
    # everything in one long stream: the search must also start again by itself after silences
    stream = np.concatenate([read_wav(d / "clips" / f"{c[0]}.wav") for c in CLIPS])
    ref["_stream"] = {"order": [c[0] for c in CLIPS], "kws_hits": {str(th): kws_hits(k, stream) for th, k in spotters.items()}}
    print("stream: kws", ref["_stream"]["kws_hits"])
    (d / "reference.json").write_text(json.dumps(ref, ensure_ascii=False, indent=1), encoding="utf-8")


if __name__ == "__main__":
    main()

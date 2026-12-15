"""Step 10: one Ultron at a time, and the health check (run: python -m pytest tests)."""
import socket
import sys
import threading
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "app"))
sys.path.insert(0, str(ROOT / "scripts"))

import check  # noqa: E402
from instance import claim  # noqa: E402


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def test_second_ultron_shows_the_first():
    port = free_port()
    first = claim(port)
    assert first is not None
    shown = threading.Event()
    first.on_show = shown.set
    first.serve()
    assert claim(port) is None                    # the second one must not start
    assert shown.wait(3)                          # ... and the first opens its dashboard
    first.close()
    again = claim(port)                           # after Ultron quits, it can start again
    assert again is not None
    again.close()


def test_stranger_on_the_port_is_ignored():
    port = free_port()
    first = claim(port)
    first.on_show = lambda: (_ for _ in ()).throw(AssertionError("must not show"))
    first.serve()
    with socket.create_connection(("127.0.0.1", port)) as c:
        c.sendall(b"GET / HTTP/1.1\r\n\r\n")
    first.close()


def _levels(sections):
    return {c.name: c for _, checks in sections for c in checks}


def test_check_empty_install(tmp_path):
    (tmp_path / "config").mkdir()
    for f in ("settings.yaml", "apps.yaml"):
        (tmp_path / "config" / f).write_text((ROOT / "config" / f).read_text(encoding="utf-8"), encoding="utf-8")
    c = _levels(check.run(tmp_path, internet=False))
    assert c["Settings files"].level == check.OK
    assert c["AI brain"].level == check.FAIL and "setup.bat" in c["AI brain"].fix
    assert c["Deep voice (EN)"].level == check.WARN
    assert c["PIN"].level == check.WARN and c["Your voice ID"].level == check.WARN
    assert c["Spotify"].level == check.INFO and c["Phone (Telegram)"].detail == "not connected"
    text = check.report(check.run(tmp_path, internet=False))
    assert "[XX] AI brain" in text and "fix the [XX] lines first" in text


def test_check_ready_install(tmp_path):
    (tmp_path / "config").mkdir()
    for f in ("settings.yaml", "apps.yaml"):
        (tmp_path / "config" / f).write_text((ROOT / "config" / f).read_text(encoding="utf-8"), encoding="utf-8")
    m = tmp_path / "models"
    (m / "voices").mkdir(parents=True)
    with open(m / "qwen2.5-3b-instruct-q4_k_m.gguf", "wb") as f:
        f.truncate(600 * 1024**2)                          # sparse: no real disk used
    for v in ("en_GB-alan-medium.onnx", "fr_FR-tom-medium.onnx"):
        (m / "voices" / v).write_text("x")
        (m / "voices" / (v + ".json")).write_text("{}")
    (m / "whisper" / "small").mkdir(parents=True)
    (m / "whisper" / "small" / "model.bin").write_text("x")
    (m / "wake" / "kws").mkdir(parents=True)
    (m / "wake" / "kws" / "tokens.txt").write_text("x")
    (m / "voiceid").mkdir()
    (m / "voiceid" / "3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx").write_text("x")
    (tmp_path / "secrets").mkdir()
    (tmp_path / "secrets" / "telegram.json").write_text('{"token": "t", "chat_id": 42}')
    c = _levels(check.run(tmp_path, internet=False))
    for name in ("AI brain", "Deep voice (EN)", "Deep voice (FR)", "Speech recognition",
                 "Wake word + voice ID models", "Phone (Telegram)"):
        assert c[name].level == check.OK, name


def test_check_broken_settings(tmp_path):
    (tmp_path / "config").mkdir()
    (tmp_path / "config" / "settings.yaml").write_text("voice:\n  pitch: [0.8\n")
    (tmp_path / "config" / "apps.yaml").write_text("{}")
    c = _levels(check.run(tmp_path, internet=False))
    assert c["Settings files"].level == check.FAIL

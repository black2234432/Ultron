"""PC control (step 6): volume, media keys, lock the PC, screenshots, closing apps.

Everything here is Windows-only. On other systems each call simply reports
that it did nothing, so the rest of Ultron (and the tests) keep working.

Volume uses pycaw (exact percentages). If pycaw is missing, Ultron falls back
to the keyboard volume keys (each press is about 2 %).
"""
from __future__ import annotations

import queue
import subprocess
import sys
import threading
import time
from datetime import datetime
from pathlib import Path

WINDOWS = sys.platform == "win32"

# virtual-key codes of the multimedia keys
VK = {
    "play_pause": 0xB3, "next": 0xB0, "prev": 0xB1, "stop": 0xB2,
    "mute": 0xAD, "vol_down": 0xAE, "vol_up": 0xAF,
}
KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP = 0x1, 0x2


class _ComThread:
    """pycaw talks to Windows through COM, which must live on one thread.
    Every volume call is run on this single worker thread."""

    def __init__(self):
        self._q: queue.Queue = queue.Queue()
        self._t: threading.Thread | None = None

    def call(self, fn, timeout: float = 3.0):
        if self._t is None:
            self._t = threading.Thread(target=self._run, name="ultron-com", daemon=True)
            self._t.start()
        box: dict = {}
        done = threading.Event()
        self._q.put((fn, box, done))
        if not done.wait(timeout):
            raise TimeoutError("volume control did not answer")
        if "error" in box:
            raise box["error"]
        return box.get("value")

    def _run(self):
        try:
            import comtypes  # noqa: PLC0415
            comtypes.CoInitialize()
        except Exception:  # noqa: BLE001
            pass
        while True:
            fn, box, done = self._q.get()
            try:
                box["value"] = fn()
            except Exception as exc:  # noqa: BLE001
                box["error"] = exc
            done.set()


class PC:
    def __init__(self, shots_dir: Path | None = None):
        self._com = _ComThread()
        self._endpoint = None
        self._pycaw_ok: bool | None = None
        self._last_volume: int | None = None
        self.shots_dir = Path(shots_dir) if shots_dir else Path.home() / "Pictures" / "Ultron"

    # ------------------------------------------------------------ media keys
    def key(self, name: str, presses: int = 1) -> bool:
        """Press a multimedia key (play_pause, next, prev, stop, mute, vol_up, vol_down)."""
        if not WINDOWS or name not in VK:
            return False
        import ctypes  # noqa: PLC0415
        user32 = ctypes.windll.user32  # type: ignore[attr-defined]
        for _ in range(max(1, presses)):
            user32.keybd_event(VK[name], 0, KEYEVENTF_EXTENDEDKEY, 0)
            user32.keybd_event(VK[name], 0, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP, 0)
        return True

    # ------------------------------------------------------------ volume
    def _vol(self):
        """IAudioEndpointVolume of the default speakers (created on the COM thread)."""
        if self._endpoint is None:
            from pycaw.pycaw import AudioUtilities, IAudioEndpointVolume  # noqa: PLC0415
            dev = AudioUtilities.GetSpeakers()
            ep = getattr(dev, "EndpointVolume", None)          # pycaw >= 2024
            if ep is None:                                      # older pycaw
                from ctypes import POINTER, cast  # noqa: PLC0415
                from comtypes import CLSCTX_ALL  # noqa: PLC0415
                iface = dev.Activate(IAudioEndpointVolume._iid_, CLSCTX_ALL, None)
                ep = cast(iface, POINTER(IAudioEndpointVolume))
            self._endpoint = ep
        return self._endpoint

    def _pycaw(self, fn):
        if not WINDOWS or self._pycaw_ok is False:
            return None
        try:
            out = self._com.call(lambda: fn(self._vol()))
            self._pycaw_ok = True
            return out
        except ImportError:
            self._pycaw_ok = False
        except Exception:  # noqa: BLE001  (device changed: try again next time)
            self._endpoint = None
        return None

    def volume(self) -> dict:
        """{"level": 0-100 or None, "muted": bool or None}"""
        out = self._pycaw(lambda v: (round(v.GetMasterVolumeLevelScalar() * 100), bool(v.GetMute())))
        if out is None:
            return {"level": self._last_volume, "muted": None}
        self._last_volume = out[0]
        return {"level": out[0], "muted": out[1]}

    def set_volume(self, level: int) -> int | None:
        level = max(0, min(100, int(level)))

        def go(v):
            v.SetMute(0, None)
            v.SetMasterVolumeLevelScalar(level / 100, None)
            return level
        out = self._pycaw(go)
        if out is None and WINDOWS:
            # no pycaw: go to 0 with the volume keys, then up (each press is 2 %)
            self.key("vol_down", 50)
            self.key("vol_up", round(level / 2))
            out = level
        if out is not None:
            self._last_volume = out
        return out

    def change_volume(self, delta: int) -> int | None:
        cur = self.volume()["level"]
        if cur is not None:
            return self.set_volume(cur + delta)
        if self.key("vol_up" if delta > 0 else "vol_down", max(1, abs(delta) // 2)):
            return None  # changed, level unknown
        return None

    def mute(self, on: bool = True) -> bool:
        out = self._pycaw(lambda v: (v.SetMute(1 if on else 0, None), True)[1])
        if out:
            return True
        return self.key("mute")  # toggles

    # ------------------------------------------------------------ system
    def lock(self) -> bool:
        if not WINDOWS:
            return False
        import ctypes  # noqa: PLC0415
        return bool(ctypes.windll.user32.LockWorkStation())  # type: ignore[attr-defined]

    def screenshot(self) -> Path | None:
        """Save the whole screen to Pictures/Ultron. Returns the file, or None."""
        try:
            from PIL import ImageGrab  # noqa: PLC0415
        except ImportError:
            return None
        try:
            img = ImageGrab.grab(all_screens=True)
        except Exception:  # noqa: BLE001
            return None
        self.shots_dir.mkdir(parents=True, exist_ok=True)
        path = self.shots_dir / datetime.now().strftime("Screenshot %Y-%m-%d %H-%M-%S.png")
        img.save(path)
        return path

    def close_process(self, names: list[str]) -> bool:
        """Politely close an app (like clicking its X), by .exe name. True if one was running."""
        try:
            import psutil  # noqa: PLC0415
        except ImportError:
            psutil = None
        wanted = {n.lower() for n in names}
        if psutil:
            running = {p.info["name"].lower() for p in psutil.process_iter(["name"]) if p.info.get("name")}
            if not wanted & running:
                return False
        if not WINDOWS:
            return False
        flags = getattr(subprocess, "CREATE_NO_WINDOW", 0)
        hit = False
        for n in names:
            r = subprocess.run(["taskkill", "/IM", n], capture_output=True, creationflags=flags)
            hit = hit or r.returncode == 0
        return hit or psutil is not None


def wait_until(pred, timeout: float, step: float = 0.5) -> bool:
    end = time.time() + timeout
    while time.time() < end:
        if pred():
            return True
        time.sleep(step)
    return bool(pred())

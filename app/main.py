"""Start Ultron: one frameless window that is either the small top bar or the full dashboard."""
from __future__ import annotations

import argparse
import sys
import threading
import time
import traceback
from pathlib import Path

APP_DIR = Path(__file__).resolve().parent
ROOT = APP_DIR.parent
sys.path.insert(0, str(APP_DIR))

LOG = ROOT / "data" / "ultron.log"


def open_log() -> None:
    """Started with pythonw (run.bat, start with Windows) there is no console: write everything to data\\ultron.log.

    Without this, a library that prints a progress bar would crash Ultron with no message at all.
    """
    if sys.stdout is not None and sys.stderr is not None:
        return                                              # run_debug.bat: keep the console
    LOG.parent.mkdir(parents=True, exist_ok=True)
    if LOG.exists() and LOG.stat().st_size > 1_000_000:     # keep the last run's log, start fresh
        LOG.replace(LOG.with_suffix(".old.log"))
    f = open(LOG, "a", encoding="utf-8", buffering=1)       # noqa: SIM115 - open for the whole run
    sys.stdout = sys.stdout or f
    sys.stderr = sys.stderr or f
    print(f"\n===== Ultron started {time.strftime('%Y-%m-%d %H:%M:%S')} =====")

    def log_crash(kind, exc_type, exc, tb):
        print(f"[crash:{kind}] " + "".join(traceback.format_exception(exc_type, exc, tb)))

    sys.excepthook = lambda t, e, tb: log_crash("main", t, e, tb)
    threading.excepthook = lambda a: log_crash(a.thread.name if a.thread else "thread",
                                               a.exc_type, a.exc_value, a.exc_traceback)


open_log()

import webview  # noqa: E402

from api import Api  # noqa: E402
from instance import claim  # noqa: E402


def register_hotkeys(window, talk_key: str) -> None:
    """Global shortcuts (work even when Ultron is minimised to the top bar).

    Ctrl+Space         open the dashboard and type
    Ctrl+Shift+Space   talk to Ultron (configurable: listen.hotkey in settings.yaml)
    """
    try:
        import keyboard
    except ImportError:
        return
    def run(js: str) -> None:
        # never block the keyboard listener while the dashboard answers
        threading.Thread(target=window.evaluate_js, args=(js,), daemon=True, name="hotkey").start()

    for combo, js in (("ctrl+space", "window.ultron && window.ultron.hotkey()"),
                      (talk_key, "window.ultron && window.ultron.listen()")):
        try:
            keyboard.add_hotkey(combo, lambda js=js: run(js), suppress=False)
        except Exception as exc:  # noqa: BLE001
            print(f"[hotkey] {combo} not available: {exc}")


def main() -> None:
    parser = argparse.ArgumentParser(description="Ultron personal assistant")
    parser.add_argument("--debug", action="store_true", help="open developer tools")
    parser.add_argument("--full", action="store_true", help="start with the full dashboard")
    args = parser.parse_args()

    single = claim()
    if single is None:
        print("Ultron is already running: its dashboard was asked to open.")
        return

    api = Api(ROOT)
    ui = api._settings.get("ui", {})
    window = webview.create_window(
        "Ultron",
        url=str(APP_DIR / "ui" / "index.html"),
        js_api=api,
        width=ui.get("bar_width", 360),
        height=ui.get("bar_height", 56),
        frameless=True,
        easy_drag=False,
        on_top=True,
        resizable=False,
        hidden=True,
        background_color="#050000",
        transparent=True,
    )
    api._window = window
    single.on_show = lambda: window.evaluate_js("window.ultron && window.ultron.hotkey()")
    single.serve()

    def on_start():
        api._start_background()
        if args.full:
            api.expand()
        else:
            api.collapse()
        window.show()
        register_hotkeys(window, api._settings.get("listen", {}).get("hotkey", "ctrl+shift+space"))

    webview.start(on_start, debug=args.debug, private_mode=False,
                  storage_path=str(ROOT / "data" / "webview"))


if __name__ == "__main__":
    main()

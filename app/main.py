"""Start Ultron: one frameless window that is either the small top bar or the full dashboard."""
from __future__ import annotations

import argparse
import sys
from pathlib import Path

APP_DIR = Path(__file__).resolve().parent
ROOT = APP_DIR.parent
sys.path.insert(0, str(APP_DIR))

import webview  # noqa: E402

from api import Api  # noqa: E402


def register_hotkeys(window, talk_key: str) -> None:
    """Global shortcuts (work even when Ultron is minimised to the top bar).

    Ctrl+Space         open the dashboard and type
    Ctrl+Shift+Space   talk to Ultron (configurable: listen.hotkey in settings.yaml)
    """
    try:
        import keyboard
    except ImportError:
        return
    for combo, js in (("ctrl+space", "window.ultron && window.ultron.hotkey()"),
                      (talk_key, "window.ultron && window.ultron.listen()")):
        try:
            keyboard.add_hotkey(combo, lambda js=js: window.evaluate_js(js), suppress=False)
        except Exception as exc:  # noqa: BLE001
            print(f"[hotkey] {combo} not available: {exc}")


def main() -> None:
    parser = argparse.ArgumentParser(description="Ultron personal assistant")
    parser.add_argument("--debug", action="store_true", help="open developer tools")
    parser.add_argument("--full", action="store_true", help="start with the full dashboard")
    args = parser.parse_args()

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

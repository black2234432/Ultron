"""Only one Ultron at a time.

The first Ultron listens on a local port (this PC only). Starting Ultron again (run.bat while it already
runs with Windows) does not open a second one: it asks the first to show its dashboard, then quits.
"""
from __future__ import annotations

import socket
import threading
import time

PORT = 47913
HELLO = b"ULTRON-SHOW\n"


class Instance:
    def __init__(self, sock: socket.socket | None):
        self._sock = sock
        self.on_show = lambda: None

    def serve(self) -> None:
        if self._sock is None:
            return
        threading.Thread(target=self._loop, daemon=True, name="instance").start()

    def _loop(self) -> None:
        while True:
            try:
                conn, _ = self._sock.accept()
            except OSError:
                return                                  # closed
            with conn:
                conn.settimeout(2)
                try:
                    if conn.recv(32) == HELLO:
                        conn.recv(1)        # wait for the other side to close first: the port is not held afterwards
                        self.on_show()
                except OSError:
                    pass

    def close(self) -> None:
        if self._sock is not None:
            try:
                self._sock.close()
            except OSError:
                pass


def _bind(port: int) -> socket.socket | None:
    s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    if hasattr(socket, "SO_EXCLUSIVEADDRUSE"):                  # Windows: nobody else may share the port
        s.setsockopt(socket.SOL_SOCKET, socket.SO_EXCLUSIVEADDRUSE, 1)
    else:                                                       # elsewhere this still refuses a 2nd listener
        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    try:
        s.bind(("127.0.0.1", port))
        s.listen(2)
        return s
    except OSError:
        s.close()
        return None


def _ask_to_show(port: int) -> bool:
    try:
        with socket.create_connection(("127.0.0.1", port), timeout=2) as c:
            c.sendall(HELLO)
        return True
    except OSError:
        return False


def claim(port: int = PORT, tries: int = 5) -> Instance | None:
    """The Instance if this is the only Ultron, else None (and the running one was asked to show itself)."""
    for attempt in range(tries):
        s = _bind(port)
        if s is not None:
            return Instance(s)
        if _ask_to_show(port):
            return None                                         # another Ultron is running
        time.sleep(1)                                           # the port is just being released: try again
    return Instance(None)                                       # never refuse to start over a stuck port

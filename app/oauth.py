"""Catches a browser sign-in on this PC (http://127.0.0.1:PORT/...?code=...) for Google Calendar."""
from __future__ import annotations

import base64
import hashlib
import secrets
from http.server import BaseHTTPRequestHandler, HTTPServer
from urllib.parse import parse_qs, urlparse


def pkce_pair() -> tuple[str, str]:
    """(verifier, S256 challenge)."""
    verifier = secrets.token_urlsafe(48)
    challenge = base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).decode().rstrip("=")
    return verifier, challenge


def callback_server(service: str, host: str = "127.0.0.1", port: int = 0, path: str = "/") -> HTTPServer:
    """A one-shot local web server. port 0 = any free port (read it from server.server_port)."""
    server = HTTPServer((host, port), _Handler)
    server.timeout = 0.5
    server.result = {}            # type: ignore[attr-defined]
    server.path_wanted = path     # type: ignore[attr-defined]
    server.service = service      # type: ignore[attr-defined]
    return server


class _Handler(BaseHTTPRequestHandler):
    def do_GET(self):  # noqa: N802
        u = urlparse(self.path)
        if u.path != self.server.path_wanted or not u.query:  # type: ignore[attr-defined]
            self.send_response(404)
            self.end_headers()
            return
        q = {k: v[0] for k, v in parse_qs(u.query).items()}
        self.server.result = q  # type: ignore[attr-defined]
        ok = "code" in q
        name = self.server.service.upper()  # type: ignore[attr-defined]
        body = PAGE.format(
            title=f"ULTRON · {name} CONNECTED" if ok else f"ULTRON · {name} NOT CONNECTED",
            text=("You can close this tab, sir. · Vous pouvez fermer cet onglet, monsieur." if ok else
                  "Access was not granted. · L'accès n'a pas été accordé."),
        ).encode("utf-8")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):  # silence
        pass


PAGE = """<!DOCTYPE html><html><head><meta charset="utf-8"><title>Ultron</title></head>
<body style="margin:0;height:100vh;display:grid;place-items:center;background:#070304;color:#f3e6e6;
font-family:Segoe UI,system-ui,sans-serif"><div style="text-align:center;padding:40px 56px;border-radius:28px;
background:rgba(255,255,255,.05);border:1px solid rgba(255,60,60,.35);box-shadow:0 0 60px rgba(230,29,29,.25)">
<div style="width:64px;height:64px;margin:0 auto 18px;border-radius:50%;background:radial-gradient(circle at 40% 35%,
#ff8a8a,#e61d1d 45%,#3a0505);box-shadow:0 0 40px #e61d1d"></div>
<h1 style="letter-spacing:.2em;font-size:18px;margin:0 0 10px">{title}</h1>
<p style="opacity:.75;margin:0">{text}</p></div></body></html>"""

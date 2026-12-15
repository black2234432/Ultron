"""Tiny JSON-over-HTTPS helper (standard library only) for Telegram and Google Calendar.

`request_json` returns (status, body). Network failures raise `Offline`.
Tests replace it with a fake function of the same shape.
"""
from __future__ import annotations

import json
import socket
import urllib.error
import urllib.request
from urllib.parse import urlencode


class Offline(Exception):
    """No answer from the server (no internet, DNS, timeout)."""


def request_json(method: str, url: str, *, params: dict | None = None, form: dict | None = None,
                 body: dict | None = None, headers: dict | None = None, timeout: float = 10) -> tuple[int, dict]:
    if params:
        url += ("&" if "?" in url else "?") + urlencode(params)
    data = None
    hdrs = {"Accept": "application/json", "User-Agent": "Ultron/1.0", **(headers or {})}
    if form is not None:
        data = urlencode(form).encode()
        hdrs["Content-Type"] = "application/x-www-form-urlencoded"
    elif body is not None:
        data = json.dumps(body).encode()
        hdrs["Content-Type"] = "application/json"
    req = urllib.request.Request(url, data=data, headers=hdrs, method=method)
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:  # noqa: S310 (fixed https hosts)
            return r.status, _parse(r.read())
    except urllib.error.HTTPError as e:
        return e.code, _parse(e.read())
    except (urllib.error.URLError, socket.timeout, TimeoutError, ConnectionError, OSError) as e:
        raise Offline(str(e)) from e


def _parse(raw: bytes) -> dict:
    try:
        out = json.loads(raw.decode("utf-8") or "{}")
    except ValueError:
        return {}
    return out if isinstance(out, dict) else {"data": out}

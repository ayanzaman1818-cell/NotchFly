#!/usr/bin/env python3
"""Zero-dependency CLI (`jarvis-activity`) for pushing Live Activities to J.A.R.V.I.S. Notch.

Usage:
  python scripts/jarvis_activity.py push --id build --kind build --title "cargo build" --progress 0.4
  python scripts/jarvis_activity.py push --id call1 --kind call --title "Alex" --subtitle "Discord Call"
  python scripts/jarvis_activity.py end --id build
  python scripts/jarvis_activity.py list
"""

from __future__ import annotations

import argparse
import http.client
import json
import os
import pathlib
import sys
from typing import Any

DEFAULT_HOST = "127.0.0.1"
DEFAULT_PORT = 18766


def load_token(explicit: str | None = None) -> str:
    if explicit:
        return explicit.strip()
    env_tok = os.environ.get("JARVIS_ACTIVITY_TOKEN", "").strip()
    if env_tok:
        return env_tok
    appdata = os.environ.get("APPDATA", ".")
    p = pathlib.Path(appdata) / "JARVIS-Notch" / "activity_token"
    if p.is_file():
        return p.read_text(encoding="utf-8").strip()
    return ""


def api_request(
    method: str,
    path: str,
    *,
    body: dict[str, Any] | None = None,
    token: str | None = None,
    port: int = DEFAULT_PORT,
) -> tuple[int, dict[str, Any]]:
    tok = load_token(token)
    conn = http.client.HTTPConnection(DEFAULT_HOST, port, timeout=5)
    headers = {"Authorization": f"Bearer {tok}"}
    raw = None
    if body is not None:
        raw = json.dumps(body).encode("utf-8")
        headers["Content-Type"] = "application/json"
    conn.request(method, path, body=raw, headers=headers)
    resp = conn.getresponse()
    txt = resp.read().decode("utf-8", errors="replace")
    code = resp.status
    conn.close()
    try:
        return code, json.loads(txt)
    except Exception:
        return code, {"ok": False, "raw": txt}


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(prog="jarvis-activity", description="Push Live Activities to J.A.R.V.I.S. Notch")
    ap.add_argument("--port", type=int, default=DEFAULT_PORT)
    ap.add_argument("--token", default=None)
    sub = ap.add_subparsers(dest="cmd", required=True)

    p_push = sub.add_parser("push", help="Create or update a Live Activity")
    p_push.add_argument("--id", required=True)
    p_push.add_argument("--kind", default="custom", choices=["call", "download", "build", "timer", "delivery", "alert", "custom"])
    p_push.add_argument("--title", required=True)
    p_push.add_argument("--subtitle", default="")
    p_push.add_argument("--source", default="cli")
    p_push.add_argument("--progress", type=float, default=None)
    p_push.add_argument("--accent", default=None)
    p_push.add_argument("--priority", type=int, default=0)
    p_push.add_argument("--ttl", type=int, default=300)
    p_push.add_argument("--callback-url", default=None)

    p_end = sub.add_parser("end", help="End a Live Activity")
    p_end.add_argument("--id", required=True)

    sub.add_parser("list", help="List active Live Activities")
    sub.add_parser("actions", help="Poll triggered action clicks")

    args = ap.parse_args(argv)
    if args.cmd == "push":
        payload: dict[str, Any] = {
            "v": 1,
            "source": args.source,
            "kind": args.kind,
            "title": args.title,
            "subtitle": args.subtitle,
            "priority": args.priority,
            "ttl": args.ttl,
        }
        if args.progress is not None:
            payload["progress"] = args.progress
        if args.accent:
            payload["accent"] = args.accent
        if args.callback_url:
            payload["callback_url"] = args.callback_url
        if args.kind == "call":
            payload["actions"] = [
                {"id": "accept", "label": "Accept", "style": "primary"},
                {"id": "decline", "label": "Decline", "style": "danger"},
            ]
        code, data = api_request("PUT", f"/activities/{args.id}", body=payload, token=args.token, port=args.port)
    elif args.cmd == "end":
        code, data = api_request("DELETE", f"/activities/{args.id}", token=args.token, port=args.port)
    elif args.cmd == "list":
        code, data = api_request("GET", "/activities", token=args.token, port=args.port)
    else:
        code, data = api_request("GET", "/actions", token=args.token, port=args.port)

    print(json.dumps({"status": code, **data}))
    return 0 if 200 <= code < 300 else 1


if __name__ == "__main__":
    raise SystemExit(main())

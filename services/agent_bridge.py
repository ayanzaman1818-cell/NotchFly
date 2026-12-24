"""Localhost HTTP bridge (127.0.0.1:18765) exposing JARVIS's full 99-tool autonomous agent
to the native Rust+C++20 GPU Notch (Agent Orb, Quick Chat, AI Dropzone) and MCP server."""

from __future__ import annotations

import asyncio
import io
import json
import logging
import re
import subprocess
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from typing import Any

import config
import tools  # noqa: F401 - ensure all 99 tools are registered
from brain.agent import respond
from tools.base import REGISTRY, ToolContext

log = logging.getLogger("jarvis.agent_bridge")

_SERVER: ThreadingHTTPServer | None = None
_LOOP: asyncio.AbstractEventLoop | None = None

_SCREEN_HINT_RE = re.compile(
    r"\b("
    r"explain this|reply to this|read this|summarize this|translate this|fix this|"
    r"what(?:'s| is) on my screen|look at (?:my )?screen|what am i looking at|"
    r"see my screen|check my screen|this screen|on screen|this page|this window|"
    r"this error|what is this"
    r")\b",
    re.IGNORECASE,
)


def _ensure_loop() -> asyncio.AbstractEventLoop:
    global _LOOP
    if _LOOP is not None and _LOOP.is_running():
        return _LOOP
    loop = asyncio.new_event_loop()

    def _run() -> None:
        asyncio.set_event_loop(loop)
        loop.run_forever()

    threading.Thread(target=_run, name="jarvis-agent-bridge-loop", daemon=True).start()
    _LOOP = loop
    return loop


def _capture_screen_png() -> bytes | None:
    try:
        from PIL import ImageGrab

        img = ImageGrab.grab(all_screens=False)
        max_w = 1280
        if img.width > max_w:
            ratio = max_w / float(img.width)
            img = img.resize((max_w, max(1, int(img.height * ratio))))
        buf = io.BytesIO()
        img.save(buf, format="PNG", optimize=True)
        return buf.getvalue()
    except Exception:
        log.debug("Screen capture failed", exc_info=True)
        return None


def _speak_async(text: str) -> None:
    clean = re.sub(r"[`*_#>\[\]()]+", " ", text or "")
    clean = re.sub(r"https?://\S+", "a link", clean)
    clean = re.sub(r"\s+", " ", clean).strip()
    if not clean:
        return
    # Keep spoken reply crisp (<= 320 chars)
    if len(clean) > 320:
        cut = clean[:320]
        dot = cut.rfind(".")
        clean = cut[: dot + 1] if dot > 80 else cut + "..."

    def _worker() -> None:
        try:
            ps = (
                "Add-Type -AssemblyName System.Speech; "
                "$s = New-Object System.Speech.Synthesis.SpeechSynthesizer; "
                "$s.Rate = 1; "
                "$s.Speak($env:JARVIS_TTS_TEXT)"
            )
            import os

            env = os.environ.copy()
            env["JARVIS_TTS_TEXT"] = clean
            subprocess.run(
                ["powershell", "-NoProfile", "-WindowStyle", "Hidden", "-Command", ps],
                env=env,
                creationflags=0x08000000,
                timeout=25,
                check=False,
            )
        except Exception:
            log.debug("TTS speak failed", exc_info=True)

    threading.Thread(target=_worker, name="jarvis-tts", daemon=True).start()


def _run_agent_turn(prompt: str, with_screen: bool, speak: bool) -> dict[str, Any]:
    media_bytes: bytes | None = None
    mime_type: str | None = None
    if with_screen or _SCREEN_HINT_RE.search(prompt):
        png = _capture_screen_png()
        if png:
            media_bytes = png
            mime_type = "image/png"

    ctx = ToolContext(chat_id=config.OWNER_ID, user_id=config.OWNER_ID)
    loop = _ensure_loop()
    fut = asyncio.run_coroutine_threadsafe(
        respond(
            ctx,
            prompt,
            media_bytes=media_bytes,
            mime_type=mime_type,
            fast_voice=False,
        ),
        loop,
    )
    reply = fut.result(timeout=110) or "Done, Sir."
    if speak:
        _speak_async(reply)
    return {
        "ok": True,
        "reply": reply,
        "attached_screen": bool(media_bytes),
    }


class _Handler(BaseHTTPRequestHandler):
    def log_message(self, format: str, *args: Any) -> None:
        return  # quiet localhost bridge

    def _send_json(self, code: int, payload: dict[str, Any]) -> None:
        raw = json.dumps(payload, ensure_ascii=False).encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)

    def _read_json(self) -> dict[str, Any]:
        length = int(self.headers.get("Content-Length", "0") or "0")
        if length <= 0:
            return {}
        raw = self.rfile.read(min(length, 2_000_000))
        try:
            val = json.loads(raw.decode("utf-8", errors="replace"))
            return val if isinstance(val, dict) else {}
        except Exception:
            return {}

    def do_GET(self) -> None:
        if self.path.startswith("/health") or self.path.startswith("/status"):
            self._send_json(200, {"ok": True, "tools": len(REGISTRY)})
        else:
            self._send_json(404, {"ok": False, "error": "not_found"})

    def do_POST(self) -> None:
        if self.path in ("/agent", "/chat"):
            data = self._read_json()
            prompt = str(data.get("prompt") or data.get("query") or data.get("text") or "").strip()
            if not prompt:
                self._send_json(400, {"ok": False, "error": "empty_prompt"})
                return
            with_screen = bool(data.get("with_screen", False))
            speak = bool(data.get("speak", False))
            try:
                res = _run_agent_turn(prompt, with_screen=with_screen, speak=speak)
                self._send_json(200, res)
            except Exception as exc:
                log.exception("Agent bridge error for prompt=%r", prompt[:80])
                self._send_json(500, {"ok": False, "error": str(exc)})
            return

        if self.path == "/speak":
            data = self._read_json()
            _speak_async(str(data.get("text") or ""))
            self._send_json(200, {"ok": True})
            return

        # Acknowledge legacy notch UI fire-and-forget posts cleanly
        self._send_json(200, {"ok": True})


def start_agent_bridge(port: int = 18765) -> bool:
    global _SERVER
    if _SERVER is not None:
        return True
    _ensure_loop()
    try:
        srv = ThreadingHTTPServer(("127.0.0.1", port), _Handler)
        srv.daemon_threads = True
        _SERVER = srv
        threading.Thread(
            target=srv.serve_forever,
            name="jarvis-agent-bridge-http",
            daemon=True,
        ).start()
        log.info("JARVIS Autonomous Agent Bridge listening on http://127.0.0.1:%d (%d tools)", port, len(REGISTRY))
        return True
    except OSError as exc:
        log.warning("Could not bind Agent Bridge on 127.0.0.1:%d: %s", port, exc)
        return False

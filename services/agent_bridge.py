"""Localhost HTTP + SSE bridge (127.0.0.1:18765) exposing JARVIS's full 99-tool autonomous agent
to the native Rust+C++20 GPU Notch (Agent Orb, Quick Chat, AI Dropzone) and MCP server.

Backward-compatible endpoints:
  GET  /health              -> {"ok": true, "tools": 99, "active_runs": N}
  POST /agent | /chat       -> synchronous request/response (unchanged contract)
  POST /speak               -> non-blocking TTS

Workstream C streaming & cooperative cancellation endpoints (event schema v=1):
  POST /runs                -> {"ok": true, "run_id": "run_..."}
  GET  /runs                -> {"ok": true, "active_runs": N, "total_tracked": M}
  GET  /runs/{id}/events    -> text/event-stream (run_started, step_started, step_finished,
                               token, approval_required, run_finished, run_cancelled, error)
  POST /runs/{id}/cancel    -> cooperatively halts run before next tool/token & aborts in-flight task
"""

from __future__ import annotations

import asyncio
import hmac
import io
import json
import logging
import os
import re
import secrets
import subprocess
import threading
import time
import uuid
from dataclasses import dataclass, field
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any

import config
import tools  # noqa: F401 - ensure all 99 tools are registered
from brain.agent import EVENT_SCHEMA_VERSION, AgentCancelled, respond
from services.permission_gate import permission_manager
from services.tts_engine import tts_manager
from tools.base import REGISTRY, ToolContext

log = logging.getLogger("jarvis.agent_bridge")

_SERVER: ThreadingHTTPServer | None = None
_BRIDGE_TOKEN: str = ""
_BRIDGE_PORT: int = 18765


def get_bridge_token() -> str:
    """Load or generate a per-install 32-byte hex Bearer token for the localhost Agent Bridge."""
    global _BRIDGE_TOKEN
    if _BRIDGE_TOKEN:
        return _BRIDGE_TOKEN
    appdata = os.environ.get("APPDATA")
    if appdata:
        new_path = Path(appdata) / "NotchFly" / "bridge_token"
        legacy_path = Path(appdata) / "JARVIS-Notch" / "bridge_token"
        if not new_path.is_file() and legacy_path.is_file():
            try:
                new_path.parent.mkdir(parents=True, exist_ok=True)
                new_path.write_text(legacy_path.read_text(encoding="utf-8").strip(), encoding="utf-8")
            except Exception:
                pass
        tok_path = new_path
    else:
        tok_path = Path.home() / ".notchfly_bridge_token"
    try:
        if tok_path.is_file():
            existing = tok_path.read_text(encoding="utf-8").strip()
            if len(existing) >= 32:
                _BRIDGE_TOKEN = existing
                return _BRIDGE_TOKEN
    except Exception:
        pass
    _BRIDGE_TOKEN = secrets.token_hex(32)
    try:
        tok_path.parent.mkdir(parents=True, exist_ok=True)
        tok_path.write_text(_BRIDGE_TOKEN, encoding="utf-8")
    except Exception:
        log.debug("Could not persist bridge_token", exc_info=True)
    return _BRIDGE_TOKEN
_LOOP: asyncio.AbstractEventLoop | None = None


def is_tts_speaking() -> bool:
    return tts_manager.is_speaking()

_SCREEN_HINT_RE = re.compile(
    r"\b("
    r"explain this|reply to this|read this|summarize this|translate this|fix this|"
    r"what(?:'s| is) on my screen|look at (?:my )?screen|what am i looking at|"
    r"see my screen|check my screen|this screen|on screen|this page|this window|"
    r"this error|what is this"
    r")\b",
    re.IGNORECASE,
)


@dataclass
class _RunRecord:
    run_id: str
    prompt: str
    created_at: float = field(default_factory=time.monotonic)
    finished_at: float | None = None
    done: bool = False
    cancel_requested: bool = False
    events: list[dict[str, Any]] = field(default_factory=list)
    cond: threading.Condition = field(default_factory=threading.Condition)
    cancel_event: asyncio.Event | None = None
    task: asyncio.Task[Any] | None = None

    def push_event(self, payload: dict[str, Any], *, terminal: bool = False) -> None:
        with self.cond:
            if self.done:
                return
            self.events.append(payload)
            if terminal:
                self.done = True
                self.finished_at = time.monotonic()
            self.cond.notify_all()


_RUNS_LOCK = threading.Lock()
_RUNS: dict[str, _RunRecord] = {}
_RUN_RETENTION_SEC = 180.0


def _prune_old_runs() -> None:
    now = time.monotonic()
    with _RUNS_LOCK:
        stale = [
            rid
            for rid, rec in _RUNS.items()
            if rec.done and rec.finished_at is not None and (now - rec.finished_at) > _RUN_RETENTION_SEC
        ]
        for rid in stale:
            _RUNS.pop(rid, None)


def active_run_count() -> int:
    with _RUNS_LOCK:
        return sum(1 for r in _RUNS.values() if not r.done)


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


def _speak_async(text: str, backend: str = "sapi") -> None:
    tts_manager.speak_text(text, backend=backend)


def _run_agent_turn(
    prompt: str,
    with_screen: bool,
    speak: bool,
    permission_gate: bool = False,
    tts_backend: str = "sapi",
) -> dict[str, Any]:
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
            permission_gate=permission_gate,
        ),
        loop,
    )
    reply = fut.result(timeout=170) or "Done, Sir."
    if speak:
        _speak_async(reply, backend=tts_backend)
    return {
        "ok": True,
        "reply": reply,
        "attached_screen": bool(media_bytes),
    }


def start_streaming_run(
    prompt: str,
    *,
    with_screen: bool = False,
    speak: bool = False,
    permission_gate: bool = False,
    permission_timeout_sec: float | None = None,
    tts_backend: str = "sapi",
) -> _RunRecord:
    """Create a tracked async agent run that emits versioned SSE events and supports cancellation."""
    _prune_old_runs()
    run_id = f"run_{uuid.uuid4().hex[:12]}"
    rec = _RunRecord(run_id=run_id, prompt=prompt)
    with _RUNS_LOCK:
        _RUNS[run_id] = rec

    rec.push_event(
        {
            "v": EVENT_SCHEMA_VERSION,
            "type": "run_started",
            "run_id": run_id,
            "input": prompt,
        }
    )

    loop = _ensure_loop()

    async def _driver() -> None:
        cancel_ev = asyncio.Event()
        rec.cancel_event = cancel_ev
        if rec.cancel_requested:
            cancel_ev.set()

        try:
            if cancel_ev.is_set():
                raise AgentCancelled("Cancelled before start")

            media_bytes: bytes | None = None
            mime_type: str | None = None
            if with_screen or _SCREEN_HINT_RE.search(prompt):
                png = await asyncio.to_thread(_capture_screen_png)
                if png:
                    media_bytes = png
                    mime_type = "image/png"

            if cancel_ev.is_set():
                raise AgentCancelled("Cancelled after screen capture")

            ctx = ToolContext(chat_id=config.OWNER_ID, user_id=config.OWNER_ID)
            tts_stream = (
                tts_manager.start_stream(backend=tts_backend)
                if (speak and (tts_backend or "sapi").lower() != "sapi")
                else None
            )

            def _on_event(ev: dict[str, Any]) -> None:
                rec.push_event(ev)
                if tts_stream is not None and ev.get("type") == "token":
                    tts_stream.push_token(str(ev.get("text") or ""))

            reply = await respond(
                ctx,
                prompt,
                media_bytes=media_bytes,
                mime_type=mime_type,
                fast_voice=False,
                run_id=run_id,
                event_cb=_on_event,
                cancel_event=cancel_ev,
                permission_gate=permission_gate,
                permission_timeout_sec=permission_timeout_sec,
            )
            if cancel_ev.is_set() or rec.cancel_requested:
                if tts_stream is not None:
                    tts_stream.cancel()
                raise AgentCancelled("Cancelled before finish")

            final_text = (reply or "Done, Sir.").strip()
            rec.push_event(
                {
                    "v": EVENT_SCHEMA_VERSION,
                    "type": "run_finished",
                    "run_id": run_id,
                    "final_text": final_text,
                    "attached_screen": bool(media_bytes),
                },
                terminal=True,
            )
            if speak and not rec.cancel_requested:
                if tts_stream is not None:
                    tts_stream.finish()
                else:
                    _speak_async(final_text, backend=tts_backend)
        except (AgentCancelled, asyncio.CancelledError):
            if speak:
                tts_manager.stop()
            rec.push_event(
                {
                    "v": EVENT_SCHEMA_VERSION,
                    "type": "run_cancelled",
                    "run_id": run_id,
                },
                terminal=True,
            )
        except Exception as exc:
            log.exception("Streaming run %s failed", run_id)
            rec.push_event(
                {
                    "v": EVENT_SCHEMA_VERSION,
                    "type": "error",
                    "run_id": run_id,
                    "message": str(exc),
                },
                terminal=True,
            )
        finally:
            rec.task = None
            if not rec.done:
                rec.push_event(
                    {
                        "v": EVENT_SCHEMA_VERSION,
                        "type": "run_cancelled" if rec.cancel_requested else "error",
                        "run_id": run_id,
                    },
                    terminal=True,
                )

    def _spawn_on_loop() -> None:
        task = loop.create_task(_driver(), name=f"jarvis-run-{run_id}")
        rec.task = task
        if rec.cancel_requested:
            if rec.cancel_event is not None:
                rec.cancel_event.set()
            task.cancel()

    loop.call_soon_threadsafe(_spawn_on_loop)
    return rec


def cancel_streaming_run(run_id: str) -> tuple[bool, str]:
    """Request cooperative + in-flight cancellation for an active run."""
    with _RUNS_LOCK:
        rec = _RUNS.get(run_id)
    if rec is None:
        return False, "not_found"
    if rec.done:
        return True, "already_done"

    rec.cancel_requested = True
    loop = _ensure_loop()

    def _do_cancel() -> None:
        if rec.cancel_event is not None:
            rec.cancel_event.set()
        if rec.task is not None and not rec.task.done():
            rec.task.cancel()

    loop.call_soon_threadsafe(_do_cancel)
    return True, "cancelling"


class _Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, format: str, *args: Any) -> None:
        return  # quiet localhost bridge

    def _send_json(self, code: int, payload: dict[str, Any]) -> None:
        raw = json.dumps(payload, ensure_ascii=False).encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(raw)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(raw)
        self.wfile.flush()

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

    def _stream_sse(self, run_id: str) -> None:
        with _RUNS_LOCK:
            rec = _RUNS.get(run_id)
        if rec is None:
            self._send_json(404, {"ok": False, "error": "run_not_found"})
            return

        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream; charset=utf-8")
        self.send_header("Cache-Control", "no-cache")
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.flush()

        idx = 0
        try:
            while True:
                batch: list[dict[str, Any]] = []
                is_done = False
                with rec.cond:
                    if idx >= len(rec.events) and not rec.done:
                        rec.cond.wait(timeout=10.0)
                    if idx < len(rec.events):
                        batch = rec.events[idx:]
                        idx = len(rec.events)
                    is_done = rec.done and idx >= len(rec.events)

                if batch:
                    for ev in batch:
                        ev_type = str(ev.get("type") or "message")
                        line = f"event: {ev_type}\ndata: {json.dumps(ev, ensure_ascii=False)}\n\n"
                        self.wfile.write(line.encode("utf-8"))
                    self.wfile.flush()
                elif not is_done:
                    self.wfile.write(b": keepalive\n\n")
                    self.wfile.flush()

                if is_done:
                    break
        except (BrokenPipeError, ConnectionResetError, OSError):
            return

    def _check_bridge_auth(self) -> bool:
        """Enforce localhost Host header, block browser cross-origin Origin headers, and require Bearer token."""
        origin = (self.headers.get("Origin") or "").strip()
        if origin:
            self._send_json(403, {"ok": False, "error": "forbidden_origin"})
            return False
        host = (self.headers.get("Host") or "").strip().lower()
        actual_port = getattr(self.server, "server_port", _BRIDGE_PORT)
        allowed_hosts = {
            f"127.0.0.1:{actual_port}",
            f"localhost:{actual_port}",
            "127.0.0.1",
            "localhost",
        }
        if host and host not in allowed_hosts:
            self._send_json(403, {"ok": False, "error": "forbidden_host"})
            return False
        expected = get_bridge_token()
        auth = (self.headers.get("Authorization") or "").strip()
        provided = ""
        if auth.lower().startswith("bearer "):
            provided = auth[7:].strip()
        if not provided or not hmac.compare_digest(provided, expected):
            self._send_json(401, {"ok": False, "error": "unauthorized"})
            return False
        return True

    def do_GET(self) -> None:
        path = self.path.split("?", 1)[0]
        if path == "/health":
            self._send_json(200, {"ok": True})
            return
        if not self._check_bridge_auth():
            return
        if path == "/status":
            self._send_json(
                200,
                {
                    "ok": True,
                    "tools": len(REGISTRY),
                    "active_runs": active_run_count(),
                    "tts_speaking": is_tts_speaking(),
                    "tts_envelope": round(tts_manager.envelope(), 3),
                },
            )
            return
        if path == "/state":
            self._send_json(
                200,
                {
                    "online": True,
                    "tts_speaking": is_tts_speaking(),
                    "tts_envelope": round(tts_manager.envelope(), 3),
                    "permission": permission_manager.active_permission_state(),
                },
            )
            return
        if path == "/runs":
            with _RUNS_LOCK:
                total = len(_RUNS)
                active = sum(1 for r in _RUNS.values() if not r.done)
            self._send_json(200, {"ok": True, "active_runs": active, "total_tracked": total})
            return
        m_ev = re.fullmatch(r"/runs/([A-Za-z0-9_-]+)/events", path)
        if m_ev:
            self._stream_sse(m_ev.group(1))
            return
        self._send_json(404, {"ok": False, "error": "not_found"})

    def do_POST(self) -> None:
        if not self._check_bridge_auth():
            return
        path = self.path.split("?", 1)[0]

        if path == "/permission-respond":
            data = self._read_json()
            token = str(data.get("token") or "").strip()
            approved = bool(data.get("approved", False))
            session_allow = bool(data.get("session_allow", False))
            if not token:
                self._send_json(400, {"ok": False, "error": "missing_token"})
                return
            ok, decision = permission_manager.resolve(
                token,
                approved=approved,
                session_allow=session_allow,
            )
            self._send_json(200 if ok else 404, {"ok": ok, "decision": decision})
            return

        if path == "/runs":
            data = self._read_json()
            prompt = str(data.get("prompt") or data.get("query") or data.get("text") or "").strip()
            if not prompt:
                self._send_json(400, {"ok": False, "error": "empty_prompt"})
                return
            with_screen = bool(data.get("with_screen", False))
            speak = bool(data.get("speak", False))
            perm_gate = bool(data.get("permission_gate", True))
            perm_to = data.get("permission_timeout_sec")
            tts_be = str(data.get("tts_backend") or "sapi")
            rec = start_streaming_run(
                prompt,
                with_screen=with_screen,
                speak=speak,
                permission_gate=perm_gate,
                permission_timeout_sec=float(perm_to) if perm_to is not None else None,
                tts_backend=tts_be,
            )
            self._send_json(202, {"ok": True, "run_id": rec.run_id})
            return

        m_can = re.fullmatch(r"/runs/([A-Za-z0-9_-]+)/cancel", path)
        if m_can:
            ok, status = cancel_streaming_run(m_can.group(1))
            code = 200 if ok else 404
            self._send_json(code, {"ok": ok, "run_id": m_can.group(1), "status": status})
            return

        if path in ("/agent", "/chat"):
            data = self._read_json()
            prompt = str(data.get("prompt") or data.get("query") or data.get("text") or "").strip()
            if not prompt:
                self._send_json(400, {"ok": False, "error": "empty_prompt"})
                return
            with_screen = bool(data.get("with_screen", False))
            speak = bool(data.get("speak", False))
            perm_gate = bool(data.get("permission_gate", True))
            tts_be = str(data.get("tts_backend") or "sapi")
            try:
                res = _run_agent_turn(
                    prompt,
                    with_screen=with_screen,
                    speak=speak,
                    permission_gate=perm_gate,
                    tts_backend=tts_be,
                )
                self._send_json(200, res)
            except Exception as exc:
                log.exception("Agent bridge error for prompt=%r", prompt[:80])
                self._send_json(500, {"ok": False, "error": str(exc)})
            return

        if path == "/speak":
            data = self._read_json()
            _speak_async(str(data.get("text") or ""), backend=str(data.get("tts_backend") or "sapi"))
            self._send_json(200, {"ok": True})
            return

        if path == "/tts/stop":
            tts_manager.stop()
            self._send_json(200, {"ok": True})
            return

        # Acknowledge legacy notch UI fire-and-forget posts cleanly
        self._send_json(200, {"ok": True})


def start_agent_bridge(port: int = 18765) -> bool:
    global _SERVER, _BRIDGE_PORT
    if _SERVER is not None:
        return True
    _BRIDGE_PORT = int(port)
    get_bridge_token()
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

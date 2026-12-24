"""Natural Streaming TTS Engine with Barge-In & Envelope Feed (Workstream E).

Pluggable backends (default `sapi` preserved for backward compatibility):
  - `sapi`   : Built-in Windows System.Speech SpeechSynthesizer (zero extra RAM, cancellable).
  - `kokoro` : Local Apache-2.0 Kokoro-82M ONNX (`kokoro-v1.0.int8.onnx` + `voices-v1.0.bin`,
               British male voice `bm_george`), sentence/clause streamed with 8 ms Hann cross-fades
               (zero clicks between chunks), live RMS amplitude envelope, and < 30 ms stop.
  - `edge`   : Optional opt-in cloud backend (`edge-tts` `en-GB-RyanNeural`).
               NOTE: `edge-tts` uses an unofficial Microsoft Edge endpoint (no API key, subject
               to Microsoft ToS/changes) and is strictly opt-in.

When hosted inside a Python interpreter without `kokoro_onnx` (e.g., Python 3.15 running `main.py`),
`TtsManager` automatically talks to a persistent warm Python 3.12 worker (`python -u services/tts_engine.py --worker`)
over stdin/stdout JSON lines so Kokoro stays hot with < 400 ms time-to-first-audio and instant cancel.
"""

from __future__ import annotations

import json
import logging
import os
import pathlib
import queue
import re
import subprocess
import sys
import threading
import time
import urllib.request
from typing import Any

log = logging.getLogger("jarvis.tts_engine")

KOKORO_DIR = pathlib.Path(__file__).resolve().parent.parent / ".cache" / "models" / "kokoro"
KOKORO_URLS: dict[str, str] = {
    "kokoro-v1.0.int8.onnx": "https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.0/kokoro-v1.0.int8.onnx",
    "voices-v1.0.bin": "https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.0/voices-v1.0.bin",
}
DEFAULT_KOKORO_VOICE = "bm_george"  # Refined British male voice (JARVIS)
DEFAULT_KOKORO_LANG = "en-gb"
DEFAULT_EDGE_VOICE = "en-GB-RyanNeural"

_CLAUSE_SPLIT_RE = re.compile(r"(?<=[.!?;:\n])\s+")


def clean_for_speech(text: str) -> str:
    s = re.sub(r"```.*?```", " code snippet ", text or "", flags=re.DOTALL)
    s = re.sub(r"[`*_#>\[\]()]+", " ", s)
    s = re.sub(r"https?://\S+", "a link", s)
    s = re.sub(r"\s+", " ", s).strip()
    return s


def split_clauses(buffer: str, *, flush: bool = False, min_chars: int = 18) -> tuple[list[str], str]:
    """Split a streaming text buffer into ready-to-speak sentence/clause chunks."""
    if not buffer:
        return [], ""
    parts = _CLAUSE_SPLIT_RE.split(buffer)
    if not flush and len(parts) <= 1:
        return [], buffer

    ready: list[str] = []
    carry = ""
    candidates = parts if flush else parts[:-1]
    remainder = "" if flush else parts[-1]

    for seg in candidates:
        seg = seg.strip()
        if not seg:
            continue
        carry = f"{carry} {seg}".strip() if carry else seg
        if len(carry) >= min_chars or flush:
            cleaned = clean_for_speech(carry)
            if cleaned:
                ready.append(cleaned)
            carry = ""

    if carry:
        if flush:
            cleaned = clean_for_speech(carry)
            if cleaned:
                ready.append(cleaned)
        else:
            remainder = f"{carry} {remainder}".strip() if remainder else carry

    return ready, remainder


def ensure_kokoro_models(model_dir: pathlib.Path = KOKORO_DIR) -> tuple[pathlib.Path, pathlib.Path]:
    """Ensure Apache-2.0 Kokoro-82M ONNX weights & voices exist locally."""
    model_dir.mkdir(parents=True, exist_ok=True)
    for fname, url in KOKORO_URLS.items():
        dst = model_dir / fname
        if not dst.is_file() or dst.stat().st_size < 1_000_000:
            tmp = dst.with_suffix(".part")
            urllib.request.urlretrieve(url, tmp)
            tmp.replace(dst)
    return model_dir / "kokoro-v1.0.int8.onnx", model_dir / "voices-v1.0.bin"


def apply_boundary_fade(samples: Any, sr: int = 24000, fade_ms: float = 8.0) -> Any:
    """Apply an 8 ms raised-cosine (Hann) fade-in & fade-out to eliminate chunk boundary clicks."""
    import numpy as np

    arr = np.asarray(samples, dtype=np.float32).copy()
    n = arr.shape[0]
    if n < 8:
        return arr
    fade_n = min(max(4, int(sr * (fade_ms / 1000.0))), n // 3)
    ramp = 0.5 * (1.0 - np.cos(np.linspace(0.0, np.pi, fade_n, dtype=np.float32)))
    arr[:fade_n] *= ramp
    arr[-fade_n:] *= ramp[::-1]
    return arr


class KokoroLocalSynthesizer:
    """In-process streaming Kokoro-82M ONNX synthesizer + zero-click sounddevice playback + RMS envelope."""

    def __init__(
        self,
        *,
        model_dir: pathlib.Path = KOKORO_DIR,
        voice: str = DEFAULT_KOKORO_VOICE,
        lang: str = DEFAULT_KOKORO_LANG,
        speed: float = 1.06,
    ) -> None:
        self.model_dir = model_dir
        self.voice = voice
        self.lang = lang
        self.speed = speed
        self._kokoro: Any = None
        self._load_lock = threading.Lock()
        self._stop_ev = threading.Event()
        self._speaking_ev = threading.Event()
        self._envelope: float = 0.0
        self._active_stream: Any = None
        self._stream_lock = threading.Lock()
        self._clause_q: queue.Queue[str | None] = queue.Queue()
        self._play_thread: threading.Thread | None = None

    def ensure_loaded(self) -> Any:
        if self._kokoro is not None:
            return self._kokoro
        with self._load_lock:
            if self._kokoro is not None:
                return self._kokoro
            from kokoro_onnx import Kokoro

            model_path, voices_path = ensure_kokoro_models(self.model_dir)
            self._kokoro = Kokoro(str(model_path), str(voices_path))
            return self._kokoro

    def synthesize_clause(self, text: str) -> tuple[Any, int]:
        """Synthesize a single clause to click-free float32 PCM (`samples, sample_rate`)."""
        clean = clean_for_speech(text)
        if not clean:
            import numpy as np

            return np.zeros(0, dtype=np.float32), 24000
        kokoro = self.ensure_loaded()
        samples, sr = kokoro.create(clean, voice=self.voice, speed=self.speed, lang=self.lang)
        return apply_boundary_fade(samples, sr=int(sr), fade_ms=8.0), int(sr)

    @property
    def is_speaking(self) -> bool:
        return self._speaking_ev.is_set()

    @property
    def envelope(self) -> float:
        return self._envelope if self._speaking_ev.is_set() else 0.0

    def stop(self) -> None:
        """Immediately halt playback and discard queued clauses (< 30 ms)."""
        self._stop_ev.set()
        while True:
            try:
                self._clause_q.get_nowait()
            except queue.Empty:
                break
        with self._stream_lock:
            st = self._active_stream
            self._active_stream = None
        if st is not None:
            try:
                st.abort()
                st.close()
            except Exception:
                pass
        self._speaking_ev.clear()
        self._envelope = 0.0

    def play_clauses(
        self,
        clauses: list[str],
        *,
        on_envelope: Any = None,
        on_speaking: Any = None,
        play_audio: bool = True,
    ) -> float | None:
        """Synthesize & play clauses back-to-back, returning time-to-first-audio in ms."""
        import numpy as np

        self.stop()
        self._stop_ev.clear()
        t_start = time.perf_counter()
        ttfa_ms: float | None = None

        sd = None
        if play_audio:
            try:
                import sounddevice as _sd

                sd = _sd
            except Exception:
                sd = None

        self._speaking_ev.set()
        if on_speaking:
            on_speaking(True)

        out_stream = None
        try:
            env_smooth = 0.0
            for clause in clauses:
                if self._stop_ev.is_set():
                    break
                pcm, sr = self.synthesize_clause(clause)
                if self._stop_ev.is_set() or pcm.shape[0] == 0:
                    continue
                if ttfa_ms is None:
                    ttfa_ms = (time.perf_counter() - t_start) * 1000.0

                if sd is not None and out_stream is None:
                    out_stream = sd.OutputStream(samplerate=sr, channels=1, dtype="float32", blocksize=480)
                    out_stream.start()
                    with self._stream_lock:
                        self._active_stream = out_stream

                # Stream in 20 ms blocks so stop() interrupts in <= 20 ms and envelope updates at 50 Hz
                blk = max(1, int(sr * 0.02))
                for pos in range(0, pcm.shape[0], blk):
                    if self._stop_ev.is_set():
                        break
                    seg = pcm[pos : pos + blk]
                    rms = float(np.sqrt(np.mean(seg * seg))) if seg.size else 0.0
                    target = min(1.0, rms * 3.8)
                    alpha = 0.55 if target > env_smooth else 0.14
                    env_smooth = env_smooth + (target - env_smooth) * alpha
                    self._envelope = env_smooth
                    if on_envelope:
                        on_envelope(env_smooth)
                    if out_stream is not None:
                        try:
                            out_stream.write(seg.reshape(-1, 1))
                        except Exception:
                            break
                    else:
                        time.sleep(0.005)
        finally:
            with self._stream_lock:
                st = self._active_stream
                self._active_stream = None
            if st is not None:
                try:
                    if self._stop_ev.is_set():
                        st.abort()
                    else:
                        st.stop()
                    st.close()
                except Exception:
                    pass
            self._speaking_ev.clear()
            self._envelope = 0.0
            if on_envelope:
                on_envelope(0.0)
            if on_speaking:
                on_speaking(False)

        return ttfa_ms


class TtsStreamHandle:
    """Streaming token-to-clause handle paired with Workstream C token events."""

    def __init__(self, manager: "TtsManager", backend: str) -> None:
        self._mgr = manager
        self._backend = backend
        self._buf = ""
        self._cancelled = False
        self._clauses_sent = 0

    def push_token(self, text: str) -> None:
        if self._cancelled or not text:
            return
        self._buf += text
        ready, self._buf = split_clauses(self._buf, flush=False)
        for clause in ready:
            self._clauses_sent += 1
            self._mgr._enqueue_clause(clause, backend=self._backend, first=(self._clauses_sent == 1))

    def finish(self) -> None:
        if self._cancelled:
            return
        ready, self._buf = split_clauses(self._buf, flush=True)
        for clause in ready:
            self._clauses_sent += 1
            self._mgr._enqueue_clause(clause, backend=self._backend, first=(self._clauses_sent == 1))

    def cancel(self) -> None:
        self._cancelled = True
        self._buf = ""
        self._mgr.stop()


class TtsManager:
    """Unified TTS coordinator for `agent_bridge.py` (`sapi`, `kokoro`, `edge`) with barge-in stop."""

    def __init__(self) -> None:
        self._lock = threading.Lock()
        self._speaking = threading.Event()
        self._envelope: float = 0.0
        self._sapi_proc: subprocess.Popen[Any] | None = None
        self._sapi_stop = threading.Event()
        self._worker_proc: subprocess.Popen[Any] | None = None
        self._worker_ready = threading.Event()
        self._local_kokoro: KokoroLocalSynthesizer | None = None
        self._in_process_ok = self._probe_in_process_kokoro()

    @staticmethod
    def _probe_in_process_kokoro() -> bool:
        try:
            import importlib.util

            return bool(importlib.util.find_spec("kokoro_onnx")) and bool(importlib.util.find_spec("sounddevice"))
        except Exception:
            return False

    def is_speaking(self) -> bool:
        return self._speaking.is_set()

    def envelope(self) -> float:
        return self._envelope if self._speaking.is_set() else 0.0

    def _ensure_worker(self) -> subprocess.Popen[Any] | None:
        with self._lock:
            if self._worker_proc is not None and self._worker_proc.poll() is None:
                return self._worker_proc
            self._worker_ready.clear()
            script = str(pathlib.Path(__file__).resolve())
            try:
                proc = subprocess.Popen(
                    ["python", "-u", script, "--worker"],
                    stdin=subprocess.PIPE,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.DEVNULL,
                    creationflags=0x08000000 if os.name == "nt" else 0,
                )
            except Exception:
                return None
            self._worker_proc = proc

            def _reader() -> None:
                assert proc.stdout is not None
                for raw in proc.stdout:
                    line = raw.decode("utf-8", errors="replace").strip()
                    if line == "TTS_READY":
                        self._worker_ready.set()
                    elif line.startswith("SPEAKING|"):
                        if line.endswith("1"):
                            self._speaking.set()
                        else:
                            self._speaking.clear()
                            self._envelope = 0.0
                    elif line.startswith("ENV|"):
                        try:
                            self._envelope = float(line[4:])
                        except ValueError:
                            pass
                self._speaking.clear()
                self._envelope = 0.0

            threading.Thread(target=_reader, name="jarvis-tts-worker-reader", daemon=True).start()
            return proc

    def _send_worker_cmd(self, payload: dict[str, Any]) -> bool:
        proc = self._ensure_worker()
        if proc is None or proc.stdin is None:
            return False
        try:
            proc.stdin.write((json.dumps(payload, ensure_ascii=False) + "\n").encode("utf-8"))
            proc.stdin.flush()
            return True
        except Exception:
            return False

    def _enqueue_clause(self, clause: str, *, backend: str, first: bool) -> None:
        b = (backend or "sapi").strip().lower()
        if b == "kokoro":
            if self._in_process_ok:
                if self._local_kokoro is None:
                    self._local_kokoro = KokoroLocalSynthesizer()
                if first:
                    self._local_kokoro.stop()
                threading.Thread(
                    target=self._local_kokoro.play_clauses,
                    args=([clause],),
                    kwargs={
                        "on_envelope": lambda v: setattr(self, "_envelope", float(v)),
                        "on_speaking": lambda s: self._speaking.set() if s else self._speaking.clear(),
                    },
                    daemon=True,
                ).start()
                return
            if self._send_worker_cmd({"cmd": "speak", "backend": "kokoro", "text": clause, "interrupt": first}):
                return
            b = "sapi"

        if b == "edge":
            if self._send_worker_cmd({"cmd": "speak", "backend": "edge", "text": clause, "interrupt": first}):
                return
            b = "sapi"

        self._speak_sapi_async(clause, interrupt=first)

    def _speak_sapi_async(self, text: str, *, interrupt: bool = True) -> None:
        clean = clean_for_speech(text)
        if not clean:
            return
        if len(clean) > 360:
            cut = clean[:360]
            dot = cut.rfind(".")
            clean = cut[: dot + 1] if dot > 80 else cut + "..."

        if interrupt:
            self._stop_sapi()

        def _worker() -> None:
            self._sapi_stop.clear()
            self._speaking.set()
            self._envelope = 0.45
            try:
                ps = (
                    "Add-Type -AssemblyName System.Speech; "
                    "$s = New-Object System.Speech.Synthesis.SpeechSynthesizer; "
                    "$s.Rate = 1; "
                    "$s.Speak($env:JARVIS_TTS_TEXT)"
                )
                env = os.environ.copy()
                env["JARVIS_TTS_TEXT"] = clean
                proc = subprocess.Popen(
                    ["powershell", "-NoProfile", "-WindowStyle", "Hidden", "-Command", ps],
                    env=env,
                    creationflags=0x08000000 if os.name == "nt" else 0,
                )
                with self._lock:
                    self._sapi_proc = proc
                proc.wait(timeout=25)
            except Exception:
                log.debug("SAPI TTS failed", exc_info=True)
            finally:
                with self._lock:
                    self._sapi_proc = None
                self._speaking.clear()
                self._envelope = 0.0

        threading.Thread(target=_worker, name="jarvis-tts-sapi", daemon=True).start()

    def _stop_sapi(self) -> None:
        self._sapi_stop.set()
        with self._lock:
            p = self._sapi_proc
            self._sapi_proc = None
        if p is not None and p.poll() is None:
            try:
                p.terminate()
            except Exception:
                pass

    def speak_text(self, text: str, *, backend: str = "sapi") -> None:
        clean = clean_for_speech(text)
        if not clean:
            return
        clauses, _ = split_clauses(clean, flush=True)
        if not clauses:
            return
        b = (backend or "sapi").strip().lower()
        if b in ("kokoro", "edge") and not self._in_process_ok:
            if self._send_worker_cmd({"cmd": "speak_clauses", "backend": b, "clauses": clauses}):
                return
            b = "sapi"
        if b == "kokoro" and self._in_process_ok:
            if self._local_kokoro is None:
                self._local_kokoro = KokoroLocalSynthesizer()
            threading.Thread(
                target=self._local_kokoro.play_clauses,
                args=(clauses,),
                kwargs={
                    "on_envelope": lambda v: setattr(self, "_envelope", float(v)),
                    "on_speaking": lambda s: self._speaking.set() if s else self._speaking.clear(),
                },
                daemon=True,
            ).start()
            return
        self._speak_sapi_async(clean, interrupt=True)

    def start_stream(self, *, backend: str = "sapi") -> TtsStreamHandle:
        return TtsStreamHandle(self, backend)

    def stop(self) -> None:
        """Immediately stop any active SAPI, Kokoro, or Edge playback (barge-in)."""
        self._stop_sapi()
        if self._local_kokoro is not None:
            self._local_kokoro.stop()
        with self._lock:
            has_worker = self._worker_proc is not None and self._worker_proc.poll() is None
        if has_worker:
            self._send_worker_cmd({"cmd": "stop"})
        self._speaking.clear()
        self._envelope = 0.0


tts_manager = TtsManager()


def _run_edge_clauses(clauses: list[str], stop_ev: threading.Event) -> None:
    """Opt-in Edge TTS backend (uses unofficial Microsoft endpoint)."""
    import asyncio
    import io
    import tempfile

    import edge_tts

    sys.stdout.write("SPEAKING|1\n")
    sys.stdout.flush()
    try:
        for clause in clauses:
            if stop_ev.is_set():
                break
            with tempfile.NamedTemporaryFile(suffix=".mp3", delete=False) as tf:
                mp3_path = tf.name
            try:
                async def _save() -> None:
                    comm = edge_tts.Communicate(clause, DEFAULT_EDGE_VOICE)
                    await comm.save(mp3_path)

                asyncio.run(_save())
                if stop_ev.is_set():
                    break
                # Play MP3 via PowerShell WPF MediaPlayer (cancellable on stop_ev)
                ps = (
                    "Add-Type -AssemblyName PresentationCore; "
                    "$p = New-Object System.Windows.Media.MediaPlayer; "
                    f"$p.Open([uri]'{mp3_path}'); $p.Play(); "
                    "Start-Sleep -Milliseconds 300; "
                    "while ($p.Position -lt $p.NaturalDuration.TimeSpan) { Start-Sleep -Milliseconds 50 }"
                )
                proc = subprocess.Popen(
                    ["powershell", "-NoProfile", "-WindowStyle", "Hidden", "-Command", ps],
                    creationflags=0x08000000 if os.name == "nt" else 0,
                )
                while proc.poll() is None:
                    if stop_ev.is_set():
                        proc.terminate()
                        break
                    sys.stdout.write("ENV|0.550\n")
                    sys.stdout.flush()
                    time.sleep(0.05)
            finally:
                try:
                    os.unlink(mp3_path)
                except OSError:
                    pass
    finally:
        sys.stdout.write("ENV|0.000\nSPEAKING|0\n")
        sys.stdout.flush()


def _worker_main() -> int:
    """Persistent warm Python 3.12 TTS worker speaking Kokoro/Edge clauses with live envelope."""
    kokoro = KokoroLocalSynthesizer()
    edge_stop = threading.Event()
    play_q: queue.Queue[dict[str, Any]] = queue.Queue()

    def _emit_env(val: float) -> None:
        sys.stdout.write(f"ENV|{val:.3f}\n")
        sys.stdout.flush()

    def _emit_speaking(on: bool) -> None:
        sys.stdout.write(f"SPEAKING|{1 if on else 0}\n")
        sys.stdout.flush()

    def _consumer() -> None:
        while True:
            item = play_q.get()
            if item.get("cmd") == "quit":
                return
            backend = item.get("backend", "kokoro")
            clauses = item.get("clauses") or []
            if not clauses:
                continue
            if backend == "edge":
                edge_stop.clear()
                _run_edge_clauses(clauses, edge_stop)
            else:
                kokoro.play_clauses(clauses, on_envelope=_emit_env, on_speaking=_emit_speaking)

    threading.Thread(target=_consumer, daemon=True).start()
    sys.stdout.write("TTS_READY\n")
    sys.stdout.flush()

    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            msg = json.loads(line)
        except Exception:
            continue
        cmd = msg.get("cmd")
        if cmd == "stop":
            edge_stop.set()
            kokoro.stop()
            while not play_q.empty():
                try:
                    play_q.get_nowait()
                except queue.Empty:
                    break
        elif cmd == "speak":
            if msg.get("interrupt"):
                edge_stop.set()
                kokoro.stop()
            txt = str(msg.get("text") or "").strip()
            if txt:
                play_q.put({"cmd": "run", "backend": msg.get("backend", "kokoro"), "clauses": [txt]})
        elif cmd == "speak_clauses":
            edge_stop.set()
            kokoro.stop()
            clauses = [str(c).strip() for c in (msg.get("clauses") or []) if str(c).strip()]
            if clauses:
                play_q.put({"cmd": "run", "backend": msg.get("backend", "kokoro"), "clauses": clauses})
    return 0


if __name__ == "__main__":
    if "--worker" in sys.argv:
        raise SystemExit(_worker_main())

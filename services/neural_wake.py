"""Low-CPU Neural Wake-Word Engine (Workstream B): openWakeWord `hey_jarvis` + Silero VAD via ONNX Runtime.

Zero scikit-learn / tflite-runtime dependencies — runs the 4 official open-source ONNX models directly
with `onnxruntime` (single-threaded CPU) + `numpy`:
  - `silero_vad.onnx`      (MIT License, Silero Team)
  - `melspectrogram.onnx`  (Apache-2.0, David Scripka / openWakeWord)
  - `embedding_model.onnx` (Apache-2.0, David Scripka / openWakeWord)
  - `hey_jarvis_v0.1.onnx` (Apache-2.0, David Scripka / openWakeWord)

Reads raw 16 kHz 16-bit mono PCM from stdin (fed by Rust's shared multi-mic `waveIn` capture so it
continues working during Discord / game voice chats without opening a second exclusive capture).
Emits `WAKE_READY` on startup and `WAKE|hey jarvis|<score>|<latency_ms>` on detection.
"""

from __future__ import annotations

import argparse
import collections
import io
import os
import pathlib
import sys
import time
import urllib.request
import wave
from dataclasses import dataclass
from typing import Callable

import numpy as np
import onnxruntime as ort

MODEL_DIR = pathlib.Path(__file__).resolve().parent.parent / ".cache" / "models"

MODEL_URLS: dict[str, str] = {
    "melspectrogram.onnx": "https://github.com/dscripka/openWakeWord/releases/download/v0.5.1/melspectrogram.onnx",
    "embedding_model.onnx": "https://github.com/dscripka/openWakeWord/releases/download/v0.5.1/embedding_model.onnx",
    "hey_jarvis_v0.1.onnx": "https://github.com/dscripka/openWakeWord/releases/download/v0.5.1/hey_jarvis_v0.1.onnx",
    "silero_vad.onnx": "https://github.com/dscripka/openWakeWord/releases/download/v0.5.1/silero_vad.onnx",
}

FRAME_SAMPLES = 1280  # 80 ms at 16 kHz
FRAME_BYTES = FRAME_SAMPLES * 2
MEL_CONTEXT = 160 * 3  # 480 samples overlap required by openWakeWord melspectrogram


def ensure_models(model_dir: pathlib.Path = MODEL_DIR) -> dict[str, pathlib.Path]:
    """Ensure all 4 ONNX models exist locally, downloading once on first run."""
    model_dir.mkdir(parents=True, exist_ok=True)
    paths: dict[str, pathlib.Path] = {}
    for fname, url in MODEL_URLS.items():
        dst = model_dir / fname
        if not dst.is_file() or dst.stat().st_size < 10_000:
            tmp = dst.with_suffix(".onnx.part")
            urllib.request.urlretrieve(url, tmp)
            tmp.replace(dst)
        paths[fname] = dst
    return paths


def _make_session(path: pathlib.Path) -> ort.InferenceSession:
    opts = ort.SessionOptions()
    opts.intra_op_num_threads = 1
    opts.inter_op_num_threads = 1
    opts.execution_mode = ort.ExecutionMode.ORT_SEQUENTIAL
    opts.graph_optimization_level = ort.GraphOptimizationLevel.ORT_ENABLE_ALL
    opts.enable_cpu_mem_arena = False
    opts.enable_mem_pattern = False
    return ort.InferenceSession(str(path), sess_options=opts, providers=["CPUExecutionProvider"])


@dataclass
class WakeEvent:
    phrase: str
    score: float
    vad_prob: float
    latency_ms: float


class NeuralWakeDetector:
    """Silero-VAD-gated openWakeWord `hey_jarvis` streaming detector (80 ms frame stride)."""

    def __init__(
        self,
        *,
        model_dir: pathlib.Path = MODEL_DIR,
        threshold: float = 0.50,
        patience: int = 2,
        vad_threshold: float = 0.30,
        cooldown_sec: float = 2.4,
        borderline_min: float = 0.35,
        verify_fn: Callable[[bytes], bool] | None = None,
    ) -> None:
        paths = ensure_models(model_dir)
        self._vad_sess = _make_session(paths["silero_vad.onnx"])
        self._mel_sess = _make_session(paths["melspectrogram.onnx"])
        self._emb_sess = _make_session(paths["embedding_model.onnx"])
        self._ww_sess = _make_session(paths["hey_jarvis_v0.1.onnx"])

        self._mel_in = self._mel_sess.get_inputs()[0].name
        self._emb_in = self._emb_sess.get_inputs()[0].name
        self._ww_in = self._ww_sess.get_inputs()[0].name

        self.threshold = float(threshold)
        self.patience = max(1, int(patience))
        self.vad_threshold = float(vad_threshold)
        self.cooldown_sec = float(cooldown_sec)
        self.borderline_min = float(borderline_min)
        self.verify_fn = verify_fn

        self.reset()

    def reset(self) -> None:
        self._vad_h = np.zeros((2, 1, 64), dtype=np.float32)
        self._vad_c = np.zeros((2, 1, 64), dtype=np.float32)
        self._vad_sr = np.array(16000, dtype=np.int64)

        self._raw_buf: collections.deque[int] = collections.deque(maxlen=16000 * 3)
        self._mel_buf = np.ones((76, 32), dtype=np.float32)
        self._feat_buf = np.zeros((16, 96), dtype=np.float32)
        self._vad_hist: collections.deque[float] = collections.deque(maxlen=12)

        self._hangover_frames = 0
        self._consec_hits = 0
        self._last_trigger = -1e9
        self._speech_frames_seen = 0
        self._borderline_hits = 0

    def _run_vad(self, pcm_i16: np.ndarray) -> float:
        x = (pcm_i16.astype(np.float32) / 32768.0)[None, :]
        out, hn, cn = self._vad_sess.run(
            None,
            {"input": x, "sr": self._vad_sr, "h": self._vad_h, "c": self._vad_c},
        )
        self._vad_h = hn
        self._vad_c = cn
        return float(out[0, 0])

    def process_frame(
        self,
        pcm_i16: np.ndarray,
        *,
        now_sec: float | None = None,
        suppressed: bool = False,
    ) -> tuple[float, float, WakeEvent | None]:
        """Process one 1280-sample (80 ms) 16 kHz int16 frame.

        Returns `(wake_score, vad_prob, optional_wake_event)`.
        """
        t0 = time.perf_counter()
        t_now = time.monotonic() if now_sec is None else now_sec

        if pcm_i16.dtype != np.int16:
            pcm_i16 = pcm_i16.astype(np.int16)
        if pcm_i16.shape[0] != FRAME_SAMPLES:
            if pcm_i16.shape[0] < FRAME_SAMPLES:
                pcm_i16 = np.pad(pcm_i16, (0, FRAME_SAMPLES - pcm_i16.shape[0]))
            else:
                pcm_i16 = pcm_i16[:FRAME_SAMPLES]

        self._raw_buf.extend(pcm_i16.tolist())

        if suppressed:
            self._consec_hits = 0
            self._borderline_hits = 0
            return 0.0, 0.0, None

        # Quick zero-audio fast-path (e.g. muted mic or silence feed while recording/TTS)
        if not np.any(pcm_i16):
            self._vad_hist.append(0.0)
            self._consec_hits = 0
            self._hangover_frames = max(0, self._hangover_frames - 1)
            return 0.0, 0.0, None

        vad_prob = self._run_vad(pcm_i16)
        self._vad_hist.append(vad_prob)

        if vad_prob >= self.vad_threshold:
            # Keep mel/embedding pipeline active during speech + 1.44s hangover tail
            self._hangover_frames = 18
        elif self._hangover_frames > 0:
            self._hangover_frames -= 1
        else:
            # Silero VAD gate: zero mel/embedding/wake inference when no speech is present!
            self._consec_hits = 0
            self._borderline_hits = 0
            return 0.0, vad_prob, None

        # Need at least 1280 + 480 samples in raw buffer for clean mel overlap
        if len(self._raw_buf) < FRAME_SAMPLES + MEL_CONTEXT:
            return 0.0, vad_prob, None

        tail = np.fromiter(
            list(self._raw_buf)[-(FRAME_SAMPLES + MEL_CONTEXT) :],
            dtype=np.float32,
            count=FRAME_SAMPLES + MEL_CONTEXT,
        )[None, :]
        mel_raw = self._mel_sess.run(None, {self._mel_in: tail})[0]
        spec = np.squeeze(mel_raw)
        if spec.ndim == 1:
            spec = spec[None, :]
        spec = (spec / 10.0) + 2.0

        self._mel_buf = np.vstack((self._mel_buf, spec))
        if self._mel_buf.shape[0] > 970:
            self._mel_buf = self._mel_buf[-970:, :]

        if self._mel_buf.shape[0] < 76:
            return 0.0, vad_prob, None

        win = self._mel_buf[-76:, :].astype(np.float32)[None, :, :, None]
        emb = self._emb_sess.run(None, {self._emb_in: win})[0].reshape(1, 96)
        self._feat_buf = np.vstack((self._feat_buf, emb))
        if self._feat_buf.shape[0] > 120:
            self._feat_buf = self._feat_buf[-120:, :]

        self._speech_frames_seen += 1
        if self._speech_frames_seen < 5 or self._feat_buf.shape[0] < 16:
            return 0.0, vad_prob, None

        ww_in = self._feat_buf[-16:, :].astype(np.float32)[None, :, :]
        score = float(self._ww_sess.run(None, {self._ww_in: ww_in})[0][0, 0])

        # Require actual speech in the last ~0.96s window
        recent_vad_max = max(self._vad_hist) if self._vad_hist else 0.0
        if score >= self.threshold and recent_vad_max >= self.vad_threshold:
            self._consec_hits += 1
        else:
            self._consec_hits = 0

        if self._consec_hits >= self.patience and (t_now - self._last_trigger) >= self.cooldown_sec:
            self._last_trigger = t_now
            self._consec_hits = 0
            self._borderline_hits = 0
            lat_ms = (time.perf_counter() - t0) * 1000.0
            return score, vad_prob, WakeEvent(
                phrase="hey jarvis",
                score=score,
                vad_prob=recent_vad_max,
                latency_ms=lat_ms,
            )

        # Optional Whisper verification on borderline scores
        if (
            self.verify_fn is not None
            and self.borderline_min <= score < self.threshold
            and recent_vad_max >= self.vad_threshold
            and (t_now - self._last_trigger) >= self.cooldown_sec
        ):
            self._borderline_hits += 1
            if self._borderline_hits >= self.patience + 1:
                self._borderline_hits = 0
                clip = np.array(list(self._raw_buf)[-16000 * 2 :], dtype=np.int16).tobytes()
                if self.verify_fn(clip):
                    self._last_trigger = t_now
                    lat_ms = (time.perf_counter() - t0) * 1000.0
                    return score, vad_prob, WakeEvent(
                        phrase="hey jarvis",
                        score=score,
                        vad_prob=recent_vad_max,
                        latency_ms=lat_ms,
                    )
        else:
            self._borderline_hits = 0

        return score, vad_prob, None


def _build_wav(pcm_bytes: bytes) -> bytes:
    buf = io.BytesIO()
    with wave.open(buf, "wb") as wf:
        wf.setnchannels(1)
        wf.setsampwidth(2)
        wf.setframerate(16000)
        wf.writeframes(pcm_bytes)
    return buf.getvalue()


def _groq_verify_jarvis(pcm_bytes: bytes, api_key: str) -> bool:
    if not api_key or len(pcm_bytes) < 6400:
        return False
    try:
        import httpx

        wav = _build_wav(pcm_bytes)
        r = httpx.post(
            "https://api.groq.com/openai/v1/audio/transcriptions",
            headers={"Authorization": f"Bearer {api_key}"},
            data={"model": "whisper-large-v3-turbo"},
            files={"file": ("wake.wav", wav, "audio/wav")},
            timeout=3.0,
        )
        if r.status_code == 200:
            txt = str(r.json().get("text") or "").lower()
            return "jarvis" in txt
    except Exception:
        pass
    return False


def main() -> int:
    ap = argparse.ArgumentParser(description="JARVIS Neural Wake-Word Listener (openWakeWord + Silero VAD)")
    ap.add_argument("--threshold", type=float, default=0.50)
    ap.add_argument("--patience", type=int, default=2)
    ap.add_argument("--vad-threshold", type=float, default=0.30)
    ap.add_argument("--verify-borderline", action="store_true")
    args = ap.parse_args()

    groq_key = os.environ.get("GROQ_API_KEY", "").strip()
    verify_fn = (
        (lambda pcm: _groq_verify_jarvis(pcm, groq_key))
        if (args.verify_borderline and groq_key)
        else None
    )

    try:
        detector = NeuralWakeDetector(
            threshold=args.threshold,
            patience=args.patience,
            vad_threshold=args.vad_threshold,
            verify_fn=verify_fn,
        )
    except Exception as exc:
        sys.stdout.write(f"NO_NEURAL|{exc}\n")
        sys.stdout.flush()
        return 1

    sys.stdout.write("WAKE_READY\n")
    sys.stdout.flush()

    stdin = sys.stdin.buffer
    carry = bytearray()
    while True:
        chunk = stdin.read(FRAME_BYTES)
        if not chunk:
            break
        carry.extend(chunk)
        while len(carry) >= FRAME_BYTES:
            raw = bytes(carry[:FRAME_BYTES])
            del carry[:FRAME_BYTES]
            samples = np.frombuffer(raw, dtype=np.int16)
            _, _, ev = detector.process_frame(samples)
            if ev is not None:
                sys.stdout.write(f"WAKE|{ev.phrase}|{ev.score:.3f}|{ev.latency_ms:.1f}\n")
                sys.stdout.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

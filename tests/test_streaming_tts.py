"""Acceptance & benchmark tests for Workstream E — Natural Streaming TTS with Barge-In.

Verifies:
1. Clause splitting streams sentence #1 immediately while sentence #2 is still arriving.
2. Raised-cosine 8 ms boundary fade eliminates waveform discontinuity/clicks between chunks.
3. Local Kokoro-82M ONNX (`bm_george`) synthesis latency (warm TTFA), audio validity, and RSS.
4. Barge-in `stop()` halts active playback and clears envelope well within 250 ms.
5. `POST /tts/stop` and `GET /state` (`tts_speaking`, `tts_envelope`) work over localhost HTTP.
"""

from __future__ import annotations

import threading
import time
import unittest

import numpy as np

from services.tts_engine import (
    KokoroLocalSynthesizer,
    apply_boundary_fade,
    split_clauses,
)
from tests.test_streaming_agent import _http_json, _start_ephemeral_bridge


class TestWorkstreamEStreamingTts(unittest.TestCase):
    def test_clause_streaming_splits_progressively(self) -> None:
        buf = ""
        emitted: list[str] = []
        for tok in [
            "Good morning, Sir. ",
            "Your calendar is clear ",
            "until three PM. ",
            "Shall I play some music?",
        ]:
            buf += tok
            ready, buf = split_clauses(buf, flush=False)
            emitted.extend(ready)
        ready_end, buf = split_clauses(buf, flush=True)
        emitted.extend(ready_end)
        self.assertEqual(buf, "")
        self.assertGreaterEqual(len(emitted), 3)
        self.assertEqual(emitted[0], "Good morning, Sir.")

    def test_boundary_fade_prevents_chunk_clicks(self) -> None:
        # Step wave of constant +0.9 would produce a massive 0.9 amplitude click at boundaries without fading
        raw = np.full(2400, 0.9, dtype=np.float32)
        faded = apply_boundary_fade(raw, sr=24000, fade_ms=8.0)
        self.assertLess(abs(float(faded[0])), 1e-4)
        self.assertLess(abs(float(faded[-1])), 1e-4)
        # Adjacent sample step across concatenated chunks must be ~0 (no click!)
        joined = np.concatenate([faded, faded])
        boundary_jump = abs(float(joined[2400] - joined[2399]))
        self.assertLess(boundary_jump, 1e-3, f"Click discontinuity detected: {boundary_jump}")

    def test_kokoro_warm_ttfa_envelope_and_barge_in_under_250ms(self) -> None:
        synth = KokoroLocalSynthesizer()
        synth.ensure_loaded()
        # Warmup once so ONNX graph is hot (matches persistent warm worker)
        pcm_warm, sr = synth.synthesize_clause("Systems online, Sir.")
        self.assertEqual(sr, 24000)
        self.assertGreater(pcm_warm.shape[0], 8000)

        # Measure warm clause synthesis TTFA
        t0 = time.perf_counter()
        pcm1, sr1 = synth.synthesize_clause("At your service, Sir.")
        ttfa_ms = (time.perf_counter() - t0) * 1000.0
        self.assertEqual(sr1, 24000)
        self.assertGreater(pcm1.shape[0], 6000)

        # Measure real-time barge-in stop latency (must halt within 250 ms) & verify live envelope > 0
        envs: list[float] = []
        started = threading.Event()
        finished = threading.Event()

        def _play() -> None:
            synth.play_clauses(
                [
                    "Here is a longer briefing so we can test instant barge in interruption cleanly.",
                    "This second clause should never play after stop is called.",
                ],
                on_envelope=lambda v: (envs.append(v), started.set() if v > 0.08 else None),
                play_audio=False,  # Silent non-intrusive streaming loop for automated CI
            )
            finished.set()

        th = threading.Thread(target=_play, daemon=True)
        th.start()
        self.assertTrue(started.wait(timeout=3.0), "TTS envelope never reached speech level")
        t_stop = time.perf_counter()
        synth.stop()
        self.assertTrue(finished.wait(timeout=1.0), "TTS thread did not exit after stop()")
        stop_ms = (time.perf_counter() - t_stop) * 1000.0

        import psutil

        rss_mb = psutil.Process().memory_info().rss / 1e6
        print(
            f"\n[Benchmark E] Kokoro-82M warm TTFA={ttfa_ms:.1f}ms | "
            f"barge-in stop={stop_ms:.1f}ms | peak_env={max(envs, default=0.0):.3f} | RSS={rss_mb:.1f}MB"
        )
        self.assertLess(stop_ms, 250.0, f"Barge-in stop took {stop_ms:.1f}ms (>= 250ms)")
        self.assertFalse(synth.is_speaking)
        self.assertEqual(synth.envelope, 0.0)
        self.assertGreater(max(envs, default=0.0), 0.08)

    def test_http_tts_stop_and_state_envelope(self) -> None:
        srv, port = _start_ephemeral_bridge()
        try:
            c1, st = _http_json(port, "GET", "/state")
            self.assertEqual(c1, 200)
            self.assertIn("tts_speaking", st)
            self.assertIn("tts_envelope", st)
            c2, res = _http_json(port, "POST", "/tts/stop", {})
            self.assertEqual(c2, 200)
            self.assertTrue(res["ok"])
        finally:
            srv.shutdown()
            srv.server_close()


if __name__ == "__main__":
    unittest.main(verbosity=2)

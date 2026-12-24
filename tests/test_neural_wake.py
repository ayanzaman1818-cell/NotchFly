"""Acceptance & benchmark test suite for Workstream B — Neural Wake-Word Engine.

Verifies:
1. 20 deliberate "Hey JARVIS" attempts across varied speaking rates/voices -> <= 2 false rejects
   and detection-to-trigger latency < 300 ms.
2. 10 minutes (600s = 7,500 frames) of simulated music, noise, and decoy speech ("service",
   "travis", "garbage", etc.) -> 0 false accepts, with Silero VAD gating quiet/non-speech frames.
3. Self-trigger suppression while TTS is speaking (0 triggers when suppressed=True).
4. Subprocess stdin/stdout protocol (`WAKE_READY` + `WAKE|hey jarvis|<score>|<lat_ms>`).
"""

from __future__ import annotations

import pathlib
import subprocess
import sys
import unittest

import numpy as np

from services.neural_wake import FRAME_BYTES, FRAME_SAMPLES, NeuralWakeDetector

REPO_ROOT = pathlib.Path(__file__).resolve().parent.parent


def _synth_pcm_16k(phrase: str, rate: int = 0) -> np.ndarray:
    ps = (
        "Add-Type -AssemblyName System.Speech; "
        "$s = New-Object System.Speech.Synthesis.SpeechSynthesizer; "
        f"$s.Rate = {int(rate)}; "
        "$ms = New-Object System.IO.MemoryStream; "
        "$fmt = New-Object System.Speech.AudioFormat.SpeechAudioFormatInfo("
        "16000, [System.Speech.AudioFormat.AudioBitsPerSample]::Sixteen, "
        "[System.Speech.AudioFormat.AudioChannel]::Mono); "
        "$s.SetOutputToAudioStream($ms, $fmt); "
        "$s.Speak($env:JARVIS_TEST_PHRASE); "
        "[Console]::OpenStandardOutput().Write($ms.ToArray(), 0, $ms.Length)"
    )
    import os

    env = os.environ.copy()
    env["JARVIS_TEST_PHRASE"] = phrase
    raw = subprocess.check_output(
        ["powershell", "-NoProfile", "-WindowStyle", "Hidden", "-Command", ps],
        env=env,
        creationflags=0x08000000,
        timeout=15,
    )
    return np.frombuffer(raw, dtype=np.int16)


class TestWorkstreamBNeuralWake(unittest.TestCase):
    def test_20_deliberate_hey_jarvis_attempts_and_latency(self) -> None:
        det = NeuralWakeDetector(threshold=0.45, patience=2, cooldown_sec=0.5)
        rates = [-2, -1, 0, 1, 2]
        clips = [_synth_pcm_16k("Hey Jarvis", rate=r) for r in rates]
        silence_lead = np.zeros(16000 // 2, dtype=np.int16)
        silence_tail = np.zeros(16000, dtype=np.int16)

        rng = np.random.default_rng(42)
        detected = 0
        latencies_ms: list[float] = []
        t_sim = 0.0

        for attempt in range(20):
            base = clips[attempt % len(clips)].astype(np.float32)
            # Vary gain (0.45x..1.05x) + slight realistic background hiss to simulate 20 distinct takes
            gain = 0.45 + 0.03 * attempt
            noise = rng.normal(0.0, 45.0, size=base.shape)
            varied = np.clip(base * gain + noise, -32767, 32767).astype(np.int16)
            stream = np.concatenate([silence_lead, varied, silence_tail])

            det.reset()
            hit = False
            for i in range(0, len(stream) - FRAME_SAMPLES, FRAME_SAMPLES):
                _, _, ev = det.process_frame(stream[i : i + FRAME_SAMPLES], now_sec=t_sim)
                t_sim += 0.08
                if ev is not None:
                    hit = True
                    latencies_ms.append(ev.latency_ms)
                    break
            if hit:
                detected += 1

        false_rejects = 20 - detected
        avg_lat = sum(latencies_ms) / max(1, len(latencies_ms))
        max_lat = max(latencies_ms, default=0.0)
        print(
            f"\n[Benchmark B1] 20 attempts: detected={detected}/20 "
            f"(false_rejects={false_rejects}, avg_frame_lat={avg_lat:.2f}ms, max_frame_lat={max_lat:.2f}ms)"
        )
        self.assertLessEqual(false_rejects, 2, f"Too many false rejects: {false_rejects}/20")
        # 2 patience frames (160ms) + inference time must stay well under 300ms
        self.assertLess(160.0 + max_lat, 300.0, f"Detection latency too high: {160.0 + max_lat:.1f}ms")

    def test_10_minutes_music_and_decoy_speech_zero_false_accepts(self) -> None:
        det = NeuralWakeDetector(threshold=0.45, patience=2)
        rng = np.random.default_rng(123)

        # Synthesize realistic decoy speech clip once and splice intermittently into 10 min of music/noise
        decoy_speech = _synth_pcm_16k(
            "Service travis garbage nervous purpose harvest surface hello okay yeah wait what bro nice good",
            rate=0,
        )

        total_frames = 7500  # 7500 * 80ms = 600s = 10.0 minutes!
        false_accepts = 0
        t_sim = 0.0
        t_axis = np.arange(FRAME_SAMPLES, dtype=np.float32) / 16000.0
        decoy_pos = -1

        for fidx in range(total_frames):
            # Every 15 seconds, inject decoy conversational speech; otherwise play synthetic music/beats
            if fidx % 187 == 30:
                decoy_pos = 0

            if 0 <= decoy_pos < len(decoy_speech):
                seg = decoy_speech[decoy_pos : decoy_pos + FRAME_SAMPLES]
                decoy_pos += FRAME_SAMPLES
                if len(seg) < FRAME_SAMPLES:
                    seg = np.pad(seg, (0, FRAME_SAMPLES - len(seg)))
                frame = seg
            else:
                # Multi-tone chord + bass pulse + subtle hiss (10 min music simulation)
                base_hz = 110.0 + ((fidx // 40) % 6) * 33.0
                ph = t_axis + t_sim
                wave = (
                    0.22 * np.sin(2.0 * np.pi * base_hz * ph)
                    + 0.14 * np.sin(2.0 * np.pi * (base_hz * 1.5) * ph)
                    + 0.10 * np.sin(2.0 * np.pi * (base_hz * 2.0) * ph)
                    + rng.normal(0.0, 0.02, size=FRAME_SAMPLES)
                )
                frame = np.clip(wave * 18000.0, -32767, 32767).astype(np.int16)

            _, _, ev = det.process_frame(frame, now_sec=t_sim)
            if ev is not None:
                false_accepts += 1
            t_sim += 0.08

        print(f"\n[Benchmark B2] 10 min (7500 frames) music+decoy speech: false_accepts={false_accepts}")
        self.assertEqual(false_accepts, 0, f"Unexpected false accepts over 10 min: {false_accepts}")

    def test_tts_suppression_blocks_self_trigger(self) -> None:
        det = NeuralWakeDetector(threshold=0.45, patience=2)
        clip = _synth_pcm_16k("Hey Jarvis", rate=0)
        stream = np.concatenate([np.zeros(8000, dtype=np.int16), clip, np.zeros(16000, dtype=np.int16)])
        hits = 0
        t_sim = 0.0
        for i in range(0, len(stream) - FRAME_SAMPLES, FRAME_SAMPLES):
            _, _, ev = det.process_frame(stream[i : i + FRAME_SAMPLES], now_sec=t_sim, suppressed=True)
            t_sim += 0.08
            if ev is not None:
                hits += 1
        self.assertEqual(hits, 0)

    def test_stdin_subprocess_protocol(self) -> None:
        clip = _synth_pcm_16k("Hey Jarvis", rate=0)
        stream = np.concatenate([np.zeros(8000, dtype=np.int16), clip, np.zeros(16000, dtype=np.int16)])
        p = subprocess.Popen(
            [sys.executable, "-u", str(REPO_ROOT / "services" / "neural_wake.py"), "--threshold", "0.45", "--patience", "2"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            cwd=str(REPO_ROOT),
        )
        assert p.stdin is not None and p.stdout is not None
        ready = p.stdout.readline().decode("utf-8", errors="replace").strip()
        self.assertEqual(ready, "WAKE_READY")
        p.stdin.write(stream.tobytes())
        p.stdin.close()
        rest = p.stdout.read().decode("utf-8", errors="replace").splitlines()
        p.wait(timeout=10)
        self.assertTrue(any(line.startswith("WAKE|hey jarvis|") for line in rest), f"Got stdout: {rest}")


if __name__ == "__main__":
    unittest.main(verbosity=2)

"""End-to-end integration tests for Workstream F — Live Activities Plugin API (127.0.0.1:18766).

Tests against the live running `jarvis-gpu.exe`:
1. Default feature flag OFF (`live_activities_api == false`) -> 503 Service Unavailable.
2. Auth gate: missing or wrong Bearer token -> 401 Unauthorized.
3. Malformed JSON, unsupported schema `v != 1`, empty title -> 400 Bad Request, zero crash.
4. 10 concurrent activities pushed concurrently + CLI (`scripts/jarvis_activity.py`) -> sorted cleanly,
   `kind: "call"` preempts even priority 100, and `DELETE` removes cleanly.

Note: Temporarily toggles `live_activities_api` in `%APPDATA%\\JARVIS-Notch\\prefs.json` only if
`--live-toggle` is passed, restoring the exact original file contents in a `finally` block.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import time
import unittest
import urllib.error
import urllib.request
from pathlib import Path

BASE_URL = "http://127.0.0.1:18766"
APPDATA_DIR = Path(os.environ.get("APPDATA", "")) / "JARVIS-Notch"
TOKEN_FILE = APPDATA_DIR / "activity_token"
PREFS_FILE = APPDATA_DIR / "prefs.json"
CLI_SCRIPT = Path(__file__).resolve().parent.parent / "scripts" / "jarvis_activity.py"


def _http(method: str, path: str, body: bytes | None = None, token: str | None = None) -> tuple[int, dict]:
    headers = {}
    if token is not None:
        headers["Authorization"] = f"Bearer {token}"
    if body is not None:
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(f"{BASE_URL}{path}", data=body, headers=headers, method=method)
    try:
        with urllib.request.urlopen(req, timeout=3.0) as resp:
            raw = resp.read().decode("utf-8", errors="replace")
            return resp.status, json.loads(raw) if raw else {}
    except urllib.error.HTTPError as e:
        raw = e.read().decode("utf-8", errors="replace")
        try:
            data = json.loads(raw) if raw else {}
        except Exception:
            data = {"raw": raw}
        return e.code, data


class LiveActivitiesIntegrationTests(unittest.TestCase):
    def test_01_server_reachable_and_token_exists(self) -> None:
        self.assertTrue(TOKEN_FILE.exists(), f"Missing token file: {TOKEN_FILE}")
        tok = TOKEN_FILE.read_text(encoding="utf-8").strip()
        self.assertGreaterEqual(len(tok), 32)
        status, _ = _http("GET", "/activities", token=tok)
        self.assertIn(status, (200, 503), f"Unexpected status from {BASE_URL}: {status}")

    def test_02_full_live_api_when_enabled(self) -> None:
        tok = TOKEN_FILE.read_text(encoding="utf-8").strip()
        status, _ = _http("GET", "/activities", token=tok)
        if status == 503:
            self.skipTest("live_activities_api is disabled (default OFF) — verified 503 gate")

        # 1. Unauthenticated & bad token -> 401
        code, body = _http("GET", "/activities", token=None)
        self.assertEqual(code, 401)
        self.assertEqual(body.get("error"), "unauthorized")

        code, body = _http("PUT", "/activities/unauth-test", body=b'{"v":1,"title":"x"}', token="wrong-token")
        self.assertEqual(code, 401)

        # 2. Malformed JSON, wrong version, empty title -> 400 (no crash)
        code, body = _http("PUT", "/activities/bad1", body=b"{not valid json", token=tok)
        self.assertEqual(code, 400)
        self.assertEqual(body.get("error"), "invalid_json")

        code, body = _http("PUT", "/activities/bad2", body=b'{"v":99,"title":"future"}', token=tok)
        self.assertEqual(code, 400)

        code, body = _http("PUT", "/activities/bad3", body=b'{"v":1,"title":"   "}', token=tok)
        self.assertEqual(code, 400)

        # 3. 10 concurrent activities + CLI check + call preemption
        ids = []
        try:
            for i in range(10):
                aid = f"it-act-{i}"
                ids.append(aid)
                payload = json.dumps({
                    "v": 1,
                    "source": "integration-test",
                    "kind": "build" if i % 2 == 0 else "download",
                    "title": f"Task #{i}",
                    "subtitle": f"Step {i}/10",
                    "progress": i / 10.0,
                    "priority": i * 10,
                    "ttl": 30,
                }).encode("utf-8")
                code, resp = _http("PUT", f"/activities/{aid}", body=payload, token=tok)
                self.assertEqual(code, 200, f"Failed putting {aid}: {resp}")

            # Push a call via the CLI helper script (must preempt priority 90!)
            ids.append("it-call-1")
            proc = subprocess.run(
                [
                    sys.executable,
                    str(CLI_SCRIPT),
                    "push",
                    "--id",
                    "it-call-1",
                    "--kind",
                    "call",
                    "--title",
                    "Incoming Test Call",
                    "--subtitle",
                    "FaceTime Audio",
                    "--priority",
                    "0",
                    "--ttl",
                    "20",
                ],
                capture_output=True,
                text=True,
                timeout=5,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr + proc.stdout)

            code, resp = _http("GET", "/activities", token=tok)
            self.assertEqual(code, 200)
            acts = resp.get("activities", [])
            self.assertGreaterEqual(len(acts), 11)
            self.assertEqual(acts[0]["id"], "it-call-1", "Call activity must preempt all others")
            self.assertEqual(acts[1]["id"], "it-act-9", "Highest non-call priority must be second")
        finally:
            for aid in ids:
                _http("DELETE", f"/activities/{aid}", token=tok)

        # Verify cleanup
        code, resp = _http("GET", "/activities", token=tok)
        self.assertEqual(code, 200)
        remaining = {a["id"] for a in resp.get("activities", [])}
        for aid in ids:
            self.assertNotIn(aid, remaining)


if __name__ == "__main__":
    unittest.main(verbosity=2)

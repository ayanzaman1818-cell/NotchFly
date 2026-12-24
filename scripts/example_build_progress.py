#!/usr/bin/env python3
"""Example 1: Stream live `cargo build` (or any command) progress into J.A.R.V.I.S. Notch."""

from __future__ import annotations

import subprocess
import sys
import time

from jarvis_activity import api_request


def run_with_notch_progress(cmd: list[str], activity_id: str = "cargo-build") -> int:
    title = " ".join(cmd[:3])
    api_request(
        "PUT",
        f"/activities/{activity_id}",
        body={"v": 1, "source": "cargo", "kind": "build", "title": title, "progress": 0.05, "ttl": 600},
    )
    proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    compiled = 0
    assert proc.stdout is not None
    for line in proc.stdout:
        sys.stdout.write(line)
        if "Compiling " in line:
            compiled += 1
            prog = min(0.92, 0.08 + compiled * 0.06)
            api_request(
                "PUT",
                f"/activities/{activity_id}",
                body={
                    "v": 1,
                    "source": "cargo",
                    "kind": "build",
                    "title": title,
                    "subtitle": f"{compiled} crates",
                    "progress": prog,
                    "ttl": 600,
                },
            )
    rc = proc.wait()
    api_request(
        "PUT",
        f"/activities/{activity_id}",
        body={
            "v": 1,
            "source": "cargo",
            "kind": "build",
            "title": f"{title} ({'OK' if rc == 0 else 'Failed'})",
            "progress": 1.0,
            "accent": "#30D158" if rc == 0 else "#FF453A",
            "ttl": 6,
        },
    )
    time.sleep(0.1)
    return rc


if __name__ == "__main__":
    args = sys.argv[1:] or ["cargo", "check", "--manifest-path", "native/Cargo.toml"]
    raise SystemExit(run_with_notch_progress(args))

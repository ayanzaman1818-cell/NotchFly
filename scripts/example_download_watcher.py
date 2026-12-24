#!/usr/bin/env python3
"""Example 2: Watch `%USERPROFILE%\\Downloads` for active browser downloads and show Live Activities."""

from __future__ import annotations

import os
import pathlib
import time

from jarvis_activity import api_request

ACTIVE_EXTS = (".crdownload", ".part", ".tmp", ".download")


def watch_downloads(interval_sec: float = 1.5) -> None:
    dl_dir = pathlib.Path(os.environ.get("USERPROFILE", ".")) / "Downloads"
    tracked: dict[str, int] = {}
    print(f"Watching {dl_dir} for active downloads (Ctrl+C to stop)...")
    while True:
        current: dict[str, pathlib.Path] = {}
        if dl_dir.is_dir():
            for p in dl_dir.iterdir():
                if p.is_file() and p.suffix.lower() in ACTIVE_EXTS:
                    aid = "dl-" + "".join(c if c.isalnum() else "_" for c in p.stem)[:32]
                    current[aid] = p

        for aid, p in current.items():
            try:
                sz = p.stat().st_size
            except OSError:
                continue
            mb = sz / (1024 * 1024)
            tracked[aid] = sz
            api_request(
                "PUT",
                f"/activities/{aid}",
                body={
                    "v": 1,
                    "source": "downloads",
                    "kind": "download",
                    "title": p.stem[:42],
                    "subtitle": f"{mb:.1f} MB",
                    "accent": "#0A84FF",
                    "ttl": 30,
                },
            )

        for finished in list(tracked.keys()):
            if finished not in current:
                tracked.pop(finished, None)
                api_request("DELETE", f"/activities/{finished}")

        time.sleep(interval_sec)


if __name__ == "__main__":
    try:
        watch_downloads()
    except KeyboardInterrupt:
        pass

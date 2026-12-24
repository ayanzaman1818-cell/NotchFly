"""Automatic Google Colab -> Hugging Face GGUF -> Windows Sleep watcher.

Runs silently in the background (via pythonw.exe at Windows startup):
  1. Checks open window titles every 15 seconds for Google Colab (e.g. "Colab", ".ipynb").
  2. The moment you open Colab, the watcher ARMS itself for up to 6 hours
     (so switching browser tabs or minimizing Chrome while training still works!).
  3. While armed, it polls Hugging Face every 30 seconds for any new or updated
     `.gguf` model under `AyanZaman19`.
  4. The moment a new `.gguf` upload lands:
     - Updates `.cache/hf_last_seen.json` first (so waking never double-sleeps)
     - Disarms itself
     - Waits 60 seconds for trailing repo files to finish
     - Puts Windows into Sleep mode!
"""

from __future__ import annotations

import ctypes
import json
import logging
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

HF_AUTHOR = "AyanZaman19"
ARM_DURATION_SECONDS = 6 * 3600  # stay armed 6h after seeing Colab (handles tab switches)
SLEEP_BUFFER_SECONDS = 60        # wait after .gguf appears for README/metadata upload
MIN_IDLE_SECONDS = 120           # only sleep if mouse/keyboard idle >= 2 minutes

ROOT = Path(__file__).resolve().parent.parent
CACHE_DIR = ROOT / ".cache"
STATE_PATH = CACHE_DIR / "hf_last_seen.json"
LOG_PATH = CACHE_DIR / "colab_sleep_watcher.log"

CACHE_DIR.mkdir(parents=True, exist_ok=True)
logging.basicConfig(
    filename=str(LOG_PATH),
    level=logging.INFO,
    format="%(asctime)s %(levelname)s %(message)s",
)
log = logging.getLogger("colab_watcher")


def _get_open_window_titles() -> list[str]:
    """Return titles of all visible top-level Windows."""
    titles: list[str] = []
    user32 = ctypes.windll.user32
    EnumWindowsProc = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)

    def _cb(hwnd: int, _lparam: int) -> bool:
        if user32.IsWindowVisible(hwnd):
            length = user32.GetWindowTextLengthW(hwnd)
            if length > 0:
                buf = ctypes.create_unicode_buffer(length + 1)
                user32.GetWindowTextW(hwnd, buf, length + 1)
                titles.append(buf.value)
        return True

    user32.EnumWindows(EnumWindowsProc(_cb), 0)
    return titles


def is_colab_open() -> bool:
    for title in _get_open_window_titles():
        low = title.lower()
        if "colab" in low or ".ipynb" in low:
            return True
    return False


def _hf_json(url: str) -> object:
    req = urllib.request.Request(url, headers={"User-Agent": "JARVIS-Colab-Watcher/1.0"})
    with urllib.request.urlopen(req, timeout=15) as resp:
        return json.loads(resp.read().decode("utf-8"))


def load_state() -> dict[str, str]:
    if STATE_PATH.exists():
        try:
            data = json.loads(STATE_PATH.read_text(encoding="utf-8"))
            if isinstance(data, dict):
                return {str(k): str(v) for k, v in data.items()}
        except Exception:
            pass
    return {}


def save_state(state: dict[str, str]) -> None:
    STATE_PATH.write_text(json.dumps(state, indent=2), encoding="utf-8")


def seed_state_if_missing() -> dict[str, str]:
    state = load_state()
    if state:
        return state
    try:
        repos = _hf_json(
            f"https://huggingface.co/api/models?author={HF_AUTHOR}&sort=lastModified&direction=-1&limit=20"
        )
        if isinstance(repos, list):
            for r in repos:
                if isinstance(r, dict) and r.get("id") and r.get("lastModified"):
                    state[str(r["id"])] = str(r["lastModified"])
            save_state(state)
            log.info("Seeded %d existing HF repos.", len(state))
    except Exception as exc:
        log.warning("Could not seed HF state: %s", exc)
    return state


def check_for_new_gguf(state: dict[str, str]) -> str | None:
    repos = _hf_json(
        f"https://huggingface.co/api/models?author={HF_AUTHOR}&sort=lastModified&direction=-1&limit=10"
    )
    if not isinstance(repos, list):
        return None
    for r in repos:
        if not isinstance(r, dict):
            continue
        rid = str(r.get("id") or "")
        lm = str(r.get("lastModified") or "")
        if not rid or not lm:
            continue
        if state.get(rid) == lm:
            continue
        detail = _hf_json(f"https://huggingface.co/api/models/{rid}")
        siblings = detail.get("siblings") if isinstance(detail, dict) else []
        has_gguf = any(
            isinstance(s, dict) and str(s.get("rfilename") or "").lower().endswith(".gguf")
            for s in (siblings or [])
        )
        if has_gguf:
            state[rid] = lm
            save_state(state)
            return rid
    return None


def get_idle_seconds() -> float:
    """Return seconds since the last mouse or keyboard input on Windows."""
    class LASTINPUTINFO(ctypes.Structure):
        _fields_ = [("cbSize", ctypes.c_uint), ("dwTime", ctypes.c_uint)]

    lii = LASTINPUTINFO()
    lii.cbSize = ctypes.sizeof(LASTINPUTINFO)
    if ctypes.windll.user32.GetLastInputInfo(ctypes.byref(lii)):
        tick = ctypes.windll.kernel32.GetTickCount()
        elapsed_ms = (tick - lii.dwTime) & 0xFFFFFFFF
        return elapsed_ms / 1000.0
    return 0.0


def sleep_windows() -> None:
    log.info("Putting Windows to Sleep...")
    subprocess.run(
        [
            "powershell",
            "-NoProfile",
            "-WindowStyle",
            "Hidden",
            "-Command",
            "Add-Type -AssemblyName System.Windows.Forms; "
            "[System.Windows.Forms.Application]::SetSuspendState('Suspend', $false, $false)",
        ],
        check=False,
    )


def main() -> None:
    # Single-instance mutex so startup never spawns duplicates
    mutex = ctypes.windll.kernel32.CreateMutexW(None, False, "Global\\JARVIS_ColabSleepWatcher_v1")
    if ctypes.windll.kernel32.GetLastError() == 183:  # ERROR_ALREADY_EXISTS
        return

    log.info("Colab Sleep Watcher started (author=%s).", HF_AUTHOR)
    state = seed_state_if_missing()
    armed_until = time.time() + ARM_DURATION_SECONDS if "--arm-now" in sys.argv else 0.0
    if armed_until > 0:
        log.info("Pre-armed via --arm-now for active Colab training session.")

    while True:
        try:
            now = time.time()
            if is_colab_open():
                if armed_until <= now:
                    log.info("Google Colab detected! Watcher ARMED for 6 hours.")
                armed_until = now + ARM_DURATION_SECONDS

            if now < armed_until:
                new_repo = check_for_new_gguf(state)
                if new_repo:
                    log.info("New GGUF detected (%s)! Waiting %ds before sleep check...", new_repo, SLEEP_BUFFER_SECONDS)
                    armed_until = 0.0
                    time.sleep(SLEEP_BUFFER_SECONDS)
                    idle_s = get_idle_seconds()
                    if idle_s >= MIN_IDLE_SECONDS:
                        log.info("PC idle for %.0fs (>= %ds) — sleeping Windows.", idle_s, MIN_IDLE_SECONDS)
                        sleep_windows()
                        # Pause briefly after wake so Colab tab doesn't instantly re-arm on the same repo
                        time.sleep(60)
                    else:
                        log.info("User is active (idle %.0fs < %ds) — skipping sleep!", idle_s, MIN_IDLE_SECONDS)
                else:
                    time.sleep(30)
            else:
                time.sleep(15)
        except Exception as exc:
            log.warning("Watcher loop error: %s", exc)
            time.sleep(30)


if __name__ == "__main__":
    main()

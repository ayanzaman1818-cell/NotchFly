"""Universal BYOK (Bring Your Own Key) LLM provider resolver for NotchFly.

Reads the active provider configuration from `%APPDATA%/NotchFly/prefs.json`
(with automatic fallback to legacy `%APPDATA%/JARVIS-Notch/prefs.json` and `.env`)
so users can switch between Local (LM Studio / Ollama / llama.cpp), OpenAI,
Anthropic (Claude), Google Gemini, Groq, OpenRouter, or any Custom OpenAI-compatible
endpoint directly from NotchFly Settings without restarting.
"""

from __future__ import annotations

import json
import os
from dataclasses import dataclass
from pathlib import Path
from typing import Any

PROVIDER_DEFAULTS: dict[str, tuple[str, str]] = {
    "Local": ("http://127.0.0.1:1234/v1", "local-model"),
    "OpenAI": ("https://api.openai.com/v1", "gpt-4o-mini"),
    "Anthropic": ("https://api.anthropic.com/v1", "claude-sonnet-4-5"),
    "Gemini": ("https://generativelanguage.googleapis.com/v1beta/openai", "gemini-2.5-flash"),
    "Groq": ("https://api.groq.com/openai/v1", "llama-3.3-70b-versatile"),
    "OpenRouter": ("https://openrouter.ai/api/v1", "openai/gpt-4o-mini"),
    "Custom": ("", ""),
}


@dataclass(frozen=True)
class ActiveProviderConfig:
    provider: str
    base_url: str
    model: str
    api_key: str

    @property
    def is_cloud(self) -> bool:
        return self.provider != "Local" and bool(self.api_key.strip())

    @property
    def is_anthropic(self) -> bool:
        return self.provider == "Anthropic"


_CACHE_MTIME: float = -1.0
_CACHE_CFG: ActiveProviderConfig | None = None


def prefs_file_path() -> Path:
    appdata = os.environ.get("APPDATA")
    if appdata:
        primary = Path(appdata) / "NotchFly" / "prefs.json"
        if primary.is_file():
            return primary
        legacy = Path(appdata) / "JARVIS-Notch" / "prefs.json"
        if legacy.is_file():
            return legacy
        return primary
    return Path.home() / ".notchfly_prefs.json"


def load_active_provider() -> ActiveProviderConfig:
    """Return the currently configured BYOK provider (cached by file mtime)."""
    global _CACHE_MTIME, _CACHE_CFG
    path = prefs_file_path()
    try:
        mtime = path.stat().st_mtime if path.is_file() else 0.0
    except OSError:
        mtime = 0.0

    if _CACHE_CFG is not None and mtime == _CACHE_MTIME:
        return _CACHE_CFG

    raw_gen: dict[str, Any] = {}
    if path.is_file():
        try:
            data = json.loads(path.read_text(encoding="utf-8"))
            if isinstance(data, dict) and isinstance(data.get("general"), dict):
                raw_gen = data["general"]
        except Exception:
            raw_gen = {}

    provider = str(raw_gen.get("ai_provider") or "Local").strip()
    if provider not in PROVIDER_DEFAULTS:
        provider = "Local"

    def_url, def_model = PROVIDER_DEFAULTS[provider]
    base_url = str(raw_gen.get("ai_base_url") or "").strip() or def_url
    model = str(raw_gen.get("ai_model") or "").strip() or def_model
    api_key = str(raw_gen.get("ai_api_key") or "").strip()

    # Backwards-compatible fallbacks for existing keys / env vars
    if not api_key:
        if provider == "Gemini":
            api_key = str(raw_gen.get("gemini_key") or os.environ.get("GEMINI_API_KEY") or "").strip()
        elif provider == "Groq":
            api_key = str(raw_gen.get("groq_key") or os.environ.get("GROQ_API_KEY") or "").strip()
        elif provider == "OpenAI":
            api_key = str(os.environ.get("OPENAI_API_KEY") or "").strip()
        elif provider == "Anthropic":
            api_key = str(os.environ.get("ANTHROPIC_API_KEY") or "").strip()
        elif provider == "OpenRouter":
            api_key = str(os.environ.get("OPENROUTER_API_KEY") or "").strip()
        elif provider == "Local":
            api_key = "lm-studio"

    cfg = ActiveProviderConfig(
        provider=provider,
        base_url=base_url.rstrip("/"),
        model=model,
        api_key=api_key,
    )
    _CACHE_MTIME = mtime
    _CACHE_CFG = cfg
    return cfg

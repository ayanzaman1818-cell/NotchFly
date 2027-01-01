"""Unit tests for brain.providers (universal BYOK LLM provider resolver)."""

from __future__ import annotations

import json
import os
import sys
from pathlib import Path

import pytest

# Ensure repository root is importable when pytest runs directly.
ROOT = Path(__file__).resolve().parent.parent
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

from brain import providers  # noqa: E402


@pytest.fixture(autouse=True)
def reset_provider_env_and_cache(monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> None:
    """Isolate APPDATA, home fallback, API-key env vars, and module mtime cache."""
    monkeypatch.setenv("APPDATA", str(tmp_path / "appdata"))
    monkeypatch.setattr(Path, "home", lambda: tmp_path / "home")
    for var in (
        "GEMINI_API_KEY",
        "GROQ_API_KEY",
        "OPENAI_API_KEY",
        "ANTHROPIC_API_KEY",
        "OPENROUTER_API_KEY",
    ):
        monkeypatch.delenv(var, raising=False)
    providers._CACHE_MTIME = -1.0
    providers._CACHE_CFG = None


def _write_prefs(path: Path, payload: object, mtime: float | None = None) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(payload), encoding="utf-8")
    if mtime is not None:
        os.utime(path, (mtime, mtime))
    return path


def test_default_provider_when_no_prefs_file() -> None:
    cfg = providers.load_active_provider()
    assert cfg.provider == "Local"
    assert cfg.base_url == "http://127.0.0.1:1234/v1"
    assert cfg.model == "local-model"
    assert cfg.api_key == "lm-studio"
    assert cfg.is_cloud is False
    assert cfg.is_anthropic is False


@pytest.mark.parametrize("provider_name,expected", list(providers.PROVIDER_DEFAULTS.items()))
def test_provider_defaults_all_supported(
    tmp_path: Path, provider_name: str, expected: tuple[str, str]
) -> None:
    prefs = tmp_path / "appdata" / "NotchFly" / "prefs.json"
    _write_prefs(prefs, {"general": {"ai_provider": provider_name}})

    cfg = providers.load_active_provider()
    def_url, def_model = expected
    assert cfg.provider == provider_name
    assert cfg.base_url == def_url.rstrip("/")
    assert cfg.model == def_model
    if provider_name == "Local":
        assert cfg.api_key == "lm-studio"
        assert cfg.is_cloud is False
    else:
        assert cfg.api_key == ""
        assert cfg.is_cloud is False
    assert cfg.is_anthropic is (provider_name == "Anthropic")


def test_unknown_and_blank_provider_fallback_to_local(tmp_path: Path) -> None:
    prefs = tmp_path / "appdata" / "NotchFly" / "prefs.json"
    _write_prefs(prefs, {"general": {"ai_provider": "NonExistentLLM"}}, mtime=100.0)
    cfg = providers.load_active_provider()
    assert cfg.provider == "Local"
    assert cfg.api_key == "lm-studio"
    assert cfg.is_cloud is False

    _write_prefs(prefs, {"general": {"ai_provider": "   "}}, mtime=200.0)
    cfg2 = providers.load_active_provider()
    assert cfg2.provider == "Local"
    assert cfg2.base_url == "http://127.0.0.1:1234/v1"


def test_custom_overrides_and_trailing_slash_stripped(tmp_path: Path) -> None:
    prefs = tmp_path / "appdata" / "NotchFly" / "prefs.json"
    _write_prefs(
        prefs,
        {
            "general": {
                "ai_provider": "Custom",
                "ai_base_url": "https://proxy.example.com/v1///",
                "ai_model": "my-custom-model",
                "ai_api_key": "  sk-custom-123  ",
            }
        },
    )

    cfg = providers.load_active_provider()
    assert cfg.provider == "Custom"
    assert cfg.base_url == "https://proxy.example.com/v1"
    assert cfg.model == "my-custom-model"
    assert cfg.api_key == "sk-custom-123"
    assert cfg.is_cloud is True
    assert cfg.is_anthropic is False


def test_prefs_file_path_primary_legacy_and_no_appdata(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    appdata = tmp_path / "appdata"
    primary = appdata / "NotchFly" / "prefs.json"
    legacy = appdata / "JARVIS-Notch" / "prefs.json"

    # Neither exists -> returns primary path
    assert providers.prefs_file_path() == primary

    # Only legacy exists -> falls back to legacy
    _write_prefs(legacy, {"general": {"ai_provider": "OpenAI"}})
    assert providers.prefs_file_path() == legacy

    # Both exist -> prefers primary
    _write_prefs(primary, {"general": {"ai_provider": "Groq"}})
    assert providers.prefs_file_path() == primary

    # APPDATA unset -> falls back to ~/.notchfly_prefs.json
    monkeypatch.delenv("APPDATA", raising=False)
    assert providers.prefs_file_path() == tmp_path / "home" / ".notchfly_prefs.json"


def test_legacy_prefs_loaded_automatically(tmp_path: Path) -> None:
    legacy = tmp_path / "appdata" / "JARVIS-Notch" / "prefs.json"
    _write_prefs(
        legacy,
        {
            "general": {
                "ai_provider": "Gemini",
                "gemini_key": "gm-legacy-key",
            }
        },
    )
    cfg = providers.load_active_provider()
    assert cfg.provider == "Gemini"
    assert cfg.api_key == "gm-legacy-key"
    assert cfg.is_cloud is True


def test_api_key_prefs_and_env_fallbacks(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    prefs = tmp_path / "appdata" / "NotchFly" / "prefs.json"

    # Explicit ai_api_key wins over legacy prefs key and env var
    monkeypatch.setenv("GEMINI_API_KEY", "gm-env")
    _write_prefs(
        prefs,
        {
            "general": {
                "ai_provider": "Gemini",
                "ai_api_key": "gm-explicit",
                "gemini_key": "gm-legacy",
            }
        },
        mtime=10.0,
    )
    assert providers.load_active_provider().api_key == "gm-explicit"

    # Legacy gemini_key wins over env var when ai_api_key is absent
    _write_prefs(
        prefs,
        {"general": {"ai_provider": "Gemini", "gemini_key": "gm-legacy"}},
        mtime=20.0,
    )
    assert providers.load_active_provider().api_key == "gm-legacy"

    # Legacy groq_key and env fallback
    monkeypatch.setenv("GROQ_API_KEY", "gq-env")
    _write_prefs(
        prefs,
        {"general": {"ai_provider": "Groq", "groq_key": "gq-legacy"}},
        mtime=30.0,
    )
    assert providers.load_active_provider().api_key == "gq-legacy"
    _write_prefs(prefs, {"general": {"ai_provider": "Groq"}}, mtime=40.0)
    assert providers.load_active_provider().api_key == "gq-env"

    # Env fallbacks for OpenAI, Anthropic, OpenRouter
    for prov, env_name, env_val in (
        ("OpenAI", "OPENAI_API_KEY", "sk-openai-env"),
        ("Anthropic", "ANTHROPIC_API_KEY", "sk-ant-env"),
        ("OpenRouter", "OPENROUTER_API_KEY", "sk-or-env"),
    ):
        monkeypatch.setenv(env_name, env_val)
        _write_prefs(prefs, {"general": {"ai_provider": prov}}, mtime=float(50 + len(prov)))
        cfg = providers.load_active_provider()
        assert cfg.api_key == env_val
        assert cfg.is_cloud is True
        assert cfg.is_anthropic is (prov == "Anthropic")


@pytest.mark.parametrize(
    "raw_content",
    [
        "{not valid json",
        "[]",
        '{"general": "not-a-dict"}',
        '{"other": 123}',
    ],
)
def test_malformed_prefs_falls_back_safely(tmp_path: Path, raw_content: str) -> None:
    prefs = tmp_path / "appdata" / "NotchFly" / "prefs.json"
    prefs.parent.mkdir(parents=True, exist_ok=True)
    prefs.write_text(raw_content, encoding="utf-8")

    cfg = providers.load_active_provider()
    assert cfg.provider == "Local"
    assert cfg.base_url == "http://127.0.0.1:1234/v1"
    assert cfg.model == "local-model"
    assert cfg.api_key == "lm-studio"


def test_is_cloud_requires_non_blank_key() -> None:
    blank_key = providers.ActiveProviderConfig(
        provider="OpenAI",
        base_url="https://api.openai.com/v1",
        model="gpt-4o-mini",
        api_key="   ",
    )
    assert blank_key.is_cloud is False

    local_with_key = providers.ActiveProviderConfig(
        provider="Local",
        base_url="http://127.0.0.1:1234/v1",
        model="local-model",
        api_key="lm-studio",
    )
    assert local_with_key.is_cloud is False

    cloud_with_key = providers.ActiveProviderConfig(
        provider="Anthropic",
        base_url="https://api.anthropic.com/v1",
        model="claude-sonnet-4-5",
        api_key="sk-ant-ok",
    )
    assert cloud_with_key.is_cloud is True
    assert cloud_with_key.is_anthropic is True


def test_mtime_cache_hit_and_invalidation(tmp_path: Path) -> None:
    prefs = tmp_path / "appdata" / "NotchFly" / "prefs.json"
    _write_prefs(
        prefs,
        {"general": {"ai_provider": "OpenAI", "ai_api_key": "sk-first"}},
        mtime=1000.0,
    )
    first = providers.load_active_provider()
    assert first.provider == "OpenAI"
    assert first.api_key == "sk-first"

    # Overwrite with identical mtime -> returns cached instance
    _write_prefs(
        prefs,
        {"general": {"ai_provider": "Anthropic", "ai_api_key": "sk-second"}},
        mtime=1000.0,
    )
    cached = providers.load_active_provider()
    assert cached is first

    # Advance mtime -> reloads new configuration
    os.utime(prefs, (1005.0, 1005.0))
    reloaded = providers.load_active_provider()
    assert reloaded is not first
    assert reloaded.provider == "Anthropic"
    assert reloaded.api_key == "sk-second"
    assert reloaded.is_anthropic is True

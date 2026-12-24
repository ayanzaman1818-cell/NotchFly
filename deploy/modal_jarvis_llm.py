"""Serverless GPU deployment for JARVIS Qwen3-4B (GGUF) on Modal.

Runs `AyanZaman19/jarvis-qwen3-4b-gguf` (`Qwen3-4B.Q4_K_M.gguf`) on a T4 GPU with
an OpenAI-compatible `/v1/chat/completions` API + full Qwen3 tool calling (`--jinja`).
Scales to zero ($0) after 3 minutes of inactivity so personal usage stays inside
Modal's $30/month free tier.

Quick start:
    1. pip install modal
    2. modal setup
    3. modal secret create jarvis-llm-secret JARVIS_LLM_API_KEY="pick-any-secret-password"
    4. modal run deploy/modal_jarvis_llm.py          # one-time download into Modal Volume
    5. modal deploy deploy/modal_jarvis_llm.py       # deploy 24/7 serverless endpoint

Then set in g:\\jarvis\\.env:
    LLM_MODEL=lmstudio:jarvis-qwen3-4b
    LOCAL_LLM_BASE_URL=https://<your-modal-endpoint>.modal.run/v1
    LOCAL_LLM_API_KEY=<same-secret-password>
"""

from __future__ import annotations

import os
import shutil
import subprocess
from pathlib import Path

import modal

APP_NAME = "jarvis-qwen3-4b"
HF_REPO = "AyanZaman19/jarvis-qwen3-4b-gguf"
GGUF_FILE = "Qwen3-4B.Q4_K_M.gguf"
MODEL_ALIAS = "jarvis-qwen3-4b"

WEIGHTS_DIR = "/weights"
GGUF_PATH = f"{WEIGHTS_DIR}/{GGUF_FILE}"

app = modal.App(APP_NAME)
weights_vol = modal.Volume.from_name("jarvis-qwen3-4b-weights", create_if_missing=True)

# Prebuilt CUDA llama.cpp server image + huggingface_hub for fast Volume caching
server_image = (
    modal.Image.from_registry(
        "ghcr.io/ggml-org/llama.cpp:server-cuda",
        add_python="3.11",
    )
    .pip_install("huggingface_hub>=0.25.0")
)


def _ensure_weights_downloaded() -> str:
    target = Path(GGUF_PATH)
    if target.exists() and target.stat().st_size > 100_000_000:
        return str(target)

    from huggingface_hub import hf_hub_download

    Path(WEIGHTS_DIR).mkdir(parents=True, exist_ok=True)
    downloaded = hf_hub_download(
        repo_id=HF_REPO,
        filename=GGUF_FILE,
        local_dir=WEIGHTS_DIR,
    )
    weights_vol.commit()
    return downloaded


@app.function(
    image=server_image,
    volumes={WEIGHTS_DIR: weights_vol},
    timeout=600,
)
def download_weights() -> str:
    """One-time helper to cache the GGUF inside the Modal Volume for fast cold starts."""
    path = _ensure_weights_downloaded()
    size_gb = Path(path).stat().st_size / (1024**3)
    return f"Cached {path} ({size_gb:.2f} GB) in Modal Volume."


@app.function(
    image=server_image,
    gpu="T4",
    volumes={WEIGHTS_DIR: weights_vol},
    secrets=[modal.Secret.from_name("jarvis-llm-secret")],
    scaledown_window=180,  # Scale to $0 after 3 minutes idle
    timeout=600,
)
@modal.concurrent(max_inputs=8)
@modal.web_server(port=8000, startup_timeout=180)
def serve():
    """Start OpenAI-compatible llama-server with Qwen3 tool-calling support."""
    model_path = _ensure_weights_downloaded()
    api_key = os.environ.get("JARVIS_LLM_API_KEY", "").strip()

    llama_bin = shutil.which("llama-server") or "/app/llama-server"
    cmd = [
        llama_bin,
        "-m",
        model_path,
        "--alias",
        MODEL_ALIAS,
        "--host",
        "0.0.0.0",
        "--port",
        "8000",
        "--ctx-size",
        "8192",
        "--n-gpu-layers",
        "99",
        "--flash-attn",
        "on",
        "--jinja",
    ]
    if api_key:
        cmd.extend(["--api-key", api_key])

    subprocess.Popen(cmd)


@app.local_entrypoint()
def main():
    print("Downloading GGUF into persistent Modal Volume...")
    print(download_weights.remote())
    print("Done! Now run: modal deploy deploy/modal_jarvis_llm.py")

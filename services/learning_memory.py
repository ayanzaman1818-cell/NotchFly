"""Hybrid semantic long-term memory, deduplication, and fast recall for JARVIS.

Combines SQLite FTS5 (BM25) + compact float32 cosine vectors (stdlib array('f'), zero numpy)
+ recency/access reinforcement. Hot-path recall runs 100% locally in <5ms with zero cloud calls.
"""

from __future__ import annotations

import logging
import math
import re
import time
from array import array
from datetime import datetime, timezone
from typing import Any

import config
from database.repository import db

log = logging.getLogger("jarvis.learning_memory")

_STOPWORDS = frozenset(
    {
        "a", "an", "and", "are", "as", "at", "be", "but", "by", "can", "could",
        "did", "do", "does", "for", "from", "had", "has", "have", "he", "her",
        "here", "hey", "hi", "him", "his", "how", "i", "if", "in", "into", "is",
        "it", "its", "jarvis", "just", "me", "my", "no", "not", "now", "of",
        "on", "or", "our", "out", "please", "she", "sir", "so", "some", "that",
        "the", "their", "them", "then", "there", "these", "they", "this", "to",
        "up", "us", "was", "we", "were", "what", "when", "where", "which", "who",
        "will", "with", "would", "yes", "you", "your",
    }
)

_SECRET_PATTERNS: tuple[tuple[re.Pattern[str], str], ...] = (
    (re.compile(r"\bAIza[0-9A-Za-z_-]{25,}\b"), "[REDACTED_GEMINI_KEY]"),
    (re.compile(r"\b(?:sk|gsk|ghp|gho|xoxb|xoxp)[-_][0-9A-Za-z_-]{16,}\b"), "[REDACTED_API_KEY]"),
    (re.compile(r"(?i)\b(bearer\s+)[0-9A-Za-z._-]{20,}\b"), r"\1[REDACTED_TOKEN]"),
    (re.compile(r"\b(?:\d[ -]*?){13,19}\b"), "[REDACTED_CARD]"),
    (
        re.compile(r"(?i)\b(password|passwd|passcode|pin\s*code|cvv|cvc|secret|api[_-]?key)\s*[:=]\s*\S+"),
        r"\1=[REDACTED]",
    ),
)

_LOCAL_EMBED_DISABLED_UNTIL: float = 0.0


def scrub_secrets(text: str) -> str:
    """Remove API keys, tokens, card numbers, and inline passwords before persisting."""
    out = str(text or "")
    for pat, repl in _SECRET_PATTERNS:
        out = pat.sub(repl, out)
    return out


def pack_embedding(vec: list[float] | tuple[float, ...]) -> bytes:
    if not vec:
        return b""
    return array("f", (float(v) for v in vec)).tobytes()


def unpack_embedding(blob: bytes | None) -> list[float]:
    if not blob:
        return []
    arr = array("f")
    arr.frombytes(blob)
    return list(arr)


def cosine_similarity(a: list[float], b: list[float]) -> float:
    if not a or not b or len(a) != len(b):
        return 0.0
    dot = 0.0
    na = 0.0
    nb = 0.0
    for x, y in zip(a, b):
        dot += x * y
        na += x * x
        nb += y * y
    denom = math.sqrt(na) * math.sqrt(nb)
    return (dot / denom) if denom > 1e-9 else 0.0


def _tokenize(text: str) -> list[str]:
    words = re.findall(r"[a-z0-9]{2,}", (text or "").lower())
    return [w for w in words if w not in _STOPWORDS]


def _jaccard_tokens(a: str, b: str) -> float:
    sa = set(_tokenize(a))
    sb = set(_tokenize(b))
    if not sa or not sb:
        return 0.0
    return len(sa & sb) / float(len(sa | sb))


def _try_local_embedding(text: str) -> list[float]:
    """Attempt local LM Studio /v1/embeddings (fast 1.2s timeout, 10-min backoff if no embed model loaded)."""
    global _LOCAL_EMBED_DISABLED_UNTIL
    now = time.monotonic()
    if now < _LOCAL_EMBED_DISABLED_UNTIL:
        return []
    try:
        import urllib.request
        import json

        base = getattr(config, "LOCAL_LLM_BASE_URL", "http://127.0.0.1:1234/v1").rstrip("/")
        req = urllib.request.Request(
            f"{base}/embeddings",
            data=json.dumps({"input": text[:1000]}).encode("utf-8"),
            headers={
                "Content-Type": "application/json",
                "Authorization": f"Bearer {getattr(config, 'LOCAL_LLM_API_KEY', 'lm-studio')}",
            },
            method="POST",
        )
        with urllib.request.urlopen(req, timeout=1.2) as resp:
            data = json.loads(resp.read().decode("utf-8"))
        emb = data.get("data", [{}])[0].get("embedding")
        if isinstance(emb, list) and len(emb) >= 64:
            return [float(x) for x in emb]
    except Exception:
        _LOCAL_EMBED_DISABLED_UNTIL = now + 600.0
    return []


def compute_embedding_write_time(text: str) -> bytes | None:
    """Compute a compact float32 embedding when writing a learned item (local first, Gemini fallback)."""
    clean = (text or "").strip()
    if not clean:
        return None
    vec = _try_local_embedding(clean)
    if vec:
        return pack_embedding(vec)
    try:
        from brain.gemini import get_client

        client = get_client()
        if client is not None:
            res = client.models.embed_content(
                model="gemini-embedding-001",
                contents=clean[:1200],
            )
            embs = getattr(res, "embeddings", None) or []
            if embs and getattr(embs[0], "values", None):
                return pack_embedding(list(embs[0].values))
    except Exception:
        log.debug("Write-time embedding skipped (falling back to FTS5 BM25)", exc_info=True)
    return None


def upsert_learned_item(
    *,
    kind: str,
    title: str,
    content: str,
    tags: str = "",
    confidence: float = 0.8,
    user_id: int | None = None,
    compute_vec: bool = True,
) -> tuple[int, bool]:
    """Insert a learned item, superseding near-duplicate or updated active items of the same kind.

    Returns `(item_id, was_update)`.
    """
    clean_title = scrub_secrets(title).strip()[:160]
    clean_content = scrub_secrets(content).strip()[:1600]
    clean_tags = scrub_secrets(tags).strip()[:240]
    if not clean_title or not clean_content:
        return (0, False)

    kind_norm = kind.strip().lower()
    emb_bytes = compute_embedding_write_time(f"{clean_title}\n{clean_content}") if compute_vec else None
    new_vec = unpack_embedding(emb_bytes)

    existing = db.list_learned_items(kind=kind_norm, limit=80, user_id=user_id)
    dup_old_id: int | None = None
    best_sim = 0.0
    for item in existing:
        title_exact = item["title"].strip().lower() == clean_title.lower()
        tok_sim = _jaccard_tokens(
            f"{item['title']} {item['content']}",
            f"{clean_title} {clean_content}",
        )
        vec_sim = 0.0
        if new_vec and item.get("embedding"):
            vec_sim = cosine_similarity(new_vec, unpack_embedding(item["embedding"]))
        sim = max(tok_sim, vec_sim)
        if title_exact or sim >= 0.80:
            if sim >= best_sim or title_exact:
                best_sim = max(sim, 1.0 if title_exact else sim)
                dup_old_id = int(item["id"])

    new_id = db.add_learned_item(
        kind=kind_norm,
        title=clean_title,
        content=clean_content,
        tags=clean_tags,
        confidence=confidence,
        embedding=emb_bytes,
        user_id=user_id,
    )
    if dup_old_id is not None and dup_old_id != new_id:
        db.supersede_learned_item(dup_old_id, new_id, user_id=user_id)
        return (new_id, True)
    return (new_id, False)


def _recency_boost(iso_ts: str | None) -> float:
    if not iso_ts:
        return 0.0
    try:
        dt = datetime.fromisoformat(iso_ts.replace("Z", "+00:00"))
        if dt.tzinfo is None:
            dt = dt.replace(tzinfo=timezone.utc)
        age_days = max(0.0, (datetime.now(timezone.utc) - dt).total_seconds() / 86400.0)
        return 0.25 * math.exp(-age_days / 14.0)
    except Exception:
        return 0.0


def retrieve_relevant_learned(
    query: str,
    *,
    limit: int = 4,
    user_id: int | None = None,
) -> list[dict[str, Any]]:
    """Fast (<5ms, 100% local) hybrid recall across learned facts, rules, playbooks, episodes, and world facts."""
    q = (query or "").strip()
    tokens = _tokenize(q)
    candidates: dict[int, tuple[float, dict[str, Any]]] = {}

    # 1. FTS5 BM25 search when we have meaningful tokens
    if tokens:
        fts_expr = " OR ".join(f'"{t}"' for t in tokens[:8])
        for row in db.search_learned_fts(fts_expr, limit=20, user_id=user_id):
            iid = int(row["id"])
            # SQLite bm25() returns negative scores where more-negative = better match
            bm25 = max(0.0, -float(row.get("bm25_score") or 0.0))
            score = min(1.5, bm25 * 0.25)
            candidates[iid] = (score, row)

    # 2. Always consider active behavioral rules and recent playbooks/facts for semantic/token matching
    recent_pool = db.list_learned_items(limit=60, user_id=user_id)
    q_vec = _try_local_embedding(q) if (q and len(q) >= 12) else []

    for row in recent_pool:
        iid = int(row["id"])
        base = candidates.get(iid, (0.0, row))[0]
        text_blob = f"{row['title']} {row['content']} {row['tags']}"
        tok_sim = _jaccard_tokens(q, text_blob) if tokens else 0.0
        vec_sim = 0.0
        if q_vec and row.get("embedding"):
            vec_sim = max(0.0, cosine_similarity(q_vec, unpack_embedding(row["embedding"])))

        kind = str(row.get("kind") or "")
        # Behavioral rules always get a slight floor so user corrections stay active
        rule_bonus = 0.35 if kind == "rule" else (0.12 if kind == "playbook" and tok_sim > 0.08 else 0.0)
        reinforce = math.log1p(int(row.get("access_count") or 0)) * 0.06
        conf_bonus = float(row.get("confidence") or 0.8) * 0.12
        rec = _recency_boost(row.get("updated_at") or row.get("created_at"))

        total = base + tok_sim * 1.4 + vec_sim * 1.6 + rule_bonus + reinforce + conf_bonus + rec
        # Filter out completely irrelevant noise unless it's a high-confidence rule
        if total >= 0.42 or (kind == "rule" and float(row.get("confidence") or 0.8) >= 0.75):
            candidates[iid] = (total, row)

    ranked = sorted(candidates.values(), key=lambda x: x[0], reverse=True)
    picked = [row for _, row in ranked[: max(1, limit)]]
    if picked:
        try:
            db.touch_learned_items([int(r["id"]) for r in picked])
        except Exception:
            pass
    return picked


def format_learned_context(
    query: str,
    *,
    limit: int = 4,
    max_chars: int = 680,
    user_id: int | None = None,
) -> str:
    """Render compact learned context for injection into Qwen3-4B / Gemini prompts."""
    items = retrieve_relevant_learned(query, limit=limit, user_id=user_id)
    if not items:
        return ""
    lines: list[str] = []
    used = 0
    for item in items:
        tag = str(item.get("kind") or "fact").upper()
        title = str(item.get("title") or "").strip()
        body = str(item.get("content") or "").replace("\n", " ").strip()
        line = f"- [{tag}] {title}: {body[:180]}"
        if used + len(line) > max_chars and lines:
            break
        lines.append(line)
        used += len(line) + 1
    return "\n".join(lines)

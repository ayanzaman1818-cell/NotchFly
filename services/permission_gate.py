"""Interactive Permission Gate manager for Workstream D.

Coordinates pause/resume between `brain/agent.py`, the SSE stream (`approval_required`),
`GET /state` + `POST /permission-respond`, voice confirmation ("confirm" / "cancel"),
session-only "always allow" overrides, timeout=deny (default 60s), and SQLite audit logging.
"""

from __future__ import annotations

import asyncio
import logging
import threading
import time
import uuid
from dataclasses import dataclass, field
from typing import Any, Callable

from database.repository import db

log = logging.getLogger("jarvis.permission_gate")

DEFAULT_PERMISSION_TIMEOUT_SEC = 60.0


@dataclass
class PendingPermission:
    token: str
    seq: int
    run_id: str
    step_id: str
    tool: str
    title: str
    human_summary: str
    details: str
    risk_level: str
    user_id: int | None
    created_at: float
    expires_at: float
    loop: asyncio.AbstractEventLoop
    event: asyncio.Event = field(default_factory=asyncio.Event)
    approved: bool = False
    decision: str = "pending"
    session_allow: bool = False

    def to_state_dict(self) -> dict[str, Any]:
        rem = max(0, int(round(self.expires_at - time.monotonic())))
        return {
            "active": True,
            "token": self.token,
            "kind": self.tool,
            "title": self.title,
            "summary": self.human_summary,
            "details": self.details,
            "source": "Jarvis Agent · Permission Gate",
            "expires_in": rem,
            "seq": self.seq,
        }


@dataclass(frozen=True)
class PermissionOutcome:
    approved: bool
    decision: str  # approved | approved_session | denied | timeout | cancelled | blocked
    session_allow: bool = False


class PermissionManager:
    """Thread-safe coordinator for pending interactive tool approvals."""

    def __init__(self, timeout_sec: float = DEFAULT_PERMISSION_TIMEOUT_SEC) -> None:
        self._lock = threading.Lock()
        self._pending: dict[str, PendingPermission] = {}
        self._session_allowed_tools: set[str] = set()
        self._seq: int = 0
        self.timeout_sec = timeout_sec

    def clear_session_allows(self) -> None:
        with self._lock:
            self._session_allowed_tools.clear()

    def is_session_allowed(self, tool_name: str) -> bool:
        with self._lock:
            return tool_name in self._session_allowed_tools

    def active_permission_state(self) -> dict[str, Any] | None:
        """Return the newest pending permission prompt formatted for `GET /state`."""
        now = time.monotonic()
        with self._lock:
            live = [p for p in self._pending.values() if p.expires_at > now]
            if not live:
                return None
            newest = max(live, key=lambda p: p.seq)
            return newest.to_state_dict()

    def log_decision(
        self,
        *,
        user_id: int | None,
        run_id: str,
        tool: str,
        args_summary: str,
        risk_level: str,
        decision: str,
        session_allow: bool = False,
    ) -> None:
        try:
            db.log_permission_decision(
                tool=tool,
                args_summary=args_summary,
                risk_level=risk_level,
                decision=decision,
                run_id=run_id,
                session_allow=session_allow,
                user_id=user_id,
            )
        except Exception:
            log.warning("Failed to write permission decision to SQLite", exc_info=True)

    async def request_approval(
        self,
        *,
        run_id: str,
        step_id: str,
        tool: str,
        title: str,
        human_summary: str,
        details: str,
        risk_level: str = "confirm",
        user_id: int | None = None,
        event_cb: Callable[[dict[str, Any]], None] | None = None,
        cancel_event: asyncio.Event | None = None,
        timeout_sec: float | None = None,
    ) -> PermissionOutcome:
        """Pause tool execution until the user approves, denies, cancels, or timeout expires."""
        if self.is_session_allowed(tool):
            self.log_decision(
                user_id=user_id,
                run_id=run_id,
                tool=tool,
                args_summary=human_summary,
                risk_level=risk_level,
                decision="approved_session",
                session_allow=True,
            )
            return PermissionOutcome(approved=True, decision="approved_session", session_allow=True)

        loop = asyncio.get_running_loop()
        eff_timeout = float(timeout_sec if timeout_sec is not None else self.timeout_sec)
        now = time.monotonic()
        token = f"perm_{uuid.uuid4().hex[:12]}"

        with self._lock:
            self._seq += 1
            seq = self._seq
            pending = PendingPermission(
                token=token,
                seq=seq,
                run_id=run_id,
                step_id=step_id,
                tool=tool,
                title=title,
                human_summary=human_summary,
                details=details,
                risk_level=risk_level,
                user_id=user_id,
                created_at=now,
                expires_at=now + eff_timeout,
                loop=loop,
                event=asyncio.Event(),
            )
            self._pending[token] = pending

        if event_cb is not None:
            try:
                event_cb(
                    {
                        "v": 1,
                        "type": "approval_required",
                        "run_id": run_id,
                        "step_id": step_id,
                        "token": token,
                        "tool": tool,
                        "title": title,
                        "human_summary": human_summary,
                        "details": details,
                        "expires_in": int(round(eff_timeout)),
                    }
                )
            except Exception:
                log.debug("Failed to emit approval_required event", exc_info=True)

        try:
            wait_perm = asyncio.create_task(pending.event.wait())
            wait_tasks = {wait_perm}
            wait_cancel = asyncio.create_task(cancel_event.wait()) if cancel_event is not None else None
            if wait_cancel is not None:
                wait_tasks.add(wait_cancel)

            done, still = await asyncio.wait(
                wait_tasks,
                timeout=eff_timeout,
                return_when=asyncio.FIRST_COMPLETED,
            )
            for t in still:
                t.cancel()
            if still:
                await asyncio.gather(*still, return_exceptions=True)

            if wait_cancel is not None and (wait_cancel in done or (cancel_event and cancel_event.is_set())):
                outcome = PermissionOutcome(approved=False, decision="cancelled")
            elif wait_perm in done:
                if pending.approved:
                    if pending.session_allow:
                        with self._lock:
                            self._session_allowed_tools.add(tool)
                    outcome = PermissionOutcome(
                        approved=True,
                        decision="approved",
                        session_allow=pending.session_allow,
                    )
                else:
                    outcome = PermissionOutcome(approved=False, decision="denied")
            else:
                outcome = PermissionOutcome(approved=False, decision="timeout")
        except asyncio.CancelledError:
            outcome = PermissionOutcome(approved=False, decision="cancelled")
            self.log_decision(
                user_id=user_id,
                run_id=run_id,
                tool=tool,
                args_summary=human_summary,
                risk_level=risk_level,
                decision="cancelled",
            )
            raise
        finally:
            with self._lock:
                self._pending.pop(token, None)

        self.log_decision(
            user_id=user_id,
            run_id=run_id,
            tool=tool,
            args_summary=human_summary,
            risk_level=risk_level,
            decision=outcome.decision,
            session_allow=outcome.session_allow,
        )
        return outcome

    def resolve(
        self,
        token: str,
        *,
        approved: bool,
        session_allow: bool = False,
    ) -> tuple[bool, str]:
        """Resolve a pending approval by token from HTTP/Notch/Voice."""
        with self._lock:
            pending = self._pending.get(token)
        if pending is None:
            return False, "not_found"

        pending.approved = bool(approved)
        pending.session_allow = bool(approved and session_allow)
        pending.decision = "approved" if approved else "denied"
        pending.loop.call_soon_threadsafe(pending.event.set)
        return True, pending.decision

    def resolve_latest(self, *, approved: bool, session_allow: bool = False) -> tuple[bool, str]:
        """Resolve the most recent pending approval (used for voice 'confirm' / 'cancel')."""
        with self._lock:
            if not self._pending:
                return False, "none_pending"
            newest = max(self._pending.values(), key=lambda p: p.seq)
            tok = newest.token
        return self.resolve(tok, approved=approved, session_allow=session_allow)


permission_manager = PermissionManager()

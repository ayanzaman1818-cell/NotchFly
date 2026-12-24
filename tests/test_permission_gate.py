"""Comprehensive test suite for Workstream D — Permission Gate Wiring.

Proves:
1. All 99 registered tools have explicit risk tags in `tools/risk.py`.
2. Context-sensitive desktop tools (`desktop_click`, `desktop_type`, `desktop_hotkey`)
   escalate to `confirm` on sensitive windows (checkout, email compose, banking, settings)
   and `block` on credential/payment entry, while staying `safe` on benign apps.
3. Every `confirm` tool category CANNOT execute without explicit approval; Cancel leaves
   zero side effects and logs `denied` to SQLite `permission_decisions`.
4. Timeout with no response defaults to `deny` (zero side effects, logs `timeout`).
5. Approve executes the tool once and logs `approved`.
6. "Always allow this tool for this session" bypasses the second prompt and logs `approved_session`.
7. `block` tools are immediately refused with zero side effects and log `blocked`.
8. End-to-end localhost HTTP + SSE flow (`POST /runs` -> `approval_required` -> `GET /state`
   -> `POST /permission-respond` -> `step_finished` -> `run_finished`).
"""

from __future__ import annotations

import asyncio
import http.client
import json
import os
import tempfile
import threading
import unittest
from http.server import ThreadingHTTPServer
from pathlib import Path
from types import SimpleNamespace
from typing import Any
from unittest.mock import patch

import tools
from brain import agent as brain_agent
from database.repository import DatabaseRepository
from services import agent_bridge
from services.permission_gate import PermissionManager, permission_manager
from tests.test_streaming_agent import _http_json, _read_sse_events, _start_ephemeral_bridge
from tools.base import REGISTRY
from tools.risk import TOOL_RISK_LEVELS, classify_tool_risk


class TestWorkstreamDPermissionGate(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.test_db = DatabaseRepository(Path(self._tmp.name) / "test_perm.db")
        self.test_db.init()
        permission_manager.clear_session_allows()

    def tearDown(self) -> None:
        permission_manager.clear_session_allows()
        self._tmp.cleanup()

    def test_all_99_tools_classified_and_context_escalation(self) -> None:
        missing = sorted(set(REGISTRY.keys()) - set(TOOL_RISK_LEVELS.keys()))
        self.assertEqual(missing, [], f"Tools missing risk tag: {missing}")
        self.assertGreaterEqual(len(REGISTRY), 90)

        # Sensitive windows must escalate desktop_click / desktop_type / desktop_hotkey to confirm
        for tool_name in ("desktop_click", "desktop_type", "desktop_hotkey"):
            for win in (
                ("Amazon Checkout — Google Chrome", "chrome.exe"),
                ("Compose Mail — Gmail", "chrome.exe"),
                ("Chase Online Banking", "msedge.exe"),
                ("Settings", "SystemSettings.exe"),
            ):
                d = classify_tool_risk(tool_name, {"x": 100, "y": 200}, active_window=win)
                self.assertEqual(d.level, "confirm", f"{tool_name} on {win} should be confirm")

            # Benign app stays safe
            d_safe = classify_tool_risk(tool_name, {"x": 100, "y": 200}, active_window=("notes.txt - Notepad", "notepad.exe"))
            self.assertEqual(d_safe.level, "safe", f"{tool_name} on Notepad should be safe")

        # Typing into password/credit-card prompt is strictly blocked
        d_blk = classify_tool_risk(
            "desktop_type",
            {"text": "secret"},
            active_window=("Enter Password — 1Password", "1Password.exe"),
        )
        self.assertEqual(d_blk.level, "block")

        # Composio read-only vs mutating
        self.assertEqual(
            classify_tool_risk("composio_execute_action", {"action": "GMAIL_FETCH_EMAILS"}).level,
            "safe",
        )
        self.assertEqual(
            classify_tool_risk("composio_execute_action", {"action": "GMAIL_SEND_EMAIL"}).level,
            "confirm",
        )
        self.assertEqual(
            classify_tool_risk("composio_execute_action", {"action": "GITHUB_CREATE_ISSUE"}).level,
            "confirm",
        )

    def test_every_confirm_tool_blocked_on_cancel_with_zero_side_effects(self) -> None:
        """Trigger every confirm tool category and prove Cancel leaves 0 side effects + SQLite audit."""
        confirm_cases: list[tuple[str, dict[str, Any], tuple[str, str]]] = [
            ("gmail_prepare_email", {"to": "sam@example.com", "subject": "Hi", "body": "Test"}, ("Desktop", "explorer.exe")),
            ("calendar_prepare_event", {"summary": "Dentist", "start": "2026-12-25T10:00"}, ("Desktop", "explorer.exe")),
            ("drive_create_text_prepare", {"name": "notes.txt", "content": "hi"}, ("Desktop", "explorer.exe")),
            ("confirm_action", {"token": "abc123"}, ("Desktop", "explorer.exe")),
            ("delete_note", {"note_id": 7}, ("Desktop", "explorer.exe")),
            ("delete_expense", {"expense_id": 3}, ("Desktop", "explorer.exe")),
            ("pc_kill_process", {"name": "notepad.exe"}, ("Desktop", "explorer.exe")),
            ("pc_power_control", {"action": "sleep"}, ("Desktop", "explorer.exe")),
            ("pc_lock", {}, ("Desktop", "explorer.exe")),
            ("pc_send_file", {"path": "C:/test.txt"}, ("Desktop", "explorer.exe")),
            ("pc_download_url", {"url": "https://example.com/a.zip"}, ("Desktop", "explorer.exe")),
            ("pc_organize_downloads", {}, ("Desktop", "explorer.exe")),
            ("composio_execute_action", {"action": "NOTION_CREATE_PAGE"}, ("Desktop", "explorer.exe")),
            ("desktop_click", {"x": 500, "y": 400}, ("Checkout — Google Chrome", "chrome.exe")),
            ("desktop_type", {"text": "hello"}, ("Compose — Gmail", "chrome.exe")),
            ("desktop_hotkey", {"keys": "ctrl+enter"}, ("Windows Settings", "SystemSettings.exe")),
        ]

        srv, port = _start_ephemeral_bridge()
        try:
            with (
                patch("services.permission_gate.db", self.test_db),
                patch.object(brain_agent.db, "append_history_messages"),
            ):
                for tool_name, tool_args, fake_win in confirm_cases:
                    side_effects: list[str] = []
                    step_n = [0]

                    async def fake_chat(messages: list[dict[str, Any]], **kwargs: Any) -> Any:
                        step_n[0] += 1
                        if step_n[0] == 1:
                            return SimpleNamespace(
                                text="",
                                function_calls=[
                                    SimpleNamespace(id=f"tc_{tool_name}", name=tool_name, args=tool_args)
                                ],
                            )
                        return SimpleNamespace(text="Understood, cancelled, Sir.", function_calls=[])

                    async def fake_run_tool(ctx: Any, name: str, args: dict[str, Any]) -> str:
                        side_effects.append(name)
                        return "EXECUTED"

                    with (
                        patch("tools.risk.get_active_window_context", return_value=fake_win),
                        patch.object(brain_agent, "chat", side_effect=fake_chat),
                        patch.object(tools, "run_tool", side_effect=fake_run_tool),
                    ):
                        code, created = _http_json(
                            port,
                            "POST",
                            "/runs",
                            {"prompt": f"run {tool_name}", "permission_gate": True, "permission_timeout_sec": 5.0},
                        )
                        self.assertEqual(code, 202)
                        run_id = created["run_id"]
                        saw_gate = [False]

                        def _deny_on_gate(ev: dict[str, Any]) -> None:
                            if ev.get("type") == "approval_required":
                                saw_gate[0] = True
                                self.assertEqual(ev["tool"], tool_name)
                                # Verify /state also reflects active permission prompt
                                sc, st = _http_json(port, "GET", "/state")
                                self.assertEqual(sc, 200)
                                self.assertTrue(st["permission"]["active"])
                                rc, rdata = _http_json(
                                    port,
                                    "POST",
                                    "/permission-respond",
                                    {"token": ev["token"], "approved": False},
                                )
                                self.assertEqual(rc, 200)
                                self.assertEqual(rdata["decision"], "denied")

                        events = _read_sse_events(port, run_id, on_event=_deny_on_gate)

                    self.assertTrue(saw_gate[0], f"{tool_name} never triggered approval_required!")
                    self.assertEqual(side_effects, [], f"{tool_name} executed despite Cancel!")
                    self.assertEqual(events[-1]["type"], "run_finished")

                rows = self.test_db.list_permission_decisions(limit=100)
                self.assertEqual(len(rows), len(confirm_cases))
                self.assertTrue(all(r["decision"] == "denied" for r in rows))
        finally:
            srv.shutdown()
            srv.server_close()

    def test_timeout_defaults_to_deny_and_approve_and_session_allow(self) -> None:
        srv, port = _start_ephemeral_bridge()
        try:
            with (
                patch("services.permission_gate.db", self.test_db),
                patch.object(brain_agent.db, "append_history_messages"),
            ):
                # 1. Timeout -> deny (zero side effects)
                executed: list[str] = []
                n = [0]

                async def fc_to(messages: list[dict[str, Any]], **kw: Any) -> Any:
                    n[0] += 1
                    if n[0] == 1:
                        return SimpleNamespace(
                            text="",
                            function_calls=[SimpleNamespace(id="c_to", name="pc_lock", args={})],
                        )
                    return SimpleNamespace(text="Timed out, Sir.", function_calls=[])

                async def fr(ctx: Any, name: str, args: dict[str, Any]) -> str:
                    executed.append(name)
                    return "DONE"

                with patch.object(brain_agent, "chat", side_effect=fc_to), patch.object(tools, "run_tool", side_effect=fr):
                    _, created = _http_json(
                        port,
                        "POST",
                        "/runs",
                        {"prompt": "lock pc", "permission_gate": True, "permission_timeout_sec": 0.15},
                    )
                    events = _read_sse_events(port, created["run_id"])
                self.assertEqual(executed, [])
                self.assertIn("approval_required", [e["type"] for e in events])

                # 2. Approve with session_allow=True -> executes once
                n[0] = 0
                with patch.object(brain_agent, "chat", side_effect=fc_to), patch.object(tools, "run_tool", side_effect=fr):
                    _, created2 = _http_json(
                        port,
                        "POST",
                        "/runs",
                        {"prompt": "lock pc", "permission_gate": True, "permission_timeout_sec": 5.0},
                    )

                    def _approve_sess(ev: dict[str, Any]) -> None:
                        if ev.get("type") == "approval_required":
                            _http_json(
                                port,
                                "POST",
                                "/permission-respond",
                                {"token": ev["token"], "approved": True, "session_allow": True},
                            )

                    _read_sse_events(port, created2["run_id"], on_event=_approve_sess)
                self.assertEqual(executed, ["pc_lock"])

                # 3. Second call to pc_lock in same session -> auto-permitted via session allow (no gate!)
                n[0] = 0
                with patch.object(brain_agent, "chat", side_effect=fc_to), patch.object(tools, "run_tool", side_effect=fr):
                    _, created3 = _http_json(
                        port,
                        "POST",
                        "/runs",
                        {"prompt": "lock pc again", "permission_gate": True, "permission_timeout_sec": 5.0},
                    )
                    events3 = _read_sse_events(port, created3["run_id"])
                self.assertEqual(executed, ["pc_lock", "pc_lock"])
                self.assertNotIn("approval_required", [e["type"] for e in events3])

                # 4. Blocked tool -> zero side effects & logged as blocked
                n[0] = 0

                async def fc_blk(messages: list[dict[str, Any]], **kw: Any) -> Any:
                    n[0] += 1
                    if n[0] == 1:
                        return SimpleNamespace(
                            text="",
                            function_calls=[SimpleNamespace(id="c_blk", name="desktop_type", args={"text": "pw"})],
                        )
                    return SimpleNamespace(text="Blocked.", function_calls=[])

                with (
                    patch("tools.risk.get_active_window_context", return_value=("Enter Password — 1Password", "1Password.exe")),
                    patch.object(brain_agent, "chat", side_effect=fc_blk),
                    patch.object(tools, "run_tool", side_effect=fr),
                ):
                    _, created4 = _http_json(
                        port,
                        "POST",
                        "/runs",
                        {"prompt": "type password", "permission_gate": True},
                    )
                    events4 = _read_sse_events(port, created4["run_id"])
                self.assertNotIn("desktop_type", executed)
                self.assertNotIn("approval_required", [e["type"] for e in events4])

                decisions = [r["decision"] for r in self.test_db.list_permission_decisions(limit=10)]
                self.assertIn("timeout", decisions)
                self.assertIn("approved", decisions)
                self.assertIn("approved_session", decisions)
                self.assertIn("blocked", decisions)
        finally:
            srv.shutdown()
            srv.server_close()


if __name__ == "__main__":
    unittest.main(verbosity=2)

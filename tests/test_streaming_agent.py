"""Automated tests for Workstream C — Real-time SSE Streaming Agent & Cooperative Cancellation.

Verifies:
1. All 99 registered tools have human-friendly labels + icon tags (plus unmapped fallback).
2. Versioned SSE event schema (`v=1`, `run_started`, `step_started`, `step_finished`, `token`,
   `run_finished`, `run_cancelled`, `error`) over real localhost HTTP/SSE.
3. First `step_started` event arrives < 500 ms after agent selects a tool.
4. 10-run cooperative cancellation test: `POST /runs/{id}/cancel` halts BEFORE the next tool call
   10/10 times with ZERO zombie runs left active on the server.
"""

from __future__ import annotations

import asyncio
import http.client
import json
import threading
import time
import unittest
from http.server import ThreadingHTTPServer
from types import SimpleNamespace
from typing import Any
from unittest.mock import patch

import tools
from brain import agent as brain_agent
from services import agent_bridge
from services.tool_labels import TOOL_LABELS, short_tool_summary, tool_label_and_icon
from tools.base import REGISTRY


def _start_ephemeral_bridge() -> tuple[ThreadingHTTPServer, int]:
    agent_bridge._ensure_loop()
    srv = ThreadingHTTPServer(("127.0.0.1", 0), agent_bridge._Handler)
    srv.daemon_threads = True
    port = srv.server_address[1]
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv, port


def _http_json(port: int, method: str, path: str, body: dict[str, Any] | None = None) -> tuple[int, dict[str, Any]]:
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=10)
    raw = json.dumps(body).encode("utf-8") if body is not None else None
    headers = {"Authorization": f"Bearer {agent_bridge.get_bridge_token()}"}
    if raw is not None:
        headers["Content-Type"] = "application/json"
    conn.request(method, path, body=raw, headers=headers)
    resp = conn.getresponse()
    data = json.loads(resp.read().decode("utf-8"))
    code = resp.status
    conn.close()
    return code, data


def _read_sse_events(
    port: int,
    run_id: str,
    on_event: Any = None,
) -> list[dict[str, Any]]:
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=15)
    conn.request(
        "GET",
        f"/runs/{run_id}/events",
        headers={
            "Accept": "text/event-stream",
            "Authorization": f"Bearer {agent_bridge.get_bridge_token()}",
        },
    )
    resp = conn.getresponse()
    assert resp.status == 200, f"Expected 200 SSE, got {resp.status}"
    events: list[dict[str, Any]] = []
    while True:
        line_bytes = resp.readline()
        if not line_bytes:
            break
        line = line_bytes.decode("utf-8", errors="replace").strip()
        if line.startswith("data:"):
            ev = json.loads(line[5:].strip())
            events.append(ev)
            if on_event is not None:
                on_event(ev)
            if ev.get("type") in ("run_finished", "run_cancelled", "error"):
                break
    conn.close()
    return events


class TestWorkstreamCStreamingAgent(unittest.TestCase):
    def test_all_registered_tools_have_friendly_labels(self) -> None:
        missing = sorted(set(REGISTRY.keys()) - set(TOOL_LABELS.keys()))
        self.assertEqual(missing, [], f"Unmapped tools in TOOL_LABELS: {missing}")
        self.assertGreaterEqual(len(REGISTRY), 90)
        lbl, icn = tool_label_and_icon("unmapped_custom_tool")
        self.assertEqual(lbl, "Running unmapped custom tool…")
        self.assertEqual(icn, "spark")
        self.assertEqual(tool_label_and_icon("gmail_search")[0], "Checking Gmail…")
        self.assertIn("Spotify", tool_label_and_icon("spotify_play")[0])
        self.assertEqual(short_tool_summary("Line 1\nLine 2"), "Line 1")

    def test_sse_stream_schema_and_first_step_latency(self) -> None:
        srv, port = _start_ephemeral_bridge()
        try:
            call_count = 0
            tool_picked_at: list[float] = []
            first_step_seen_at: list[float] = []

            async def fake_chat(messages: list[dict[str, Any]], **kwargs: Any) -> Any:
                nonlocal call_count
                call_count += 1
                if call_count == 1:
                    tool_picked_at.append(time.perf_counter())
                    return SimpleNamespace(
                        text="",
                        function_calls=[
                            SimpleNamespace(id="call_1", name="gmail_search", args={"query": "in:inbox"})
                        ],
                    )
                return SimpleNamespace(text="You have 2 unread emails, Sir.", function_calls=[])

            async def fake_run_tool(ctx: Any, name: str, args: dict[str, Any]) -> str:
                await asyncio.sleep(0.05)
                return "2 unread messages found"

            with (
                patch.object(brain_agent, "chat", side_effect=fake_chat),
                patch.object(tools, "run_tool", side_effect=fake_run_tool),
                patch.object(brain_agent.db, "append_history_messages"),
            ):
                code, created = _http_json(port, "POST", "/runs", {"prompt": "check my gmail"})
                self.assertEqual(code, 202)
                run_id = created["run_id"]

                def _watch(ev: dict[str, Any]) -> None:
                    if ev.get("type") == "step_started" and not first_step_seen_at:
                        first_step_seen_at.append(time.perf_counter())

                events = _read_sse_events(port, run_id, on_event=_watch)

            types = [e["type"] for e in events]
            self.assertEqual(types[0], "run_started")
            self.assertIn("step_started", types)
            self.assertIn("step_finished", types)
            self.assertIn("token", types)
            self.assertEqual(types[-1], "run_finished")
            for e in events:
                self.assertEqual(e.get("v"), 1)
                self.assertEqual(e.get("run_id"), run_id)

            step_ev = next(e for e in events if e["type"] == "step_started")
            self.assertEqual(step_ev["tool"], "gmail_search")
            self.assertEqual(step_ev["label"], "Checking Gmail…")

            fin_ev = next(e for e in events if e["type"] == "run_finished")
            self.assertEqual(fin_ev["final_text"], "You have 2 unread emails, Sir.")
            streamed = "".join(e["text"] for e in events if e["type"] == "token")
            self.assertEqual(streamed, fin_ev["final_text"])

            self.assertTrue(tool_picked_at and first_step_seen_at)
            latency_ms = (first_step_seen_at[0] - tool_picked_at[0]) * 1000.0
            self.assertLess(latency_ms, 500.0, f"First step_started took {latency_ms:.1f}ms (>= 500ms)")

            _, status = _http_json(port, "GET", "/runs")
            self.assertEqual(status["active_runs"], 0)
        finally:
            srv.shutdown()
            srv.server_close()

    def test_ten_run_cooperative_cancellation_stops_before_next_tool(self) -> None:
        """Acceptance criterion: Stop halts before the next tool call 10/10 times with 0 zombie runs."""
        srv, port = _start_ephemeral_bridge()
        try:
            for trial in range(10):
                executed_tools: list[str] = []
                llm_step = 0

                async def fake_chat(messages: list[dict[str, Any]], **kwargs: Any) -> Any:
                    nonlocal llm_step
                    llm_step += 1
                    tool_name = "gmail_search" if llm_step == 1 else "spotify_play"
                    return SimpleNamespace(
                        text="",
                        function_calls=[
                            SimpleNamespace(id=f"c_{trial}_{llm_step}", name=tool_name, args={})
                        ],
                    )

                async def fake_run_tool(ctx: Any, name: str, args: dict[str, Any]) -> str:
                    executed_tools.append(name)
                    # Simulate a slow first step so Cancel arrives during tool #1
                    await asyncio.sleep(0.35)
                    return f"ok:{name}"

                with (
                    patch.object(brain_agent, "chat", side_effect=fake_chat),
                    patch.object(tools, "run_tool", side_effect=fake_run_tool),
                    patch.object(brain_agent.db, "append_history_messages"),
                ):
                    code, created = _http_json(port, "POST", "/runs", {"prompt": f"multi-step trial {trial}"})
                    self.assertEqual(code, 202)
                    run_id = created["run_id"]
                    cancel_sent = False

                    def _cancel_on_first_step(ev: dict[str, Any]) -> None:
                        nonlocal cancel_sent
                        if ev.get("type") == "step_started" and not cancel_sent:
                            cancel_sent = True
                            c_code, c_res = _http_json(port, "POST", f"/runs/{run_id}/cancel", {})
                            self.assertEqual(c_code, 200)
                            self.assertTrue(c_res["ok"])

                    events = _read_sse_events(port, run_id, on_event=_cancel_on_first_step)

                self.assertTrue(cancel_sent, f"Trial {trial}: never received step_started")
                self.assertEqual(events[-1]["type"], "run_cancelled", f"Trial {trial}: events={events}")
                # Tool #2 (spotify_play) MUST NEVER have executed!
                self.assertNotIn("spotify_play", executed_tools, f"Trial {trial}: next tool leaked after cancel!")

            # Verify ZERO zombie runs left active on server
            time.sleep(0.05)
            _, status = _http_json(port, "GET", "/runs")
            self.assertEqual(status["active_runs"], 0, f"Zombie runs left active: {status}")
        finally:
            srv.shutdown()
            srv.server_close()


if __name__ == "__main__":
    unittest.main(verbosity=2)

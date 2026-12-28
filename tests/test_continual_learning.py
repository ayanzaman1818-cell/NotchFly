"""Unit tests for JARVIS's silent continual learning engine (memory, reflection, ToS-safe SFT)."""

from __future__ import annotations

import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from database.repository import DatabaseRepository
from services import learner, learning_memory


class ContinualLearningTests(unittest.IsolatedAsyncioTestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.tmp_dir = Path(self._tmp.name)
        self.repo = DatabaseRepository(self.tmp_dir / "test_jarvis.db")
        self.repo.init()
        self.uid = 12345

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def test_secret_scrubber_redacts_keys_cards_and_passwords(self) -> None:
        raw = "My key is AIzaSyD-1234567890abcdefghijklmnop and password=SuperSecret99"
        cleaned = learning_memory.scrub_secrets(raw)
        self.assertNotIn("AIzaSyD", cleaned)
        self.assertNotIn("SuperSecret99", cleaned)
        self.assertIn("[REDACTED_GEMINI_KEY]", cleaned)
        self.assertIn("password=[REDACTED]", cleaned)

    def test_upsert_deduplicates_and_hybrid_recall_reinforces(self) -> None:
        with patch.object(learning_memory, "db", self.repo), patch.object(
            learning_memory, "compute_embedding_write_time", return_value=None
        ), patch.object(learning_memory, "_try_local_embedding", return_value=[]):
            id1, upd1 = learning_memory.upsert_learned_item(
                kind="rule",
                title="Prefer Spotify for music",
                content="Always use spotify_play instead of opening Chrome when user asks for music.",
                tags="music,spotify,rule",
                confidence=0.95,
                user_id=self.uid,
            )
            self.assertFalse(upd1)
            # Updating same title supersedes old item cleanly
            id2, upd2 = learning_memory.upsert_learned_item(
                kind="rule",
                title="Prefer Spotify for music",
                content="Always call spotify_play for any song request and keep replies brief.",
                tags="music,spotify,rule",
                confidence=0.98,
                user_id=self.uid,
            )
            self.assertTrue(upd2)
            self.assertNotEqual(id1, id2)

            active = self.repo.list_learned_items(kind="rule", user_id=self.uid)
            self.assertEqual(len(active), 1)
            self.assertEqual(active[0]["id"], id2)

            # Hybrid recall finds it and increments access_count
            ctx = learning_memory.format_learned_context("play some music please", user_id=self.uid)
            self.assertIn("Prefer Spotify for music", ctx)
            after = self.repo.list_learned_items(kind="rule", user_id=self.uid)
            self.assertEqual(after[0]["access_count"], 1)

    def test_tos_safe_sft_curator_excludes_gemini_and_keeps_local_only(self) -> None:
        sft_file = self.tmp_dir / "auto_curated_sft.jsonl"
        rows = [
            (1, self.uid, {"role": "user", "content": "What is my PC RAM usage right now?"}, "2026-12-27T01:00:00Z"),
            (
                2,
                self.uid,
                {
                    "role": "assistant",
                    "content": "Sir, RAM is at 62% with Chrome leading usage.",
                    "_source_model": "local:jarvis-qwen3-4b",
                },
                "2026-12-27T01:00:01Z",
            ),
            # Cloud Gemini response MUST NEVER be exported to SFT!
            (3, self.uid, {"role": "user", "content": "Describe what is on my screen right now."}, "2026-12-27T01:01:00Z"),
            (
                4,
                self.uid,
                {
                    "role": "assistant",
                    "content": "Sir, you are viewing a Razer headset page on Tech Land BD.",
                    "_source_model": "gemini-3.5-flash-lite",
                },
                "2026-12-27T01:01:02Z",
            ),
            # Untagged response (e.g. legacy Gemini turn) MUST ALSO be excluded!
            (5, self.uid, {"role": "user", "content": "Summarize the latest AI news today."}, "2026-12-27T01:02:00Z"),
            (
                6,
                self.uid,
                {"role": "assistant", "content": "Here are the top AI headlines, Sir."},
                "2026-12-27T01:02:02Z",
            ),
        ]
        with patch.object(learner, "db", self.repo):
            added = learner.curate_local_sft_examples(rows, user_id=self.uid, output_path=sft_file)
            self.assertEqual(added, 1)
            # Second run with identical rows deduplicates to 0
            added_again = learner.curate_local_sft_examples(rows, user_id=self.uid, output_path=sft_file)
            self.assertEqual(added_again, 0)

        lines = sft_file.read_text(encoding="utf-8").strip().splitlines()
        self.assertEqual(len(lines), 1)
        rec = json.loads(lines[0])
        self.assertEqual(rec["source_model"], "local:jarvis-qwen3-4b")
        self.assertIn("RAM is at 62%", rec["messages"][1]["content"])

    async def test_nightly_reflection_extracts_memory_and_advances_cursor(self) -> None:
        self.repo.append_history_messages(
            self.uid,
            [
                {"role": "user", "content": "I am building a Rust + C++20 Dynamic Island notch for Windows."},
                {
                    "role": "assistant",
                    "content": "Understood, Sir. I will remember your native Rust notch project.",
                    "_source_model": "local:jarvis-qwen3-4b",
                },
                {"role": "user", "content": "Never pop a notification toast when you reply, morph the notch instead."},
                {
                    "role": "assistant",
                    "content": "Noted, Sir. Inline morphed text box only.",
                    "_source_model": "local:jarvis-qwen3-4b",
                },
            ],
            user_id=self.uid,
        )
        fake_extracted = {
            "facts": [
                {
                    "title": "Native Rust Notch Project",
                    "content": "User is building a Rust + C++20 Dynamic Island notch overlay for Windows.",
                    "tags": "project,rust",
                    "confidence": 0.92,
                }
            ],
            "rules": [
                {
                    "title": "Inline Notch Replies Only",
                    "content": "Never show toast notifications for chat replies; display inline inside the morphed notch.",
                    "tags": "rule,ui",
                    "confidence": 0.95,
                }
            ],
            "playbooks": [
                {
                    "title": "Screen Click Workflow",
                    "content": "Use desktop_ui_tree first, fall back to see_screen, then call desktop_click.",
                    "tags": "playbook,desktop",
                    "confidence": 0.9,
                }
            ],
            "episode": "Worked on continual learning architecture and native Windows notch polish.",
        }
        sft_file = self.tmp_dir / "nightly_sft.jsonl"
        with patch.object(learner, "db", self.repo), patch.object(
            learning_memory, "db", self.repo
        ), patch.object(
            learning_memory, "compute_embedding_write_time", return_value=None
        ), patch.object(
            learner, "_call_gemini_json_sync", return_value=fake_extracted
        ), patch.object(
            learner, "SFT_OUTPUT_PATH", sft_file
        ):
            res = await learner.run_nightly_reflection(user_id=self.uid)
            self.assertEqual(res["added"], 4)
            self.assertEqual(res["sft_added"], 2)

            # Re-running immediately processes 0 new rows because cursor advanced
            res2 = await learner.run_nightly_reflection(user_id=self.uid)
            self.assertEqual(res2["added"], 0)
            self.assertEqual(res2["sft_added"], 0)


if __name__ == "__main__":
    unittest.main()

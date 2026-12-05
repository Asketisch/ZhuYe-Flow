#!/usr/bin/env python3
"""针对 `tests/e2e/fake_llm_server.py` 多协议伪装 LLM 服务的自测单元测试。"""

from __future__ import annotations

import json
import sys
import threading
import unittest
import urllib.request
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fake_llm_server as fls  # noqa: E402


class FakeLlmServerTests(unittest.TestCase):
    def setUp(self) -> None:
        self.engine = fls.ScenarioEngine()
        self.srv = fls.FakeLlmServer("127.0.0.1", 0, self.engine)
        self.port = self.srv.server_address[1]
        self.base = f"http://127.0.0.1:{self.port}"
        self.th = threading.Thread(target=self.srv.serve_forever, daemon=True)
        self.th.start()

    def tearDown(self) -> None:
        self.srv.shutdown()
        self.srv.server_close()
        self.th.join(timeout=2)

    def _post(self, path: str, body: dict) -> tuple[int, bytes, str]:
        data = json.dumps(body).encode("utf-8")
        req = urllib.request.Request(
            f"{self.base}{path}",
            data=data,
            headers={"Content-Type": "application/json"},
            method="POST",
        )
        with urllib.request.urlopen(req, timeout=5) as resp:
            return resp.status, resp.read(), resp.headers.get("Content-Type", "")

    def _get(self, path: str) -> dict:
        with urllib.request.urlopen(f"{self.base}{path}", timeout=5) as resp:
            return json.loads(resp.read().decode("utf-8"))

    def test_openai_sse_multi_turn_tool_loop_and_inspection(self) -> None:
        status, _, _ = self._post(
            "/_mock/scenario",
            {
                "mode": "replace",
                "rules": [
                    {
                        "id": "write-and-gate",
                        "match_contains": ["CREATE_NOTE"],
                        "steps": [
                            {
                                "thinking": "Step 1: write report file",
                                "tool_calls": [
                                    {
                                        "id": "call_w1",
                                        "name": "write",
                                        "arguments": {"path": "note.txt", "content": "hello fake llm\n"},
                                    }
                                ],
                            },
                            {
                                "tool_calls": [
                                    {
                                        "id": "call_g1",
                                        "name": "submit_gate_result",
                                        "arguments": {"decision": "pass", "reason": "All good"},
                                    }
                                ]
                            },
                            {"text": "Multi-turn workflow complete."},
                        ],
                    }
                ],
            },
        )
        self.assertEqual(status, 200)

        # Turn 0 -> tool call write
        st0, raw0, ctype0 = self._post(
            "/v1/chat/completions",
            {
                "model": "fake-gpt-4o",
                "stream": True,
                "messages": [{"role": "user", "content": "Please CREATE_NOTE now"}],
            },
        )
        self.assertEqual(st0, 200)
        self.assertIn("text/event-stream", ctype0)
        txt0 = raw0.decode("utf-8")
        self.assertIn("reasoning_content", txt0)
        self.assertIn('"name": "write"', txt0)
        self.assertIn("[DONE]", txt0)

        # Turn 1 (with tool result) -> submit_gate_result
        _, raw1, _ = self._post(
            "/v1/chat/completions",
            {
                "model": "fake-gpt-4o",
                "stream": False,
                "messages": [
                    {"role": "user", "content": "Please CREATE_NOTE now"},
                    {"role": "assistant", "tool_calls": [{"id": "call_w1", "type": "function", "function": {"name": "write", "arguments": "{}"}}]},
                    {"role": "tool", "tool_call_id": "call_w1", "content": "ok"},
                ],
            },
        )
        body1 = json.loads(raw1.decode("utf-8"))
        self.assertEqual(body1["choices"][0]["message"]["tool_calls"][0]["function"]["name"], "submit_gate_result")

        # Turn 2 -> final text
        _, raw2, _ = self._post(
            "/v1/chat/completions",
            {
                "model": "fake-gpt-4o",
                "stream": False,
                "messages": [
                    {"role": "user", "content": "Please CREATE_NOTE now"},
                    {"role": "assistant", "tool_calls": [{"id": "call_w1", "type": "function", "function": {"name": "write", "arguments": "{}"}}]},
                    {"role": "tool", "tool_call_id": "call_w1", "content": "ok"},
                    {"role": "assistant", "tool_calls": [{"id": "call_g1", "type": "function", "function": {"name": "submit_gate_result", "arguments": "{}"}}]},
                    {"role": "tool", "tool_call_id": "call_g1", "content": "recorded"},
                ],
            },
        )
        body2 = json.loads(raw2.decode("utf-8"))
        self.assertEqual(body2["choices"][0]["message"]["content"], "Multi-turn workflow complete.")

        reqs = self._get("/_mock/requests")
        self.assertEqual(reqs["total"], 3)
        self.assertEqual([r["tool_round"] for r in reqs["requests"]], [0, 1, 2])

    def test_max_executions_rule_exhaustion_falls_back(self) -> None:
        self._post(
            "/_mock/scenario",
            {
                "mode": "replace",
                "rules": [
                    {
                        "id": "first-rework",
                        "priority": 20,
                        "max_executions": 1,
                        "match_contains": ["REWORK_TOKEN"],
                        "steps": [{"text": "FIRST_REWORK"}],
                    },
                    {
                        "id": "second-pass",
                        "priority": 10,
                        "match_contains": ["REWORK_TOKEN"],
                        "steps": [{"text": "SECOND_PASS"}],
                    },
                ],
            },
        )
        _, raw1, _ = self._post(
            "/v1/chat/completions",
            {"model": "fake", "stream": False, "messages": [{"role": "user", "content": "REWORK_TOKEN"}]},
        )
        _, raw2, _ = self._post(
            "/v1/chat/completions",
            {"model": "fake", "stream": False, "messages": [{"role": "user", "content": "REWORK_TOKEN"}]},
        )
        self.assertEqual(json.loads(raw1)["choices"][0]["message"]["content"], "FIRST_REWORK")
        self.assertEqual(json.loads(raw2)["choices"][0]["message"]["content"], "SECOND_PASS")

    def test_synthetic_system_reminder_user_message_does_not_reset_tool_round(self) -> None:
        self._post(
            "/_mock/scenario",
            {
                "mode": "replace",
                "rules": [
                    {
                        "id": "rem-rule",
                        "match_contains": ["REAL_USER_PROMPT"],
                        "steps": [
                            {"text": "turn-0"},
                            {"text": "turn-1-after-reminder"},
                        ],
                    }
                ],
            },
        )
        _, raw, _ = self._post(
            "/v1/chat/completions",
            {
                "model": "fake",
                "stream": False,
                "messages": [
                    {"role": "user", "content": "REAL_USER_PROMPT"},
                    {"role": "assistant", "tool_calls": [{"id": "c1", "type": "function", "function": {"name": "write", "arguments": "{}"}}]},
                    {"role": "tool", "tool_call_id": "c1", "content": "tool_output_xyz"},
                    {"role": "user", "content": "<system-reminder>\nprovenance note\n</system-reminder>"},
                ],
            },
        )
        self.assertEqual(json.loads(raw)["choices"][0]["message"]["content"], "turn-1-after-reminder")
        reqs = self._get("/_mock/requests")["requests"]
        self.assertEqual(reqs[0]["tool_round"], 1)
        self.assertEqual(reqs[0]["last_user_text"], "REAL_USER_PROMPT")
        self.assertEqual(reqs[0]["latest_tool_result"], "tool_output_xyz")

    def test_anthropic_ollama_and_responses_endpoints(self) -> None:
        _, raw_ant, ctype_ant = self._post(
            "/v1/messages",
            {"model": "fake-claude", "stream": True, "messages": [{"role": "user", "content": "Hi Claude"}]},
        )
        self.assertIn("text/event-stream", ctype_ant)
        self.assertIn("event: message_stop", raw_ant.decode("utf-8"))

        _, raw_ol, ctype_ol = self._post(
            "/api/chat",
            {"model": "fake-ollama", "stream": True, "messages": [{"role": "user", "content": "Hi Ollama"}]},
        )
        self.assertIn("ndjson", ctype_ol)
        self.assertIn('"done": true', raw_ol.decode("utf-8"))

        _, raw_resp, ctype_resp = self._post(
            "/v1/responses",
            {"model": "fake-gpt-4o", "stream": True, "input": [{"role": "user", "content": "Hi Resp"}]},
        )
        self.assertIn("text/event-stream", ctype_resp)
        self.assertIn("event: response.completed", raw_resp.decode("utf-8"))


if __name__ == "__main__":
    unittest.main()

"""HTTP / SSE / WebSocket 轻量客户端与端到端断言工具（纯 Python 标准库）。"""

from __future__ import annotations

import base64
import hashlib
import http.client
import json
import os
import socket
import struct
import threading
import urllib.error
import urllib.parse
import urllib.request
from typing import Any


class E2EFailure(AssertionError):
    """端到端断言失败异常。"""


def pretty(data: Any, limit: int = 1000) -> str:
    """将响应或诊断对象裁剪为易读的单行 JSON/repr 字符串。"""
    try:
        return json.dumps(data, ensure_ascii=False)[:limit]
    except Exception:  # noqa: BLE001
        return repr(data)[:limit]


class ApiClient:
    """轻量 HTTP JSON / 文本 / 二进制客户端。"""

    def __init__(self, base_url: str) -> None:
        self.base = base_url.rstrip("/")

    def raw(
        self,
        method: str,
        path: str,
        body: Any = None,
        token: str | None = None,
        headers: dict[str, str] | None = None,
        expected: int | tuple[int, ...] = (200, 201),
        timeout: float = 30.0,
    ) -> tuple[int, bytes, dict[str, str]]:
        url = path if path.startswith("http") else f"{self.base}{path}"
        hdrs = dict(headers or {})
        data: bytes | None = None
        if body is not None:
            if isinstance(body, (bytes, bytearray)):
                data = bytes(body)
            elif isinstance(body, str):
                data = body.encode("utf-8")
            else:
                data = json.dumps(body, ensure_ascii=False).encode("utf-8")
                hdrs.setdefault("Content-Type", "application/json")
        if token:
            hdrs["Authorization"] = f"Bearer {token}"

        req = urllib.request.Request(url, data=data, headers=hdrs, method=method.upper())
        try:
            with urllib.request.urlopen(req, timeout=timeout) as resp:
                status = resp.status
                raw_bytes = resp.read()
                resp_hdrs = {k.lower(): v for k, v in resp.headers.items()}
        except urllib.error.HTTPError as err:
            status = err.code
            raw_bytes = err.read()
            resp_hdrs = {k.lower(): v for k, v in err.headers.items()}
        except Exception as exc:  # noqa: BLE001
            raise E2EFailure(f"{method} {url} 请求异常: {exc}") from exc

        exp_tuple = (expected,) if isinstance(expected, int) else expected
        if status not in exp_tuple:
            txt = raw_bytes.decode("utf-8", errors="replace")
            raise E2EFailure(
                f"{method} {url} 期望状态码 {exp_tuple}，实际 {status}: {txt[:800]}"
            )
        return status, raw_bytes, resp_hdrs

    def json(
        self,
        method: str,
        path: str,
        body: Any = None,
        token: str | None = None,
        headers: dict[str, str] | None = None,
        expected: int | tuple[int, ...] = 200,
        timeout: float = 30.0,
    ) -> Any:
        _, raw, _ = self.raw(
            method,
            path,
            body=body,
            token=token,
            headers=headers,
            expected=expected,
            timeout=timeout,
        )
        return json.loads(raw.decode("utf-8"))


class SseCollector:
    """后台线程订阅 SSE 事件流，验证实时推进事件而不依赖轮询假象。"""

    def __init__(self, url: str, token: str) -> None:
        self.url = url
        self.token = token
        self.events: list[dict[str, Any]] = []
        self._stop = threading.Event()
        self._error: str | None = None
        self._thread = threading.Thread(target=self._run, daemon=True)

    def start(self) -> None:
        self._thread.start()

    def stop(self) -> None:
        self._stop.set()
        self._thread.join(timeout=3.0)

    def _run(self) -> None:
        parsed = urllib.parse.urlparse(self.url)
        conn_cls = (
            http.client.HTTPSConnection
            if parsed.scheme == "https"
            else http.client.HTTPConnection
        )
        path = parsed.path + (f"?{parsed.query}" if parsed.query else "")
        conn = conn_cls(parsed.hostname, parsed.port, timeout=15)
        try:
            conn.request(
                "GET",
                path,
                headers={
                    "Authorization": f"Bearer {self.token}",
                    "Accept": "text/event-stream",
                },
            )
            resp = conn.getresponse()
            if resp.status != 200:
                self._error = f"SSE status {resp.status}"
                return
            event_name = ""
            data_lines: list[str] = []
            while not self._stop.is_set():
                line_bytes = resp.fp.readline()
                if not line_bytes:
                    break
                line = line_bytes.decode("utf-8", errors="replace").rstrip("\r\n")
                if line == "":
                    if data_lines:
                        raw_data = "\n".join(data_lines)
                        try:
                            payload = json.loads(raw_data)
                        except json.JSONDecodeError:
                            payload = raw_data
                        self.events.append({"event": event_name or "message", "data": payload})
                        event_name = ""
                        data_lines.clear()
                elif line.startswith("event:"):
                    event_name = line[6:].strip()
                elif line.startswith("data:"):
                    data_lines.append(line[5:].strip())
        except Exception as exc:  # noqa: BLE001
            if not self._stop.is_set():
                self._error = str(exc)
        finally:
            conn.close()


class WsEventClient:
    """纯标准库 RFC 6455 轻量 WebSocket 客户端（用于验证 Run 事件实时流与游标重置）。"""

    _GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"

    def __init__(self, url: str, token: str, timeout: float = 10.0) -> None:
        self.url = url
        self.token = token
        self.timeout = timeout
        self._sock: socket.socket | None = None
        self._buf = bytearray()

    def connect(self) -> None:
        parsed = urllib.parse.urlparse(self.url)
        host = parsed.hostname or "127.0.0.1"
        port = parsed.port or (443 if parsed.scheme == "wss" else 80)
        path = parsed.path + (f"?{parsed.query}" if parsed.query else "")

        sock = socket.create_connection((host, port), timeout=self.timeout)
        sock.settimeout(self.timeout)
        key = base64.b64encode(os.urandom(16)).decode("ascii")
        req = (
            f"GET {path} HTTP/1.1\r\n"
            f"Host: {host}:{port}\r\n"
            "Upgrade: websocket\r\n"
            "Connection: Upgrade\r\n"
            f"Sec-WebSocket-Key: {key}\r\n"
            "Sec-WebSocket-Version: 13\r\n"
            f"Authorization: Bearer {self.token}\r\n"
            "\r\n"
        )
        sock.sendall(req.encode("ascii"))

        while b"\r\n\r\n" not in self._buf:
            chunk = sock.recv(4096)
            if not chunk:
                sock.close()
                raise E2EFailure(f"WebSocket 握手连接意外关闭: {self.url}")
            self._buf.extend(chunk)

        head_end = self._buf.index(b"\r\n\r\n") + 4
        raw_head = bytes(self._buf[:head_end]).decode("latin1")
        del self._buf[:head_end]

        lines = raw_head.split("\r\n")
        if " 101 " not in lines[0]:
            sock.close()
            raise E2EFailure(f"WebSocket 握手失败: {lines[0]} ({raw_head[:300]})")

        expected_accept = base64.b64encode(
            hashlib.sha1((key + self._GUID).encode("ascii")).digest()
        ).decode("ascii")
        headers = {}
        for line in lines[1:]:
            if ":" in line:
                k, v = line.split(":", 1)
                headers[k.strip().lower()] = v.strip()
        if headers.get("sec-websocket-accept") != expected_accept:
            sock.close()
            raise E2EFailure("WebSocket Sec-WebSocket-Accept 校验不匹配")
        self._sock = sock

    def _recv_exact(self, n: int) -> bytes:
        assert self._sock is not None, "WebSocket 尚未连接"
        while len(self._buf) < n:
            chunk = self._sock.recv(4096)
            if not chunk:
                raise EOFError("WebSocket 连接已关闭")
            self._buf.extend(chunk)
        out = bytes(self._buf[:n])
        del self._buf[:n]
        return out

    def _send_frame(self, opcode: int, payload: bytes) -> None:
        assert self._sock is not None, "WebSocket 尚未连接"
        mask = os.urandom(4)
        header = bytearray([0x80 | (opcode & 0x0F)])
        length = len(payload)
        if length < 126:
            header.append(0x80 | length)
        elif length < 65536:
            header.append(0x80 | 126)
            header.extend(struct.pack("!H", length))
        else:
            header.append(0x80 | 127)
            header.extend(struct.pack("!Q", length))
        masked = bytes(b ^ mask[i % 4] for i, b in enumerate(payload))
        self._sock.sendall(bytes(header) + mask + masked)

    def send_json(self, obj: Any) -> None:
        self._send_frame(0x1, json.dumps(obj, ensure_ascii=False).encode("utf-8"))

    def recv_json(self, timeout: float = 5.0) -> dict[str, Any] | None:
        assert self._sock is not None, "WebSocket 尚未连接"
        self._sock.settimeout(timeout)
        fragments = bytearray()
        try:
            while True:
                b0, b1 = self._recv_exact(2)
                fin = (b0 & 0x80) != 0
                opcode = b0 & 0x0F
                masked = (b1 & 0x80) != 0
                length = b1 & 0x7F
                if length == 126:
                    length = struct.unpack("!H", self._recv_exact(2))[0]
                elif length == 127:
                    length = struct.unpack("!Q", self._recv_exact(8))[0]
                mask = self._recv_exact(4) if masked else b""
                data = self._recv_exact(length)
                if masked:
                    data = bytes(b ^ mask[i % 4] for i, b in enumerate(data))

                if opcode == 0x8:  # Close
                    return None
                if opcode == 0x9:  # Ping -> Pong
                    self._send_frame(0xA, data)
                    continue
                if opcode == 0xA:  # Pong
                    continue
                if opcode in (0x0, 0x1, 0x2):
                    fragments.extend(data)
                    if fin:
                        return json.loads(fragments.decode("utf-8"))
        except (TimeoutError, socket.timeout, EOFError, ConnectionResetError, BrokenPipeError):
            return None

    def close(self) -> None:
        if self._sock is not None:
            try:
                self._send_frame(0x8, b"")
            except OSError:
                pass
            try:
                self._sock.close()
            except OSError:
                pass
            self._sock = None

    def __enter__(self) -> WsEventClient:
        self.connect()
        return self

    def __exit__(self, *_: object) -> None:
        self.close()

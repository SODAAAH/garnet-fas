from __future__ import annotations

import json
import socket
from typing import Any, Dict, Optional


class DaemonIpcError(RuntimeError):
    pass


class GarnetDaemonClient:
    """Authenticated JSON-Lines client talking to garnet-fasd via ADB-forwarded 127.0.0.1:47621."""

    def __init__(self, host: str = "127.0.0.1", port: int = 47621, timeout_sec: float = 3.0) -> None:
        self.host = host
        self.port = port
        self.timeout_sec = timeout_sec
        self._sock: Optional[socket.socket] = None
        self._rfile = None
        self._token: Optional[str] = None

    def set_token(self, token: str) -> None:
        self._token = token.strip()

    @property
    def connected(self) -> bool:
        return self._sock is not None

    def close(self) -> None:
        try:
            if self._rfile is not None:
                self._rfile.close()
        except OSError:
            pass
        try:
            if self._sock is not None:
                self._sock.close()
        except OSError:
            pass
        self._rfile = None
        self._sock = None

    def connect(self, token: Optional[str] = None) -> int:
        if token is not None:
            self._token = token.strip()
        if not self._token:
            raise DaemonIpcError("IPC handshake token is required")

        self.close()
        sock = socket.create_connection((self.host, self.port), timeout=self.timeout_sec)
        sock.settimeout(self.timeout_sec)
        self._sock = sock
        self._rfile = sock.makefile("r", encoding="utf-8", errors="replace")

        auth_resp = self._send_raw({"cmd": "auth", "token": self._token})
        if auth_resp.get("status") != "ok":
            self.close()
            raise DaemonIpcError(auth_resp.get("message", "Authentication rejected"))

        ping_resp = self._send_raw({"cmd": "ping", "client_protocol": 1})
        if ping_resp.get("status") != "ok":
            self.close()
            raise DaemonIpcError(ping_resp.get("message", "Protocol mismatch"))
        return int(ping_resp.get("protocol_version", 1))

    def request(self, payload: Dict[str, Any]) -> Dict[str, Any]:
        if self._sock is None:
            self.connect()
        try:
            resp = self._send_raw(payload)
        except OSError as exc:
            self.close()
            raise DaemonIpcError(f"IPC connection lost: {exc}") from exc
        if resp.get("status") != "ok":
            raise DaemonIpcError(f"{resp.get('code', 'err')}: {resp.get('message', 'unknown')}")
        return resp

    def get_snapshot(self) -> Dict[str, Any]:
        return self.request({"cmd": "get_snapshot"})["snapshot"]

    def get_logs(self, limit: int = 150) -> list[str]:
        return self.request({"cmd": "get_logs", "limit": limit}).get("logs", [])

    def get_hardware_report(self) -> Dict[str, Any]:
        return self.request({"cmd": "get_hardware_report"}).get("hardware", {})

    def set_operating_mode(self, mode: str) -> str:
        return str(self.request({"cmd": "set_operating_mode", "mode": mode}).get("message", "ok"))

    def set_profile(self, profile: str) -> str:
        return str(self.request({"cmd": "set_profile", "profile": profile}).get("message", "ok"))

    def _send_raw(self, payload: Dict[str, Any]) -> Dict[str, Any]:
        if self._sock is None or self._rfile is None:
            raise DaemonIpcError("Socket not connected")
        raw = (json.dumps(payload) + "\n").encode("utf-8")
        self._sock.sendall(raw)
        line = self._rfile.readline(65536)
        if not line:
            raise DaemonIpcError("Daemon closed IPC socket")
        return json.loads(line)

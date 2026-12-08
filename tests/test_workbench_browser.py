"""Native `fy serve` HTTP + optional headless Chromium CDP regression tests."""
from __future__ import annotations

import base64
import json
import os
from pathlib import Path
import shutil
import socket
import struct
import subprocess
import tempfile
import time
import unittest
import urllib.error
import urllib.parse
import urllib.request

REPO_ROOT = Path(__file__).resolve().parents[1]


def _free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def _find_fy_bin() -> Path | None:
    env_bin = os.environ.get("FYLITE_FY_BIN", "").strip()
    if env_bin and Path(env_bin).is_file():
        return Path(env_bin)
    for cand in (REPO_ROOT / "target/release/fy", REPO_ROOT / "target/debug/fy"):
        if cand.is_file() and os.access(cand, os.X_OK):
            return cand
    found = shutil.which("fy")
    return Path(found) if found else None


def _find_chromium() -> Path | None:
    env_browser = os.environ.get("FYLITE_BROWSER", "").strip()
    if env_browser and Path(env_browser).is_file():
        return Path(env_browser)
    cache_root = Path.home() / ".cache" / "ms-playwright"
    if cache_root.is_dir():
        for pattern in (
            "chromium_headless_shell-*/chrome-headless-shell-linux64/chrome-headless-shell",
            "chromium_headless_shell-*/chrome-linux64/headless_shell",
            "chromium-*/chrome-linux64/chrome",
        ):
            matches = sorted(cache_root.glob(pattern))
            if matches:
                return matches[-1]
    for name in ("chromium", "chromium-browser", "google-chrome"):
        found = shutil.which(name)
        if found:
            return Path(found)
    return None


class _CdpClient:
    """Minimal stdlib Chrome DevTools Protocol client."""

    def __init__(self, ws_url: str) -> None:
        parsed = urllib.parse.urlparse(ws_url)
        self.sock = socket.create_connection((parsed.hostname or "127.0.0.1", parsed.port or 0))
        self.sock.settimeout(20)
        key = base64.b64encode(os.urandom(16)).decode()
        self.sock.sendall(
            (
                f"GET {parsed.path} HTTP/1.1\r\n"
                f"Host: {parsed.hostname}:{parsed.port}\r\n"
                "Upgrade: websocket\r\n"
                "Connection: Upgrade\r\n"
                f"Sec-WebSocket-Key: {key}\r\n"
                "Sec-WebSocket-Version: 13\r\n\r\n"
            ).encode()
        )
        hdr = b""
        while not hdr.endswith(b"\r\n\r\n"):
            hdr += self.sock.recv(1)
        assert b"101" in hdr, hdr
        self._id = 0
        self.events: list[dict] = []

    def _recv_exact(self, n: int) -> bytes:
        buf = b""
        while len(buf) < n:
            chunk = self.sock.recv(n - len(buf))
            if not chunk:
                raise EOFError("CDP disconnected")
            buf += chunk
        return buf

    def call(self, method: str, params: dict | None = None) -> dict:
        self._id += 1
        raw = json.dumps({"id": self._id, "method": method, "params": params or {}}).encode()
        mask = os.urandom(4)
        length = len(raw)
        if length < 126:
            head = bytes([0x81, 0x80 | length])
        elif length < 65536:
            head = b"\x81\xfe" + struct.pack("!H", length)
        else:
            head = b"\x81\xff" + struct.pack("!Q", length)
        masked = bytes(b ^ mask[i % 4] for i, b in enumerate(raw))
        self.sock.sendall(head + mask + masked)
        while True:
            _, size = self._recv_exact(2)
            size &= 127
            if size == 126:
                size = struct.unpack("!H", self._recv_exact(2))[0]
            elif size == 127:
                size = struct.unpack("!Q", self._recv_exact(8))[0]
            msg = json.loads(self._recv_exact(size))
            if msg.get("id") == self._id:
                if "error" in msg:
                    raise RuntimeError(f"CDP error on {method}: {msg['error']}")
                return msg.get("result", {})
            self.events.append(msg)

    def eval_js(self, expr: str) -> object:
        res = self.call("Runtime.evaluate", {"expression": expr, "returnByValue": True, "awaitPromise": True})
        if "exceptionDetails" in res:
            raise RuntimeError(f"JS exception: {res['exceptionDetails']}")
        return res.get("result", {}).get("value")

    def close(self) -> None:
        self.sock.close()


class UnifiedWorkbenchBrowserTest(unittest.TestCase):
    def setUp(self) -> None:
        self.fy_bin = _find_fy_bin()
        if self.fy_bin is None:
            self.skipTest("fy executable not built yet")
        self.tmp = Path(tempfile.mkdtemp(prefix="fylite-wb-ui-"))
        self.personal = self.tmp / "personal"
        self.personal.mkdir()
        self.port = _free_port()
        self.server_log = (self.tmp / "server.log").open("wb")
        self.server = subprocess.Popen(
            [
                str(self.fy_bin),
                "serve",
                "--personal-root",
                str(self.personal),
                "--port",
                str(self.port),
            ],
            cwd=str(REPO_ROOT),
            stdout=self.server_log,
            stderr=self.server_log,
        )
        self.base_url = f"http://127.0.0.1:{self.port}"
        for _ in range(80):
            if self.server.poll() is not None:
                log_text = (self.tmp / "server.log").read_text(encoding="utf-8", errors="replace")
                if "requires feature `serve`" in log_text or 'unknown command "serve"' in log_text:
                    self.skipTest("fy executable built without --features serve")
                raise RuntimeError(log_text)
            try:
                with urllib.request.urlopen(f"{self.base_url}/api/v1/info", timeout=2) as resp:
                    if resp.status == 200:
                        break
            except Exception:
                time.sleep(0.1)
        else:
            raise RuntimeError("Native fy serve server did not become ready")

    def tearDown(self) -> None:
        if getattr(self, "server", None) is not None:
            self.server.terminate()
            try:
                self.server.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.server.kill()
        if getattr(self, "server_log", None) is not None:
            self.server_log.close()
        if getattr(self, "tmp", None) is not None:
            shutil.rmtree(self.tmp, ignore_errors=True)

    def _api(self, method: str, path: str, body: dict | None = None, token: str | None = None) -> tuple[int, dict]:
        headers: dict[str, str] = {}
        if token:
            headers["X-Workbench-Token"] = token
        data = None
        if body is not None:
            headers["Content-Type"] = "application/json"
            data = json.dumps(body).encode("utf-8")
        req = urllib.request.Request(f"{self.base_url}{path}", data=data, headers=headers, method=method)
        try:
            with urllib.request.urlopen(req, timeout=20) as resp:
                return resp.status, json.loads(resp.read().decode("utf-8"))
        except urllib.error.HTTPError as err:
            raw = err.read().decode("utf-8", errors="ignore")
            err.close()
            try:
                return err.code, json.loads(raw)
            except json.JSONDecodeError:
                return err.code, {"error": raw}

    def test_unified_workbench_api_validation_and_job_execution(self) -> None:
        status, info = self._api("GET", "/api/v1/info")
        self.assertEqual(status, 200)
        self.assertEqual(info["engine_id"], "fylite")
        self.assertEqual(info["modes"], ["workflow"])
        self.assertTrue(info["fy_ready"])
        token = info["token"]

        # Fail-closed validation rejects incomplete JSON-LD workflow
        status, val_rep = self._api(
            "POST",
            "/api/v1/config/validate",
            {
                "mode": "workflow",
                "format": "jsonld",
                "content": json.dumps({"@type": "spo:WorkflowGraph", "steps": []}),
            },
            token=token,
        )
        self.assertEqual(status, 200, val_rep)
        self.assertFalse(val_rep["ok"])
        self.assertTrue(len(val_rep["errors"]) >= 1)

        seed = self.personal / "equilibrium.jsonld"
        shutil.copyfile(REPO_ROOT / "validation/fixtures/merge-equilibrium.jsonld", seed)
        workflow = {
            "@type": "spo:Workflow",
            "@graph": [{
                "@id": "read",
                "operator": "code/spdata_read",
                "settings": {"path": str(seed)},
            }],
        }
        status, job = self._api(
            "POST",
            "/api/v1/jobs",
            {"mode": "workflow", "command_kind": "workflow", "inline_spec": json.dumps(workflow)},
            token=token,
        )
        self.assertEqual(status, 202, job)
        run_id = job["run_id"]
        for _ in range(180):
            _, cur = self._api("GET", f"/api/v1/jobs/{run_id}")
            if cur["status"] in ("succeeded", "failed", "cancelled"):
                job = cur
                break
            time.sleep(0.1)
        self.assertEqual(job["status"], "succeeded", job)

        status, artifacts = self._api("GET", f"/api/v1/runs/{run_id}/artifacts")
        self.assertEqual(status, 200, artifacts)
        self.assertTrue(any(item.get("name") == "workflow_record.jsonld" for item in artifacts.get("artifacts", [])))

    def test_workbench_serves_api_and_presets_without_frontend(self) -> None:
        for path in ("/", "/fylite/workbench/spworkbench/"):
            with self.subTest(path=path):
                with self.assertRaises(urllib.error.HTTPError) as error:
                    urllib.request.urlopen(f"{self.base_url}{path}", timeout=5)
                self.assertEqual(error.exception.code, 404)

        status, info = self._api("GET", "/api/v1/info")
        self.assertEqual(status, 200)
        self.assertNotIn("workbench_commit", info)
        status, preset = self._api("GET", "/fylite/workbench/plugins/scientific-views.json")
        self.assertEqual(status, 200)
        self.assertEqual(preset["id"], "fylite.scientific-views")

    def test_headless_chromium_unified_workbench_cdp(self) -> None:
        frontend_url = os.environ.get("SPWORKBENCH_FRONTEND_URL")
        if not frontend_url:
            self.skipTest("SPWORKBENCH_FRONTEND_URL is required for the browser check")

        browser_bin = _find_chromium()
        if browser_bin is None:
            self.skipTest("no headless Chromium binary found")

        profile = self.tmp / "chrome-profile"
        blog = (self.tmp / "browser.log").open("wb")
        env = os.environ.copy()
        local_libasound = Path("/tmp/playwright-libasound/root/usr/lib/x86_64-linux-gnu")
        if (local_libasound / "libasound.so.2").is_file():
            env["LD_LIBRARY_PATH"] = f"{local_libasound}:{env.get('LD_LIBRARY_PATH', '')}".rstrip(":")
        chrome = subprocess.Popen(
            [
                str(browser_bin),
                "--headless=new",
                "--no-sandbox",
                "--disable-dev-shm-usage",
                "--disable-gpu",
                "--remote-debugging-port=0",
                "--remote-allow-origins=*",
                f"--user-data-dir={profile}",
                "--window-size=1366,820",
                "about:blank",
            ],
            env=env,
            stdout=blog,
            stderr=blog,
        )
        cdp: _CdpClient | None = None
        try:
            for _ in range(150):
                if (profile / "DevToolsActivePort").is_file():
                    break
                if chrome.poll() is not None:
                    self.skipTest(
                        f"headless Chromium blocked/failed in sandbox: {(self.tmp / 'browser.log').read_text()[-400:]}"
                    )
                time.sleep(0.1)
            else:
                self.skipTest("headless Chromium DevToolsActivePort timeout")

            debug_port = int((profile / "DevToolsActivePort").read_text().splitlines()[0])
            targets = json.loads(urllib.request.urlopen(f"http://127.0.0.1:{debug_port}/json", timeout=5).read())
            ws_url = next(x["webSocketDebuggerUrl"] for x in targets if x.get("type") == "page")
            cdp = _CdpClient(ws_url)
            cdp.call("Page.enable")
            cdp.call("Runtime.enable")

            cdp.events.clear()
            cdp.call("Page.navigate", {"url": frontend_url})
            for _ in range(80):
                if cdp.eval_js("document.readyState === 'complete'"):
                    break
                time.sleep(0.05)
            time.sleep(0.5)
            exc = [e for e in cdp.events if e.get("method") == "Runtime.exceptionThrown"]
            self.assertEqual(exc, [], f"uncaught runtime exceptions: {exc}")
        finally:
            if cdp is not None:
                cdp.close()
            chrome.terminate()
            try:
                chrome.wait(timeout=5)
            except subprocess.TimeoutExpired:
                chrome.kill()
            blog.close()


if __name__ == "__main__":
    unittest.main()

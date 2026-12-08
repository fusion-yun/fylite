"""Real Playwright headless Chromium E2E test for native `fy serve` + SpWorkbench.

Requires Playwright and an independently served SpWorkbench frontend at
`SPWORKBENCH_FRONTEND_URL`.
"""
from __future__ import annotations

import os
from pathlib import Path
import subprocess
import unittest

try:
    from playwright.sync_api import Page, sync_playwright
except ModuleNotFoundError:  # pragma: no cover
    Page = object  # type: ignore[misc,assignment]
    sync_playwright = None  # type: ignore[assignment]

def _find_playwright_python() -> Path | None:
    env_py = os.environ.get("FYLITE_PLAYWRIGHT_PYTHON", "").strip()
    if env_py and Path(env_py).is_file():
        return Path(env_py)
    uv_py = Path.home() / ".local/share/uv/tools/playwright/bin/python"
    if uv_py.is_file() and os.access(uv_py, os.X_OK):
        return uv_py
    return None


def _with_browser_lib_env(base_env: dict[str, str]) -> dict[str, str]:
    env = dict(base_env)
    lib_dir = os.environ.get("FYLITE_BROWSER_LIB_PATH", "").strip()
    if not lib_dir:
        local_libasound = Path("/tmp/playwright-libasound/root/usr/lib/x86_64-linux-gnu")
        if (local_libasound / "libasound.so.2").is_file():
            lib_dir = str(local_libasound)
    if lib_dir:
        existing = env.get("LD_LIBRARY_PATH", "")
        parts = [p for p in existing.split(":") if p and p != lib_dir]
        env["LD_LIBRARY_PATH"] = ":".join([lib_dir, *parts])
    return env


class PlaywrightWorkbenchE2ETest(unittest.TestCase):
    @staticmethod
    def _track_page_health(page: Page) -> dict[str, list[str]]:
        events: dict[str, list[str]] = {
            "pageerrors": [],
            "console_errors": [],
            "http_errors": [],
            "external_urls": [],
            "request_failed": [],
        }
        page.on("pageerror", lambda err: events["pageerrors"].append(str(err)))
        page.on("console", lambda msg: events["console_errors"].append(msg.text) if msg.type == "error" else None)
        page.on(
            "response",
            lambda resp: events["http_errors"].append(f"{resp.status} {resp.url}") if resp.status >= 400 else None,
        )
        page.on(
            "request",
            lambda req: events["external_urls"].append(req.url)
            if not req.url.startswith(("http://127.0.0.1:", "data:", "blob:", "about:"))
            else None,
        )
        page.on("requestfailed", lambda req: events["request_failed"].append(f"{req.url}: {req.failure}"))
        return events

    def test_unified_workbench_end_to_end(self) -> None:
        frontend_url = os.environ.get("SPWORKBENCH_FRONTEND_URL")
        if not frontend_url:
            self.skipTest("SPWORKBENCH_FRONTEND_URL is required for the browser check")
        if sync_playwright is None:
            if os.environ.get("FYLITE_PW_DELEGATED") == "1":
                self.skipTest("playwright Python package not installed")
            pw_py = _find_playwright_python()
            if pw_py is None:
                self.skipTest("playwright Python package not installed")
            env = _with_browser_lib_env({**os.environ, "FYLITE_PW_DELEGATED": "1"})
            proc = subprocess.run(
                [str(pw_py), "-m", "unittest", str(Path(__file__).resolve()), "-v"],
                env=env,
                capture_output=True,
                text=True,
                timeout=120,
            )
            combined = f"{proc.stdout}\n{proc.stderr}"
            if proc.returncode != 0:
                self.fail(f"Delegated Playwright E2E failed (rc={proc.returncode}):\n{combined}")
            if "skipped=" in combined:
                self.skipTest(combined.strip().splitlines()[-1])
            return

        with sync_playwright() as pw:
            try:
                browser = pw.chromium.launch(
                    headless=True,
                    env=_with_browser_lib_env(os.environ.copy()),
                    args=["--no-sandbox", "--disable-dev-shm-usage", "--disable-gpu"],
                )
            except Exception as exc:
                self.skipTest(f"Chromium unavailable: {exc}")
                return

            context = browser.new_context(viewport={"width": 1366, "height": 860}, accept_downloads=True)
            page = context.new_page()
            events = self._track_page_health(page)
            try:
                page.goto(frontend_url, wait_until="networkidle")
                page.wait_for_function("() => document.readyState === 'complete'")
                for kind, items in events.items():
                    self.assertEqual(items, [], f"unexpected {kind}: {items}")
            finally:
                context.close()
                browser.close()


if __name__ == "__main__":
    unittest.main()

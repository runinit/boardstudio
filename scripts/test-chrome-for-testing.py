#!/usr/bin/env python3
"""Chrome-for-Testing pin + bump script (merged: pin slice + bump slices 4+5).

Runs WITHOUT network:
(a) scripts/chrome-for-testing.json parses, has version + chrome_sha256
    + chromedriver_sha256 (64-hex);
(b) scripts/install-chrome-for-testing.sh contains no hardcoded version
    literal (it reads the JSON);
(c) hash verification rejects a tampered fake archive (temp file exercised
    through the same `sha256sum -c` verify path the installer uses);
(d) scripts/bump-chrome-for-testing.py exists and its pin-update function
    rewrites version+hashes in a temp copy of the pin JSON;
(e) .github/workflows/check.yaml provisions Chrome from
    install-chrome-for-testing.sh / the pin file and no longer relies on bare
    `google-chrome --version` from the runner image.
"""
from __future__ import annotations

import hashlib
import importlib.util
import json
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

REPO = Path(__file__).resolve().parent.parent
PIN_JSON = REPO / "scripts" / "chrome-for-testing.json"
INSTALLER = REPO / "scripts" / "install-chrome-for-testing.sh"
BUMP = REPO / "scripts" / "bump-chrome-for-testing.py"
WORKFLOW = REPO / ".github" / "workflows" / "check.yaml"
HEX64 = re.compile(r"^[0-9a-f]{64}$")


def load_bump():
    spec = importlib.util.spec_from_file_location("bump_cft", BUMP)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class ChromeForTestingPinTests(unittest.TestCase):
    def test_pin_json_parses_with_version_and_hashes(self):
        pin = json.loads(PIN_JSON.read_text())
        self.assertIn("version", pin)
        self.assertRegex(pin["version"], r"^\d+\.\d+\.\d+\.\d+$")
        for key in ("chrome_sha256", "chromedriver_sha256"):
            self.assertIn(key, pin)
            self.assertRegex(pin[key], HEX64, f"{key} must be 64-hex sha256")

    def test_installer_reads_version_from_json(self):
        text = INSTALLER.read_text()
        self.assertIn("chrome-for-testing.json", text,
                      "installer must read the version/hash JSON pin")
        pin = json.loads(PIN_JSON.read_text())
        self.assertNotIn(pin["version"], text,
                         "installer must not hardcode the pinned version")

    def test_verify_rejects_tampered_archive(self):
        text = INSTALLER.read_text()
        self.assertIn("sha256sum -c", text,
                      "installer must verify downloads with sha256sum -c")
        pin = json.loads(PIN_JSON.read_text())
        with tempfile.TemporaryDirectory() as tmp:
            fake = Path(tmp) / "fake.zip"
            fake.write_bytes(b"fake-chrome-archive-bytes")
            real_digest = hashlib.sha256(fake.read_bytes()).hexdigest()
            # Positive control: correct hash verifies.
            ok = subprocess.run(
                ["sha256sum", "-c", "-"], input=f"{real_digest}  {fake}\n",
                capture_output=True, text=True)
            self.assertEqual(ok.returncode, 0, ok.stderr)
            # Tampered archive: recorded pin hash must NOT verify a fake file.
            bad = subprocess.run(
                ["sha256sum", "-c", "-"],
                input=f"{pin['chrome_sha256']}  {fake}\n",
                capture_output=True, text=True)
            self.assertNotEqual(bad.returncode, 0,
                                "tampered archive must fail verification")


class BumpChromeForTestingTests(unittest.TestCase):
    def test_pin_rewrite_updates_temp_copy(self):
        self.assertTrue(BUMP.exists(), "scripts/bump-chrome-for-testing.py must exist")
        module = load_bump()
        rewrite = getattr(module, "rewrite_pin", None)
        self.assertTrue(callable(rewrite), "bump script must expose rewrite_pin()")
        with tempfile.TemporaryDirectory() as tmp:
            copy = Path(tmp) / "chrome-for-testing.json"
            shutil.copy(PIN_JSON, copy)
            rewrite(copy, "999.0.0.0", "a" * 64, "b" * 64)
            pin = json.loads(copy.read_text())
            self.assertEqual(pin["version"], "999.0.0.0")
            self.assertEqual(pin["chrome_sha256"], "a" * 64)
            self.assertEqual(pin["chromedriver_sha256"], "b" * 64)
        # Real pin file untouched by the hermetic rewrite.
        live = json.loads(PIN_JSON.read_text())
        self.assertNotEqual(live["version"], "999.0.0.0")

    def test_smoke_uses_both_installed_binaries(self):
        module = load_bump()
        base = Path("/new-install")
        with patch.object(module.browser_tools, "WebDriverSession") as session:
            browser = session.return_value.__enter__.return_value
            browser.execute_sync.return_value = "BoardStudio"
            module.smoke(base)
        session.assert_called_once_with(chrome=base / "chrome-linux64/chrome",
                                        driver=base / "chromedriver-linux64/chromedriver", timeout=30)
        browser.get.assert_called_once()
        browser.check_page_errors.assert_called_once()

    def test_ci_provisions_chrome_from_pin(self):
        text = WORKFLOW.read_text()
        self.assertIn("install-chrome-for-testing.sh", text)
        self.assertIn("chrome-for-testing", text)
        self.assertNotIn("google-chrome --version", text,
                         "CI must not rely on bare image google-chrome --version")


if __name__ == "__main__":
    unittest.main()

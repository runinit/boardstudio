#!/usr/bin/env python3
"""Hermetic checks for the offline service worker smoke's HTTP switch and protocol contract."""
import importlib
from pathlib import Path
import tempfile
import unittest
from urllib.error import URLError
from urllib.request import urlopen

offline = importlib.import_module("run-offline-browser")


class OfflineBrowserTests(unittest.TestCase):
    def test_protocol_names_come_from_the_rust_worker_constants(self):
        names = offline.protocol()
        self.assertEqual(names["ADOPT_WAITING_MESSAGE"], "boardstudio-adopt-waiting-v1")
        self.assertEqual(len(set(names.values())), 3)
        with tempfile.NamedTemporaryFile("w", suffix=".rs") as source:
            source.write("pub const ADOPT_WAITING_MESSAGE: &str = \"x\";")
            source.flush()
            with self.assertRaises(RuntimeError):
                offline.protocol(Path(source.name))

    def test_offline_switch_drops_connections_and_logs_every_request(self):
        network = offline.Network()
        with tempfile.TemporaryDirectory() as directory:
            site = Path(directory) / "boardstudio"
            site.mkdir()
            (site / "app.txt").write_text("asset")
            with offline.browser_tools.serve(offline.handler_for(Path(directory), network)) as url:
                with urlopen(f"{url}/boardstudio/app.txt") as response:
                    self.assertEqual(response.read(), b"asset")
                network.offline = True
                with self.assertRaises((URLError, ConnectionError, OSError)):
                    urlopen(f"{url}/boardstudio/app.txt", timeout=5)
        self.assertEqual(network.requests, [("/boardstudio/app.txt", False), ("/boardstudio/app.txt", True)])


if __name__ == "__main__":
    unittest.main()

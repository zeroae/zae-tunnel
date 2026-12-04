"""What the wheel holds: the wheel at the path in ``ZAE_TUNNEL_WHEEL``, which
``scripts/test-python.sh`` builds and installs for the other tests."""

from __future__ import annotations

import os
import pathlib
import unittest
import zipfile

LICENSE = pathlib.Path(__file__).parents[3] / "LICENSE"


class Wheel(unittest.TestCase):
    def setUp(self) -> None:
        path = os.environ.get("ZAE_TUNNEL_WHEEL")
        if not path:
            raise RuntimeError("ZAE_TUNNEL_WHEEL names no wheel: run scripts/test-python.sh")
        self.wheel = zipfile.ZipFile(path)
        self.addCleanup(self.wheel.close)

    def test_it_holds_the_repositorys_licence_file(self) -> None:
        licences = [name for name in self.wheel.namelist() if ".dist-info/licenses/" in name]
        self.assertEqual([name.rsplit("/", 1)[1] for name in licences], ["LICENSE"])
        self.assertEqual(self.wheel.read(licences[0]), LICENSE.read_bytes())

    def test_it_holds_no_pycache(self) -> None:
        self.assertEqual([name for name in self.wheel.namelist() if "__pycache__" in name], [])


if __name__ == "__main__":
    unittest.main()

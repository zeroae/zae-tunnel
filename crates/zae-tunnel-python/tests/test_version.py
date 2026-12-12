"""The package's version, as a release makes it: maturin's source distribution of a
copy of the workspace whose root ``Cargo.toml`` declares each version. A release's
version is checked before anything is built (``scripts/ci/release-version.sh``): a
release, or a pre-release named ``-alpha.N``, ``-beta.N`` or ``-rc.N``, which the
package carries in Python's spelling (#257, decision 10). The wheel takes its version
from the same metadata."""

from __future__ import annotations

import pathlib
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest

ROOT = pathlib.Path(__file__).parents[3]
# What the copy needs of the workspace: its members, the lock file and the licence.
WORKSPACE = ["Cargo.toml", "Cargo.lock", "LICENSE", "rust-toolchain.toml", "crates", "examples/rust", "examples/test-app"]
IGNORED = shutil.ignore_patterns("target", "node_modules", "__pycache__")


def declared() -> str:
    found = re.search(r'^version = "(.+)"$', (ROOT / "Cargo.toml").read_text(), re.M)
    assert found, "the root Cargo.toml declares no version"
    return found[1]


class Version(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.folder = pathlib.Path(tempfile.mkdtemp(prefix="zae-tunnel-version-"))
        cls.addClassCleanup(shutil.rmtree, cls.folder)
        maturin = shutil.which("maturin", path=str(pathlib.Path(sys.executable).parent))
        if not maturin:
            raise RuntimeError("no maturin beside this Python: run scripts/test-python.sh")
        cls.maturin: str = maturin

    def packaged(self, version: str) -> str:
        """The version maturin's source distribution carries, for a workspace that
        declares ``version``."""
        workspace = self.folder / version
        for path in WORKSPACE:
            source, copy = ROOT / path, workspace / path
            if source.is_dir():
                shutil.copytree(source, copy, ignore=IGNORED)
            else:
                copy.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy(source, copy)
        # The one declaration, and what requires a crate of the workspace at exactly it,
        # both in the root manifest alone: a member's requirement at exactly the declared
        # version is of a release crates.io has, as a test's of release 0.1.1.
        old = re.escape(declared())
        manifest = workspace / "Cargo.toml"
        text = manifest.read_text()
        text = re.sub(rf'^version = "{old}"$', f'version = "{version}"', text, flags=re.M)
        text = re.sub(rf'"={old}"', f'"={version}"', text)
        manifest.write_text(text)
        out = workspace / "out"
        built = subprocess.run(
            [self.maturin, "sdist", "--manifest-path", "crates/zae-tunnel-python/Cargo.toml", "--out", out],
            cwd=workspace,
            capture_output=True,
            text=True,
        )
        self.assertEqual(built.returncode, 0, built.stderr)
        [sdist] = out.iterdir()
        with tarfile.open(sdist) as archive:
            [info] = [name for name in archive.getnames() if name.count("/") == 1 and name.endswith("/PKG-INFO")]
            member = archive.extractfile(info)
            assert member, info
            metadata = member.read().decode()
        found = re.search(r"^Version: (.+)$", metadata, re.M)
        assert found, metadata
        return found[1]

    def test_a_release_carries_its_version(self) -> None:
        self.assertEqual(self.packaged("1.2.3"), "1.2.3")

    def test_a_pre_release_carries_the_same_version_in_pythons_spelling(self) -> None:
        for version, python in [("1.2.3-alpha.1", "1.2.3a1"), ("1.2.3-beta.2", "1.2.3b2"), ("1.2.3-rc.10", "1.2.3rc10")]:
            with self.subTest(version):
                self.assertEqual(self.packaged(version), python)


if __name__ == "__main__":
    unittest.main()

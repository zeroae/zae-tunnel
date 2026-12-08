"""The versioning script on a throwaway repository (#190, decision 24).

Each release, and main's handbook as `dev` (ADR 0009), is added as the archive's job
adds it (.github/workflows/handbook.yml):
in a fresh clone of the repository, whose gh-pages branch the script writes and the
clone pushes. The repository's origin is a folder that the test throws away, so
nothing is pushed anywhere else. What a release is named by, and where an address
with no version leads, are read from the gh-pages branch that a reader is served.

Run by scripts/test-handbook-versions.sh, in the handbook's virtual environment.
"""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "version_handbook.py"

# Git and mike see none of the person's own settings, and commit as a stand-in.
ENV = {
    **os.environ,
    "PATH": f"{Path(sys.executable).parent}{os.pathsep}{os.environ['PATH']}",
    "GIT_CONFIG_GLOBAL": os.devnull,
    "GIT_CONFIG_NOSYSTEM": "1",
    "GIT_AUTHOR_NAME": "stand-in",
    "GIT_AUTHOR_EMAIL": "stand-in@example.com",
    "GIT_COMMITTER_NAME": "stand-in",
    "GIT_COMMITTER_EMAIL": "stand-in@example.com",
}


def run(*command, cwd):
    done = subprocess.run(command, cwd=cwd, env=ENV, capture_output=True, text=True)
    if done.returncode != 0:
        raise AssertionError(f"{command} exited {done.returncode}:\n{done.stderr}")
    return done.stdout


class Archive:
    """A throwaway repository with a copy of the checkout, and its origin."""

    def __init__(self, folder):
        self.folder = folder
        self.origin = folder / "origin.git"
        run("git", "init", "--quiet", "--bare", "--initial-branch=main",
            str(self.origin), cwd=folder)
        # The checkout as a commit would hold it, since the build reads files outside
        # docs/ too, such as the hooks that mkdocs.yml names.
        source = folder / "source"
        listed = run("git", "ls-files", "-z", "--cached", "--others",
                     "--exclude-standard", cwd=ROOT)
        for name in filter(None, listed.split("\0")):
            if (ROOT / name).is_file():
                (source / name).parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(ROOT / name, source / name)
        run("git", "init", "--quiet", "--initial-branch=main", cwd=source)
        run("git", "add", ".", cwd=source)
        run("git", "commit", "--quiet", "-m", "the handbook", cwd=source)
        run("git", "push", "--quiet", str(self.origin), "main", cwd=source)

    def release(self, version):
        """Adds a release as its job does, and returns what goes to GitHub Pages."""
        # A folder of its own each time, since main's handbook is added more than once.
        clone = Path(tempfile.mkdtemp(prefix=f"release-{version}-", dir=self.folder))
        site = clone.with_name(clone.name.replace("release-", "site-", 1))
        clone.rmdir()
        run("git", "clone", "--quiet", str(self.origin), str(clone), cwd=self.folder)
        run(sys.executable, str(SCRIPT), version, str(site), cwd=clone)
        run("git", "push", "--quiet", "origin", "gh-pages", cwd=clone)
        return site

    def main(self):
        """Adds main's handbook as a push to main does."""
        return self.release("dev")

    def show(self, path):
        return run("git", "--git-dir", str(self.origin), "show", f"gh-pages:{path}",
                   cwd=self.folder)

    def names(self):
        """Each release in the archive, with the names it is also reached by."""
        return {item["version"]: sorted(item["aliases"])
                for item in json.loads(self.show("versions.json"))}


class TheArchiveNamesEachRelease(unittest.TestCase):
    def setUp(self):
        folder = Path(tempfile.mkdtemp(prefix="zae-tunnel-handbook-"))
        self.addCleanup(shutil.rmtree, folder)
        self.archive = Archive(folder)

    def assertNoVersionOpens(self, version):
        # mike's redirect from the site's root, as set-default writes it.
        self.assertIn(f'url={version}/"', self.archive.show("index.html"))

    def test_a_sequence_of_releases(self):
        archive = self.archive

        site = archive.release("1.0.0")
        self.assertEqual(archive.names(), {"1.0.0": ["1.0", "latest"]})
        self.assertNoVersionOpens("latest")
        # A page's address with no version, as a README links to it, opens that page
        # of the latest handbook.
        self.assertIn('"../latest/develop/"', (site / "develop" / "index.html").read_text())

        archive.release("1.0.1")
        self.assertEqual(archive.names(), {"1.0.1": ["1.0", "latest"], "1.0.0": []})

        archive.release("1.1.0-rc.1")
        self.assertEqual(
            archive.names(),
            {"1.1.0-rc.1": [], "1.0.1": ["1.0", "latest"], "1.0.0": []},
        )
        self.assertNoVersionOpens("latest")

        archive.release("1.1.0")
        self.assertEqual(
            archive.names(),
            {"1.1.0": ["1.1", "latest"], "1.1.0-rc.1": [], "1.0.1": ["1.0"],
             "1.0.0": []},
        )

        archive.release("1.0.2")
        self.assertEqual(
            archive.names(),
            {"1.1.0": ["1.1", "latest"], "1.1.0-rc.1": [], "1.0.2": ["1.0"],
             "1.0.1": [], "1.0.0": []},
        )
        self.assertNoVersionOpens("latest")

    def test_main_before_and_between_releases(self):
        archive = self.archive

        # Before the first release, an address with no version opens main's handbook,
        # and so does a page's address with no version.
        site = archive.main()
        self.assertEqual(archive.names(), {"dev": []})
        self.assertNoVersionOpens("dev")
        self.assertIn('"../dev/develop/"', (site / "develop" / "index.html").read_text())

        # A pre-release takes neither from it.
        archive.release("1.0.0-rc.1")
        self.assertEqual(archive.names(), {"1.0.0-rc.1": [], "dev": []})
        self.assertNoVersionOpens("dev")

        # The first stable release does, and keeps them when main changes again.
        site = archive.release("1.0.0")
        self.assertEqual(
            archive.names(),
            {"1.0.0": ["1.0", "latest"], "1.0.0-rc.1": [], "dev": []},
        )
        self.assertNoVersionOpens("latest")
        self.assertIn('"../latest/develop/"', (site / "develop" / "index.html").read_text())

        site = archive.main()
        self.assertEqual(
            archive.names(),
            {"1.0.0": ["1.0", "latest"], "1.0.0-rc.1": [], "dev": []},
        )
        self.assertNoVersionOpens("latest")
        self.assertIn('"../latest/develop/"', (site / "develop" / "index.html").read_text())
        # Every version the archive holds is handed to Pages, main's too.
        for version in ("dev", "1.0.0", "1.0.0-rc.1"):
            self.assertTrue((site / version / "index.html").is_file(), version)

        archive.release("1.0.1")
        self.assertEqual(
            archive.names(),
            {"1.0.1": ["1.0", "latest"], "1.0.0": [], "1.0.0-rc.1": [], "dev": []},
        )


if __name__ == "__main__":
    unittest.main(verbosity=2)

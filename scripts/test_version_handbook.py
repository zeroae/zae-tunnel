"""The versioning script on a throwaway repository (#190, decision 24).

Each release, and main's handbook as `dev` (ADR-0001-009), is added by the steps of
.github/workflows/handbook.yml, read from it and run as they are: the archive's step
in a fresh clone of the repository, which writes gh-pages and bundles it, and the
push job's step, which pushes the bundle. The repository's origin is a folder that
the test throws away, with SHA-256 object names as the repository has, and the push
to GitHub is turned to it, so nothing is pushed anywhere else. What a release is
named by, and where an address with no version leads, are read from the gh-pages
branch that a reader is served, since GitHub Pages serves that branch itself (#273).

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

import yaml

ROOT = Path(__file__).resolve().parent.parent
WORKFLOW = ROOT / ".github" / "workflows" / "handbook.yml"
REPOSITORY = "zeroae/zae-tunnel"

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


def run(*command, cwd, env=ENV):
    done = subprocess.run(command, cwd=cwd, env=env, capture_output=True, text=True)
    if done.returncode != 0:
        raise AssertionError(f"{command} exited {done.returncode}:\n{done.stderr}")
    return done.stdout


def named(job, name):
    """The step of the job with that name, from handbook.yml."""
    for step in job["steps"]:
        if step.get("name") == name:
            return step
    raise AssertionError(f"handbook.yml has no step named {name!r}")


class Archive:
    """A throwaway repository with a copy of the checkout, and its origin."""

    def __init__(self, folder):
        self.folder = folder
        self.origin = folder / "origin.git"
        run("git", "init", "--quiet", "--bare", "--initial-branch=main",
            "--object-format=sha256", str(self.origin), cwd=folder)
        # A push can leave Git repacking origin.git while TemporaryDirectory
        # removes it. This disposable origin needs no background maintenance.
        run("git", "config", "receive.autoGC", "false", cwd=self.origin)
        # The push job's push to GitHub reaches the origin instead.
        config = folder / "gitconfig"
        config.write_text(f'[url "{self.origin}"]\n'
                          f'\tinsteadOf = https://github.com/{REPOSITORY}\n')
        self.env = {**ENV, "GIT_CONFIG_GLOBAL": str(config)}
        jobs = yaml.safe_load(WORKFLOW.read_text())["jobs"]
        self.archive_step = named(jobs["archive"], "Add the handbook to the archive")
        self.push_step = named(jobs["push"], "Push the archive")
        # The checkout as a commit would hold it, since the build reads files outside
        # docs/ too, such as the hooks that mkdocs.yml names.
        source = folder / "source"
        listed = run("git", "ls-files", "-z", "--cached", "--others",
                     "--exclude-standard", cwd=ROOT)
        for name in filter(None, listed.split("\0")):
            if (ROOT / name).is_file():
                (source / name).parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(ROOT / name, source / name)
        run("git", "init", "--quiet", "--initial-branch=main", "--object-format=sha256",
            cwd=source)
        run("git", "add", ".", cwd=source)
        run("git", "commit", "--quiet", "-m", "the handbook", cwd=source)
        run("git", "push", "--quiet", str(self.origin), "main", cwd=source)

    def step(self, step, cwd, temp, **env):
        """Runs a step's script as GitHub runs it, with the step's own variables.

        A variable that GitHub works out (`${{ ... }}`) is the caller's to give.
        """
        given = {name: value for name, value in step.get("env", {}).items()
                 if "${{" not in str(value)}
        missing = set(step.get("env", {})) - set(given) - set(env)
        if missing:
            raise AssertionError(f"{step['name']} needs {sorted(missing)} given")
        done = subprocess.run(
            ["bash", "--noprofile", "--norc", "-e", "-c", step["run"]], cwd=cwd,
            env={**self.env, **given, **env, "RUNNER_TEMP": str(temp)},
            capture_output=True, text=True)
        if done.returncode != 0:
            raise AssertionError(f"{step['name']} exited {done.returncode}:\n"
                                 f"{done.stdout}{done.stderr}")

    def release(self, version):
        """Adds a release as its jobs do."""
        # A folder of its own each time, since main's handbook is added more than once.
        temp = Path(tempfile.mkdtemp(prefix=f"release-{version}-", dir=self.folder))
        clone = temp / "checkout"
        # Keep the clone independent of the origin, as on the runner.
        run("git", "clone", "--quiet", "--no-local", str(self.origin), str(clone),
            cwd=self.folder, env=self.env)
        self.step(self.archive_step, clone, temp, VERSION=version)
        self.push(temp)

    def push(self, temp):
        """Runs the push job on the bundle that an archive job left in `temp`."""
        # As the artifact's download leaves it for the push job.
        (temp / "bundle").mkdir()
        (temp / "gh-pages.bundle").rename(temp / "bundle" / "gh-pages.bundle")
        self.step(self.push_step, temp, temp, GH_TOKEN="stand-in",
                  REPOSITORY=REPOSITORY)

    def refs(self):
        return run("git", "--git-dir", str(self.origin), "for-each-ref",
                   "--format=%(refname)", cwd=self.folder).split()

    def main(self):
        """Adds main's handbook as a push to main does."""
        self.release("dev")

    def plant(self, path, text):
        """Commits a file to the origin's gh-pages, as an earlier run might have left it."""
        temp = Path(tempfile.mkdtemp(prefix="plant-", dir=self.folder))
        run("git", "clone", "--quiet", "--no-local", "--branch", "gh-pages",
            str(self.origin), str(temp), cwd=self.folder, env=self.env)
        (temp / path).parent.mkdir(parents=True, exist_ok=True)
        (temp / path).write_text(text)
        run("git", "add", path, cwd=temp)
        run("git", "commit", "--quiet", "-m", f"plant {path}", cwd=temp)
        run("git", "push", "--quiet", "origin", "gh-pages", cwd=temp, env=self.env)

    def paths(self):
        """Every file gh-pages holds."""
        return set(run("git", "--git-dir", str(self.origin), "ls-tree", "-r",
                       "--name-only", "gh-pages", cwd=self.folder).split())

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

        archive.release("1.0.0")
        self.assertEqual(archive.names(), {"1.0.0": ["1.0", "latest"]})
        self.assertNoVersionOpens("latest")
        # A page's address with no version, as a README links to it, opens that page
        # of the latest handbook.
        self.assertIn('"../latest/develop/"', archive.show("develop/index.html"))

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
        archive.main()
        self.assertEqual(archive.names(), {"dev": []})
        self.assertNoVersionOpens("dev")
        self.assertIn('"../dev/develop/"', archive.show("develop/index.html"))

        # A pre-release takes neither from it.
        archive.release("1.0.0-rc.1")
        self.assertEqual(archive.names(), {"1.0.0-rc.1": [], "dev": []})
        self.assertNoVersionOpens("dev")

        # The first stable release does, and keeps them when main changes again.
        archive.release("1.0.0")
        self.assertEqual(
            archive.names(),
            {"1.0.0": ["1.0", "latest"], "1.0.0-rc.1": [], "dev": []},
        )
        self.assertNoVersionOpens("latest")
        self.assertIn('"../latest/develop/"', archive.show("develop/index.html"))

        archive.main()
        self.assertEqual(
            archive.names(),
            {"1.0.0": ["1.0", "latest"], "1.0.0-rc.1": [], "dev": []},
        )
        self.assertNoVersionOpens("latest")
        self.assertIn('"../latest/develop/"', archive.show("develop/index.html"))
        # Every version the archive holds stays on the branch Pages serves, main's too.
        for version in ("dev", "1.0.0", "1.0.0-rc.1"):
            self.assertIn(f"{version}/index.html", archive.paths())

        archive.release("1.0.1")
        self.assertEqual(
            archive.names(),
            {"1.0.1": ["1.0", "latest"], "1.0.0": [], "1.0.0-rc.1": [], "dev": []},
        )


class TheBranchHoldsTheAddressesWithNoVersion(unittest.TestCase):
    def test_a_page_that_is_gone_loses_its_address_with_no_version(self):
        # The addresses with no version are files of gh-pages itself, so a page that
        # the newest handbook no longer has leaves no stale one behind, and the
        # versions, the aliases and every file at the root are kept (#273).
        folder = Path(tempfile.mkdtemp(prefix="zae-tunnel-handbook-"))
        self.addCleanup(shutil.rmtree, folder)
        archive = Archive(folder)
        archive.release("1.0.0")
        archive.plant("gone/index.html", "a page no handbook has any more\n")
        # A file at the root is not one the script writes, such as the CNAME Pages
        # commits for a custom domain, and is kept.
        archive.plant("CNAME", "docs.example.com\n")
        archive.main()
        paths = archive.paths()
        self.assertFalse("gone/index.html" in paths, "a stale address is kept")
        self.assertIn("develop/index.html", paths)
        for kept in ("CNAME", ".nojekyll", "index.html", "versions.json", "1.0.0/index.html",
                     "1.0/index.html", "latest/index.html", "dev/index.html"):
            self.assertIn(kept, paths)


class TheRootHoldsTheCommandLinesClientDocument(unittest.TestCase):
    def test_it_is_at_its_address_after_a_version_is_added_and_after_one_is_rebuilt(self):
        # The command line's client id is the address of this file, with no version in
        # it (#360, decision 56), so it is at the root of the branch Pages serves, and
        # in no version's folder.
        folder = Path(tempfile.mkdtemp(prefix="zae-tunnel-handbook-"))
        self.addCleanup(shutil.rmtree, folder)
        archive = Archive(folder)
        document = (ROOT / "site-root" / "oauth" / "cli.json").read_text()
        site = yaml.safe_load((ROOT / "mkdocs.yml").read_text())["site_url"]
        self.assertEqual(json.loads(document)["client_id"], f"{site}oauth/cli.json")

        def assertPublished(after):
            paths = archive.paths()
            self.assertTrue("oauth/cli.json" in paths, f"not at its address: {after}")
            self.assertEqual(archive.show("oauth/cli.json"), document, after)
            self.assertEqual({path for path in paths if path.endswith("cli.json")},
                             {"oauth/cli.json"}, after)

        archive.main()
        assertPublished("main's handbook is added")
        archive.release("1.0.0")
        assertPublished("a release is added")
        archive.main()
        assertPublished("main's handbook is rebuilt")
        archive.release("1.0.0")
        assertPublished("a release is rebuilt")
        # The addresses with no version are still written beside it.
        self.assertIn("develop/index.html", archive.paths())


    def test_a_release_leaves_the_document_that_main_published(self):
        # A release's checkout may be behind main, a patch to an older series for one,
        # and the site serves main's file: only main's handbook writes over what the
        # site holds, and a release writes the document only where the site has none.
        folder = Path(tempfile.mkdtemp(prefix="zae-tunnel-handbook-"))
        self.addCleanup(shutil.rmtree, folder)
        archive = Archive(folder)
        document = (ROOT / "site-root" / "oauth" / "cli.json").read_text()
        archive.release("1.0.0")
        self.assertEqual(archive.show("oauth/cli.json"), document,
                         "a release before any of main's handbooks")
        archive.plant("oauth/cli.json", '{"of": "a newer main"}\n')
        archive.release("1.0.1")
        self.assertEqual(archive.show("oauth/cli.json"), '{"of": "a newer main"}\n',
                         "a release after main published another")
        archive.main()
        self.assertEqual(archive.show("oauth/cli.json"), document, "main's handbook")


class ThePushWritesOnlyTheBranch(unittest.TestCase):
    def test_a_bundle_whose_gh_pages_is_a_tag(self):
        # The push job's token writes gh-pages and nothing else, whatever the archive
        # job, which runs the checkout's code, put in the bundle (ADR-0001-009, decision 1).
        folder = Path(tempfile.mkdtemp(prefix="zae-tunnel-handbook-"))
        self.addCleanup(shutil.rmtree, folder)
        archive = Archive(folder)
        temp = folder / "tagged"
        run("git", "clone", "--quiet", "--no-local", str(archive.origin),
            str(temp / "checkout"), cwd=folder, env=archive.env)
        run("git", "tag", "gh-pages", cwd=temp / "checkout")
        run("git", "bundle", "create", "--quiet", str(temp / "gh-pages.bundle"),
            "refs/tags/gh-pages", cwd=temp / "checkout")
        with self.assertRaises(AssertionError):
            archive.push(temp)
        self.assertEqual(archive.refs(), ["refs/heads/main"])


if __name__ == "__main__":
    unittest.main(verbosity=2)

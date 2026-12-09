# countersign's scripts/version_handbook.py, as its main at 5988288 has it (#190,
# decision 24), with two changes of zae-tunnel's own: it also takes `dev`, main's
# handbook, which every push to main replaces (ADR 0009), and it commits the addresses
# with no version to gh-pages itself, which GitHub Pages serves, where countersign
# writes them into an artifact that it hands to Pages (#273). The archive's job runs
# it on a checkout of the release or of main: .github/workflows/handbook.yml.
"""Add one release, or main's handbook as dev, to mike's local gh-pages branch."""
import argparse
import html
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from packaging.version import Version

# The name main's handbook is archived under, which no release takes.
DEV = "dev"


def run(*command):
    subprocess.run(command, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("version", help=f"Release version without the leading v, or {DEV}")
    args = parser.parse_args()
    published = json.loads(subprocess.check_output(["mike", "list", "--json"]))
    releases = [Version(item["version"]) for item in published
                if item["version"] != DEV]
    stable = [old for old in releases if not old.is_prerelease]
    aliases = []
    if args.version != DEV:
        current = Version(args.version)
        if not current.is_prerelease:
            series = current.release[:2]
            if all(current >= old for old in stable if old.release[:2] == series):
                aliases.append(f"{current.major}.{current.minor}")
            if all(current >= old for old in stable):
                aliases.append("latest")
    run("mike", "deploy", "--update-aliases", "--alias-type", "redirect", args.version, *aliases)
    # An address with no version opens the newest stable release, or main's handbook
    # until there is one.
    if stable or "latest" in aliases:
        default = "latest"
    elif args.version == DEV or any(item["version"] == DEV for item in published):
        default = DEV
    else:
        default = args.version
    run("mike", "set-default", default)

    redirect_unversioned(default)


# mike's own files at the branch's root, beside a folder for each version and alias.
MIKE_FILES = {".nojekyll", "index.html", "versions.json"}


def redirect_unversioned(default):
    """Preserve unversioned deep links from the repository and registry READMEs: each
    opens that page of the version an address with no version opens. They are files
    of gh-pages, committed beside mike's own; each run writes them again, so a page
    that the default version no longer has loses its address."""
    published = json.loads(subprocess.check_output(["mike", "list", "--json"]))
    keep = MIKE_FILES | {name for item in published
                         for name in [item["version"], *item["aliases"]]}
    folder = Path(tempfile.mkdtemp(prefix="gh-pages-"))
    site = folder / "site"
    run("git", "worktree", "add", "--quiet", str(site), "gh-pages")
    try:
        for entry in site.iterdir():
            if entry.name == ".git" or entry.name in keep:
                continue
            if entry.is_dir():
                shutil.rmtree(entry)
            else:
                entry.unlink()
        for page in (site / default).rglob("index.html"):
            relative = page.relative_to(site / default)
            if relative == Path("index.html"):
                continue
            redirect = site / relative
            redirect.parent.mkdir(parents=True, exist_ok=True)
            url = os.path.relpath(page.parent, redirect.parent) + "/"
            redirect.write_text(
                '<!doctype html><meta charset="utf-8">'
                f'<script>location.replace({json.dumps(url)}+location.search+location.hash)</script>'
                f'<meta http-equiv="refresh" content="0;url={html.escape(url, quote=True)}">'
                f'<a href="{html.escape(url, quote=True)}">Open the current handbook</a>\n'
            )
        run("git", "-C", str(site), "add", "--all")
        unchanged = subprocess.run(["git", "-C", str(site), "diff", "--cached", "--quiet"])
        if unchanged.returncode != 0:
            run("git", "-C", str(site), "commit", "--quiet", "-m",
                f"Point the addresses with no version at {default}")
    finally:
        run("git", "worktree", "remove", "--force", str(site))
        shutil.rmtree(folder, ignore_errors=True)

if __name__ == "__main__":
    main()

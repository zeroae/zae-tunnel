# countersign's scripts/version_handbook.py, as its main at 5988288 has it (#190,
# decision 24), with two changes of zae-tunnel's own: it also takes `dev`, main's
# handbook, which every push to main replaces (ADR-0001-009), and it commits the addresses
# with no version to gh-pages itself, which GitHub Pages serves, where countersign
# writes them into an artifact that it hands to Pages (#273). A third is of #360,
# decision 56: it commits the files of site-root/ at the branch's root, at addresses
# that no version of the handbook changes. The archive's job runs it on a checkout of
# the release or of main: .github/workflows/handbook.yml.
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

# The files that the site serves at its root, whichever versions it holds, each at its
# path in this folder: the command line's client document, whose address is the
# command line's client id (#360, decision 56). The site serves main's: main's handbook
# writes them over what the site holds, and a release, whose checkout may be behind
# main, writes only those the site lacks.
ROOT_FILES = Path(__file__).resolve().parent.parent / "site-root"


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

    redirect_unversioned(default, args.version)


def redirect_unversioned(default, version):
    """Preserve unversioned deep links from the repository and registry READMEs: each
    opens that page of the version an address with no version opens. They are files
    of gh-pages, committed beside mike's own; each run writes them again, so a page
    that the default version no longer has loses its address. Every address is a
    folder at the branch's root, so a file there, mike's own or one such as the CNAME
    that Pages commits for a custom domain, is kept. A folder of ROOT_FILES is no
    version's either: main's handbook removes it with the stale addresses and writes
    its files again, last, and a release keeps it and adds only the files it lacks."""
    published = json.loads(subprocess.check_output(["mike", "list", "--json"]))
    keep = {name for item in published for name in [item["version"], *item["aliases"]]}
    if version != DEV:
        keep |= {entry.name for entry in ROOT_FILES.iterdir() if entry.is_dir()}
    with tempfile.TemporaryDirectory(prefix="gh-pages-") as folder:
        site = Path(folder) / "site"
        run("git", "worktree", "add", "--quiet", str(site), "gh-pages")
        try:
            for entry in site.iterdir():
                if entry.is_dir() and entry.name != ".git" and entry.name not in keep:
                    shutil.rmtree(entry)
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
            for file in ROOT_FILES.rglob("*"):
                served = site / file.relative_to(ROOT_FILES)
                if file.is_file() and (version == DEV or not served.exists()):
                    served.parent.mkdir(parents=True, exist_ok=True)
                    shutil.copyfile(file, served)
            run("git", "-C", str(site), "add", "--all")
            staged = subprocess.run(["git", "-C", str(site), "diff", "--cached", "--quiet"])
            if staged.returncode != 0:
                run("git", "-C", str(site), "commit", "--quiet", "-m",
                    f"Point the addresses with no version at {default}")
        finally:
            run("git", "worktree", "remove", "--force", str(site))

if __name__ == "__main__":
    main()

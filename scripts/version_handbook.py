# countersign's scripts/version_handbook.py, as its main at 5988288 has it (#190,
# decision 24), with one change of zae-tunnel's own (ADR 0009): it also takes `dev`,
# main's handbook, which every push to main replaces. The archive's job runs it on a
# checkout of the release or of main: .github/workflows/handbook.yml.
"""Add one release, or main's handbook as dev, to mike's local gh-pages branch and
export the Pages artifact."""
import argparse
import html
import json
import os
from pathlib import Path
import subprocess

from packaging.version import Version

# The name main's handbook is archived under, which no release takes.
DEV = "dev"


def run(*command):
    subprocess.run(command, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("version", help=f"Release version without the leading v, or {DEV}")
    parser.add_argument("output", type=Path)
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

    args.output.mkdir(parents=True, exist_ok=False)
    archive = args.output / "handbook.tar"
    run("git", "archive", "gh-pages", "-o", str(archive))
    run("tar", "-xf", str(archive), "-C", str(args.output))
    archive.unlink()
    # Preserve unversioned deep links from the repository and registry READMEs: each
    # opens that page of the version an address with no version opens.
    for page in (args.output / default).rglob("index.html"):
        relative = page.relative_to(args.output / default)
        if relative == Path("index.html"):
            continue
        redirect = args.output / relative
        redirect.parent.mkdir(parents=True, exist_ok=True)
        url = os.path.relpath(page.parent, redirect.parent) + "/"
        redirect.write_text(
            '<!doctype html><meta charset="utf-8">'
            f'<script>location.replace({json.dumps(url)}+location.search+location.hash)</script>'
            f'<meta http-equiv="refresh" content="0;url={html.escape(url, quote=True)}">'
            f'<a href="{html.escape(url, quote=True)}">Open the current handbook</a>\n'
        )


if __name__ == "__main__":
    main()

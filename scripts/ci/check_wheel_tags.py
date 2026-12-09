"""Refuses a wheel whose platform tag PyPI would not take, and a Linux wheel that is not
``manylinux``, as the platform tags specification asks of a wheel given to the public
(#257, decision 9). It reads each tag from the wheel's name, as PyPI does, and leaves
any other file alone: ``scripts/ci/check-python-dist.sh`` runs it on what the release
builds, and checks the metadata of each with twine.

The platforms are those PyPI's upload takes for the four that a release builds for,
Linux on x86-64 and arm64, macOS on arm64 and Windows on x86-64, and the rest of
Windows and macOS (pypi/warehouse, ``warehouse/forklift/legacy.py``).

    python3 -I scripts/ci/check_wheel_tags.py <file>...
"""

from __future__ import annotations

import pathlib
import re
import sys

LINUX = re.compile(r"manylinux_\d+_\d+_(x86_64|i686|aarch64|armv7l|ppc64|ppc64le|s390x|riscv64)")
LEGACY_LINUX = re.compile(
    r"manylinux1_(x86_64|i686)|manylinux2010_(x86_64|i686)"
    r"|manylinux2014_(x86_64|i686|aarch64|armv7l|ppc64|ppc64le|s390x)"
)
MACOS = re.compile(
    r"macosx_\d+_\d+_(ppc|ppc64|i386|x86_64|arm64|intel|fat|fat3|fat64|universal|universal2)"
)
WINDOWS = re.compile(r"win32|win_amd64|win_arm64")
# {name}-{version}(-{build})?-{python}-{abi}-{platform}.whl
WHEEL = re.compile(r"[^-]+-[^-]+(-\d[^-]*)?-[^-]+-[^-]+-(?P<platform>[^-]+)\.whl")


def refusal(name: str) -> str | None:
    found = WHEEL.fullmatch(name)
    if not found:
        return "its name is not a wheel's"
    for platform in found["platform"].split("."):
        if not any(tag.fullmatch(platform) for tag in (LINUX, LEGACY_LINUX, MACOS, WINDOWS)) and platform != "any":
            return f"PyPI takes no wheel for the platform {platform}, and a Linux wheel is manylinux"
    return None


def main(files: list[str]) -> int:
    refused = 0
    for name in (pathlib.Path(file).name for file in files):
        if not name.endswith(".whl"):
            continue
        why = refusal(name)
        if why:
            print(f"::error::The wheel {name} would not be taken: {why}.")
            refused += 1
    return 1 if refused else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

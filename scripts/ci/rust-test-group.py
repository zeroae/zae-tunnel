"""Run independent Rust test executables concurrently on the Linux CI runner."""

from collections import defaultdict
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

CARGO = ["cargo", "test", "--workspace", "--locked"]


def test_groups():
    metadata = subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--no-deps", "--locked"]
    )
    owners = defaultdict(set)
    unit_args = ["--lib", "--bins"]
    for package in json.loads(metadata)["packages"]:
        # An explicit --lib also builds libraries that opt out of Rust tests,
        # including the Python extension. Respect those manifest settings.
        unit_targets = [
            t for t in package["targets"]
            if t["kind"][0] in {"lib", "bin", "cdylib", "proc-macro", "rlib", "staticlib", "dylib"}
        ]
        if unit_targets and any(not t["test"] for t in unit_targets):
            if any(t["test"] for t in unit_targets):
                return None
            unit_args.extend(["--exclude", package["name"]])
        for target in package["targets"]:
            if target["test"] and target["kind"] == ["test"]:
                owners[target["name"]].add(package["name"])
            elif target["test"] and target["kind"] in (["example"], ["bench"]):
                # Cargo can opt these targets into its default test run.
                return None

    groups = {"broker": [], "protocol": [], "clients": []}
    for name, packages in sorted(owners.items()):
        # A workspace-wide --test runs all targets with the given name.
        if "zae-tunnel-broker" in packages:
            group = "broker"
        elif "zae-tunnel-core" in packages:
            group = "protocol"
        else:
            group = "clients"
        groups[group].extend(["--test", name])
    groups["libraries and binaries"] = unit_args
    return groups


def main():
    groups = test_groups()
    if groups is None:
        return subprocess.run(CARGO).returncode
    # Build once with the normal workspace graph, including the examples.
    subprocess.run([*CARGO, "--no-run"], check=True)
    with TemporaryDirectory() as directory:
        def run(item):
            label, args = item
            path = Path(directory, label)
            with path.open("w") as output:
                status = subprocess.run(
                    [*CARGO, *args],
                    stdout=output,
                    stderr=subprocess.STDOUT,
                    env={**os.environ, "RUST_TEST_THREADS": "8"},
                ).returncode
            return label, status, path

        active = [(label, args) for label, args in groups.items() if args]
        with ThreadPoolExecutor(max_workers=len(active)) as pool:
            results = list(pool.map(run, active))
        for label, status, path in results:
            print(f"::group::{label} (exit {status})", flush=True)
            sys.stdout.buffer.write(path.read_bytes())
            print("::endgroup::", flush=True)
    if any(status for _, status, _ in results):
        return 1
    return subprocess.run([*CARGO, "--doc"]).returncode


if __name__ == "__main__":
    sys.exit(main())

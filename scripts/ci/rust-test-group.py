"""Pack Cargo's canonical Linux test executables and run one shard on a fresh runner."""

from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys

ROOT = Path.cwd()
OUTPUT = Path("target/ci-shards")
GROUPS = ("broker", "cli", "protocol", "other")


def group_for(package):
    return {
        "crates/zae-tunnel-broker": "broker",
        "crates/zae-tunnel": "cli",
        "crates/zae-tunnel-core": "protocol",
    }.get(package, "other")


def digest(path):
    checksum = hashlib.sha256()
    with path.open("rb") as data:
        while chunk := data.read(1024 * 1024):
            checksum.update(chunk)
    return checksum.hexdigest()


def pack():
    result = subprocess.run(
        ["cargo", "test", "--workspace", "--locked", "--no-run", "--message-format=json-render-diagnostics"],
        check=True, stdout=subprocess.PIPE, text=True,
    )
    OUTPUT.mkdir(parents=True, exist_ok=True)
    tests = {group: [] for group in GROUPS}
    files = {group: set() for group in GROUPS}
    for line in result.stdout.splitlines():
        item = json.loads(line)
        if item.get("reason") != "compiler-artifact" or not item.get("executable"):
            continue
        package = str(Path(item["manifest_path"]).parent.relative_to(ROOT))
        group = group_for(package)
        path = str(Path(item["executable"]).relative_to(ROOT))
        # Cargo also emits the ordinary programs invoked by integration tests.
        files[group].add(path)
        if item["profile"]["test"]:
            tests[group].append({"package": package, "executable": path})

    def archive(group):
        cases = tests[group]
        if not cases:
            raise ValueError(f"Empty test shard: {group}")
        plan = OUTPUT / f"{group}.json"
        plan.write_text(json.dumps({"root": str(ROOT), "tests": cases}))
        paths = sorted(files[group] | {str(plan)})
        bundle = OUTPUT / f"{group}.tar.zst"
        subprocess.run(
            ["tar", "-I", "zstd -1 -T1", "-cf", bundle, "--null", "-T", "-"],
            input=b"\0".join(os.fsencode(path) for path in paths) + b"\0", check=True,
        )
        checksum = digest(bundle)
        print(f"{group}: {len(cases)} test executables, {bundle.stat().st_size} bytes, SHA256 {checksum}", flush=True)
        return group, checksum

    with ThreadPoolExecutor(max_workers=len(GROUPS)) as pool:
        hashes = dict(pool.map(archive, GROUPS))
    if "GITHUB_OUTPUT" in os.environ:
        with open(os.environ["GITHUB_OUTPUT"], "a") as output:
            print("hashes=" + json.dumps(hashes), file=output)


def run():
    group = os.environ["TEST_GROUP"]
    if group not in GROUPS:
        raise ValueError(f"Unknown test shard: {group}")
    bundle = OUTPUT / f"{group}.tar.zst"
    if digest(bundle) != os.environ["EXPECTED_SHA256"]:
        raise ValueError("Downloaded archive differs from the producer")
    subprocess.run(["tar", "-xf", bundle], check=True)
    plan = json.loads((OUTPUT / f"{group}.json").read_text())
    # Cargo embeds paths to the source, child binaries and temp directory.
    if plan["root"] != str(ROOT):
        raise ValueError(f"Checkout must be at the producer path {plan['root']}")
    Path("target/tmp").mkdir(exist_ok=True)
    for case in plan["tests"]:
        executable = case["executable"]
        print(f"Running {case['package']} ({executable})", flush=True)
        subprocess.run([ROOT / executable], cwd=case["package"], check=True)


if __name__ == "__main__":
    if sys.argv[1:] == ["pack"]:
        pack()
    elif sys.argv[1:] == ["run"]:
        run()
    else:
        sys.exit("Expected pack or run")

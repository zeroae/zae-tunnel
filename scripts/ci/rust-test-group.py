"""Run a group of Cargo integration-test targets with workspace feature resolution."""

import json
import subprocess
import sys

group = sys.argv[1]
if group not in {"broker", "protocol", "clients"}:
    sys.exit(f"unknown Rust test group: {group}")

metadata = subprocess.check_output(
    ["cargo", "metadata", "--format-version", "1", "--no-deps", "--locked"]
)
owners = {}
for package in json.loads(metadata)["packages"]:
    for target in package["targets"]:
        if target["kind"] == ["test"]:
            owners.setdefault(target["name"], set()).add(package["name"])

# Cargo selects every integration target with the given name across the workspace.
# Assign shared names to one job so each program runs once.
args = []
for name, packages in sorted(owners.items()):
    if "zae-tunnel-broker" in packages:
        owner = "broker"
    elif "zae-tunnel-core" in packages:
        owner = "protocol"
    else:
        owner = "clients"
    if owner == group:
        args.extend(["--test", name])

if args:
    subprocess.run(["cargo", "test", "--workspace", "--locked", *args], check=True)

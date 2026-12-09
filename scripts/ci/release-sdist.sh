#!/usr/bin/env bash
# Builds the Python package's source distribution, zae_tunnel-<version>.tar.gz, into a
# folder for the release (.github/workflows/release-build.yml): what maturin packs, the
# binding, the workspace's crates it is built on, the lock file and the licence (#257,
# decision 9), with the lock file cut to those crates. maturin packs the workspace's
# whole lock file, which names crates the source distribution does not hold, so that a
# build of it with --locked stops (scripts/ci/test-python-sdist.sh). Cargo cuts it from
# what the checkout fetched, and every crate it keeps is at the version, source and
# checksum the workspace's locks. (A kept crate's list of dependencies loses those that
# only the crates left out turn on.) It adds two files maturin leaves out: the licence at
# the top, where its PKG-INFO names it and a build of it looks for it (maturin packs it
# only beside the binding's crate), and the version of AWS's client that the client
# names itself by, which it reads from outside its folder (crates/zae-tunnel-client/src/session.rs).
#
#   scripts/ci/release-sdist.sh <folder>
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
folder="${1:?usage: scripts/ci/release-sdist.sh <folder>}"
work="$root/target/python-sdist"
source "$root/scripts/python-venv.sh"

python_venv "$work/venv"
rm -rf "$work/out" "$work/unpacked"
mkdir -p "$work/out" "$work/unpacked" "$folder"
cargo fetch --locked --manifest-path "$root/Cargo.toml"
"$venv_bin/maturin" sdist --manifest-path "$root/crates/zae-tunnel-python/Cargo.toml" --out "$work/out"
built="$(echo "$work"/out/zae_tunnel-*.tar.gz)"
name="$(basename "$built" .tar.gz)"
tar -xzf "$built" -C "$work/unpacked"

# Below rust-toolchain.toml, so that rustup takes the pinned toolchain. The source
# distribution's Cargo.toml is a workspace of its own, which Cargo does not join to ours.
(
  cd "$work/unpacked/$name"
  cargo metadata --offline --format-version 1 >/dev/null
  cargo metadata --offline --locked --format-version 1 >/dev/null
)

# The archive maturin made, with the cut lock file in place of the whole one, and the
# two files it leaves out.
"$venv_bin/python" -I - "$built" "$work/unpacked/$name/Cargo.lock" "$root" "$folder/$name.tar.gz" \
  LICENSE upstream/aws-client/version.txt <<'EOF'
import gzip, io, pathlib, sys, tarfile, tomllib

built, cut, root, out, *outside = sys.argv[1:]
whole = pathlib.Path(root, "Cargo.lock")
crates = lambda path: {
    (p["name"], p["version"], p.get("source"), p.get("checksum"))
    for p in tomllib.load(open(path, "rb"))["package"]
}
changed = sorted(" ".join(filter(None, crate[:3])) for crate in crates(cut) - crates(whole))
if changed:
    sys.exit(f"::error::Cutting the lock file changed what it locks: {changed}")
lock = open(cut, "rb").read()
with tarfile.open(built) as old, gzip.GzipFile(out, "wb", mtime=0) as packed:
    with tarfile.open(fileobj=packed, mode="w", format=tarfile.PAX_FORMAT) as new:
        for info in old.getmembers():
            body = old.extractfile(info) if info.isfile() else None
            if info.name.count("/") == 1 and info.name.endswith("/Cargo.lock"):
                info.size, body = len(lock), io.BytesIO(lock)
            new.addfile(info, body)
            if info.name.count("/") == 1 and info.name.endswith("/PKG-INFO"):
                top, like = info.name.split("/")[0], info
        for path in outside:
            data = pathlib.Path(root, path).read_bytes()
            added = tarfile.TarInfo(f"{top}/{path}")
            added.size, added.mode, added.mtime = len(data), like.mode, like.mtime
            new.addfile(added, io.BytesIO(data))
EOF
echo "Built $folder/$name.tar.gz"

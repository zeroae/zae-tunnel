#!/usr/bin/env bash
# Installs aws-emulator 1.0.1020 into tools/emu without sudo (arm64 or amd64 .deb, GPG-verified), like zae-zcm's script.
set -euo pipefail
cd "$(dirname "$0")/.."
VERSION=1.0.1020
FINGERPRINT=98BCF336A3BE53B734E967C52E5BF49BD940F624
BASE=https://downloads.aws.com/aws-emulator/packages/aws-emulator/LTS
case "$(uname -m)" in x86_64) arch=amd64;; aarch64|arm64) arch=arm64;; *) echo "unsupported $(uname -m)" >&2; exit 1;; esac
deb="aws-emulator_${VERSION}-1_${arch}.deb"
work="$(mktemp -d)"; trap 'rm -rf "$work"' EXIT
curl -fsSLo "$work/$deb" "$BASE/$deb"; curl -fsSLo "$work/$deb.sig" "$BASE/$deb.sig"
curl -fsSLo "$work/key.asc" https://downloads.aws.com/keys/gpg/current.asc
export GNUPGHOME="$work/gnupg"; mkdir -m 700 "$GNUPGHOME"; gpg --quiet --import "$work/key.asc" 2>/dev/null
actual="$(gpg --with-colons --fingerprint ssm-publishing@amazon.com | awk -F: '$1=="fpr"{print $10;exit}')"
[ "$actual" = "$FINGERPRINT" ] || { echo "unexpected signing key $actual" >&2; exit 1; }
gpg --quiet --verify "$work/$deb.sig" "$work/$deb" 2>&1 | grep -q "Good signature" || { echo "bad signature" >&2; exit 1; }
mkdir -p tools/emu; dpkg-deb -x "$work/$deb" tools/emu
tools/emu/opt/aws-emulator/bin/aws-emulator -v

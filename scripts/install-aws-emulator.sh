#!/usr/bin/env bash
# Installs AWS's emulator, which the broker's tests run, at the one version named
# here, once its signature is checked. It needs no sudo, and Linux:
#
#   scripts/install-aws-emulator.sh
#
# The emulator goes where the tests look for it, in the user's own cache, so every
# checkout shares it. It takes 1.2 GB.
set -euo pipefail

VERSION=1.0.1020
# The key AWS signs the emulator with.
FINGERPRINT=98BCF336A3BE53B734E967C52E5BF49BD940F624

if [[ $(uname -s) != Linux ]]; then
  echo "the emulator is installed on Linux only" >&2
  exit 1
fi
case $(uname -m) in
  x86_64) arch=amd64 ;;
  aarch64) arch=arm64 ;;
  *)
    echo "there is no emulator for $(uname -m)" >&2
    exit 1
    ;;
esac

cache="${XDG_CACHE_HOME:-$HOME/.cache}/zae-tunnel"
installed="$cache/aws-emulator-$VERSION"
if [[ -d $installed ]]; then
  echo "$installed is there already"
  exit
fi

mkdir -p "$cache"
# In the cache, so that what is installed there is moved into its place whole.
work=$(mktemp -d "$cache/install.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
fetch() { curl --proto '=https' --tlsv1.2 -fsSL --retry 3 -o "$work/$2" "https://downloads.aws.com/$1/$2"; }
deb="aws-emulator_${VERSION}-1_$arch.deb"
fetch aws-emulator/packages/aws-emulator/LTS "$deb"
fetch aws-emulator/packages/aws-emulator/LTS "$deb.sig"
fetch keys/gpg current.asc

export GNUPGHOME="$work/gnupg"
mkdir -m 700 "$GNUPGHOME"
gpg --batch --quiet --import "$work/current.asc"
# Made by this key and no other: the file may hold more than one, and gpg takes a
# signature of any. The last field is the primary key's fingerprint.
signed=$(gpg --batch --status-fd 1 --verify "$work/$deb.sig" "$work/$deb" 2>/dev/null |
  awk '$2 == "VALIDSIG" { print $NF }') || true
if [[ $signed != "$FINGERPRINT" ]]; then
  echo "$deb is not signed by AWS's key $FINGERPRINT" >&2
  exit 1
fi

dpkg-deb -x "$work/$deb" "$work/root"
"$work/root/opt/aws-emulator/bin/aws-emulator" -v
mv -T "$work/root" "$installed"
echo "installed in $installed"

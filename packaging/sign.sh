#!/usr/bin/env bash
# Sign the files in a folder, then list their checksums. The key is in the GPG agent already.
#   packaging/sign.sh <folder> <key id>
set -euo pipefail
cd "$1"
sign() { gpg --batch --yes --local-user "$KEY" "$@"; }
KEY=$2
gpg --armor --export "$KEY" > release-signing-key.asc
for f in linux-*.{AppImage,AppImage.zsync,deb,flatpak,rpm,tar.gz}; do
  sign --armor --output "$f.asc" --detach-sign "$f"
done
for f in macos-*.{tar.gz,zip} android-cli-*.tar.gz; do
  sign --armor --output "$f.asc" --detach-sign "$f"
done
for f in linux-*.pkg.tar.zst; do sign --output "$f.sig" --detach-sign "$f"; done
for f in linux-*.oci-manifest.json; do sign --output "${f%-manifest.json}.sig" --detach-sign "$f"; done
find . -maxdepth 1 -type f ! -name 'SHA256SUMS*' -printf '%f\n' | sort | xargs sha256sum > SHA256SUMS.txt
sign --armor --output SHA256SUMS.txt.asc --detach-sign SHA256SUMS.txt

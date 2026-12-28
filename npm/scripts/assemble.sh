#!/usr/bin/env bash
# Builds the npm packages from the files of a GitHub release.
#   npm/scripts/assemble.sh <folder with the release files> <version, e.g. 0.1.0>
# Writes npm/out/<package>/ for each platform and for the caius-code wrapper. Nothing is published here.
set -euo pipefail
src=$(cd "$1" && pwd)
version=$2
here=$(cd "$(dirname "$0")/.." && pwd)
out="$here/out"
rm -rf "$out" && mkdir -p "$out"

extract() { # archive folder
  rm -rf "$2" && mkdir -p "$2"
  case "$1" in
    *.zip) unzip -q "$1" -d "$2" ;;
    *.tar.gz) tar xzf "$1" -C "$2" ;;
  esac
}

pack() { # package-name archive os cpu-list binary-file
  local name=$1 archive=$2 os=$3 cpu=$4 bin=$5 tmp found pkg
  tmp=$(mktemp -d)
  extract "$src/$archive" "$tmp"
  found=$(find "$tmp" -type f -name "$bin" | head -1)
  if [ -z "$found" ]; then
    echo "::error::$bin is not in $archive" >&2
    exit 1
  fi
  pkg="$out/$name"
  mkdir -p "$pkg/bin"
  cp "$found" "$pkg/bin/$bin"
  chmod +x "$pkg/bin/$bin"
  cat > "$pkg/package.json" <<JSON
{
  "name": "$name",
  "version": "$version",
  "description": "The caius program for this system. Used by caius-code.",
  "license": "MIT",
  "os": ["$os"],
  "cpu": [$cpu],
  "files": ["bin"],
  "repository": "https://github.com/mr-open-dev/Caius"
}
JSON
  rm -rf "$tmp"
  echo "built $name from $archive"
}

pack caius-code-linux-x64 linux-x86_64.tar.gz linux '"x64"' caius
pack caius-code-linux-arm64 linux-aarch64.tar.gz linux '"arm64"' caius
pack caius-code-windows-x64 windows-x64-portable.zip win32 '"x64"' caius.exe
pack caius-code-windows-arm64 windows-arm64-portable.zip win32 '"arm64"' caius.exe

cp -r "$here/caius-code" "$out/caius-code"
node -e '
const fs = require("fs");
const file = process.argv[1], v = process.argv[2];
const pkg = JSON.parse(fs.readFileSync(file, "utf8"));
pkg.version = v;
for (const k of Object.keys(pkg.optionalDependencies)) pkg.optionalDependencies[k] = v;
fs.writeFileSync(file, JSON.stringify(pkg, null, 2) + "\n");
' "$out/caius-code/package.json" "$version"
echo "wrapper caius-code $version ready"

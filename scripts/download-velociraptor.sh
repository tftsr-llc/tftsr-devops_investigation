#!/bin/bash
# Fetches the Velociraptor collectors TRCAA uploads to remote systems.
# They stay gzipped. Every file is checked against a pinned SHA-256.
#
# Usage: download-velociraptor.sh [destination directory]
# To upgrade: change VERSION and the hashes, and the source link in NOTICE.md.
set -euo pipefail

VERSION="0.77.6"
BASE_URL="${VELOCIRAPTOR_BASE_URL:-https://github.com/Velocidex/velociraptor/releases/download/v${VERSION}}"
DEST="${1:-$(cd "$(dirname "$0")/.." && pwd)/src-tauri/resources/velociraptor}"

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | cut -d' ' -f1
  else
    shasum -a 256 "$1" | cut -d' ' -f1
  fi
}

mkdir -p "$DEST"

# The whole folder is bundled, so nothing from another version may stay in it.
for file in "$DEST"/velociraptor-v*; do
  case "$file" in
    */velociraptor-v"$VERSION"-*) ;;
    *) rm -f "$file" ;;
  esac
done

while read -r expected asset; do
  name="velociraptor-v${VERSION}-${asset}"
  target="$DEST/$name"
  if [ -f "$target" ] && [ "$(sha256_of "$target")" = "$expected" ]; then
    echo "$name already present"
    continue
  fi
  rm -f "$target"
  curl -fsSL --retry 3 -o "$target.part" "$BASE_URL/$name"
  if [ "$(sha256_of "$target.part")" != "$expected" ]; then
    rm -f "$target.part"
    echo "checksum mismatch for $name" >&2
    exit 1
  fi
  mv "$target.part" "$target"
  echo "$name downloaded"
done <<'HASHES'
270751338f37a3fbdd8ff848ea9f655c2ae64024387367baf79e62d03c2fd464 darwin-amd64.gz
7ba49e9a08eed1977616a63552bc419b6476f5ff1553c2c459af1c48bd90df64 darwin-arm64.gz
468ad9e708e30155d3616d02ab50d9e5031d2b28b42cf6c456cc6761b43fbf5d linux-amd64-musl.gz
2249b5313b2f945465ce459159181d08839f760baa26f87900c79cb56b7744c2 linux-arm64.gz
851ea6880337a2a62b76abe43d5ce72bdbbbbf26c421db5c1e4253d70c31b1b6 windows-amd64.exe.gz
HASHES

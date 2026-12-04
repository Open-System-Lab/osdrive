#!/usr/bin/env bash
# osdrive installer — downloads the latest GitHub release binary for this machine.
#
#   curl -fsSL https://raw.githubusercontent.com/Open-System-Lab/osdrive/main/install.sh | bash
#
# Honours:
#   OSDRIVE_VERSION=v0.1.0   install a specific tag instead of latest
#   OSDRIVE_PREFIX=~/.local  install directory (binary lands in $PREFIX/bin)
set -euo pipefail

REPO="Open-System-Lab/osdrive"
PREFIX="${OSDRIVE_PREFIX:-$HOME/.local}"

case "$(uname -s)" in
  Linux) ;;
  *) echo "osdrive: only Linux is supported right now (got $(uname -s))" >&2; exit 1 ;;
esac

case "$(uname -m)" in
  x86_64|amd64)  ASSET="osdrive-linux-x86_64" ;;
  aarch64|arm64) ASSET="osdrive-linux-aarch64" ;;
  *) echo "osdrive: unsupported architecture $(uname -m)" >&2; exit 1 ;;
esac

TAG="${OSDRIVE_VERSION:-latest}"
if [ "$TAG" = "latest" ]; then
  BASE="https://github.com/$REPO/releases/latest/download"
else
  BASE="https://github.com/$REPO/releases/download/$TAG"
fi
URL="$BASE/$ASSET.tar.gz"
SUMFILE="$BASE/$ASSET.sha256"

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

echo "osdrive: fetching $URL"
curl -fsSL "$URL" -o "$TMP/osdrive.tar.gz"

if curl -fsSL "$SUMFILE" -o "$TMP/osdrive.sha256" 2>/dev/null; then
  expected="$(cut -d' ' -f1 < "$TMP/osdrive.sha256")"
  actual="$(cd "$TMP" && tar -xzf osdrive.tar.gz osdrive 2>/dev/null; sha256sum osdrive | cut -d' ' -f1)"
  if [ "$expected" != "$actual" ]; then
    echo "osdrive: checksum mismatch (expected $expected, got $actual)" >&2
    exit 1
  fi
  echo "osdrive: checksum ok"
else
  tar -xzf "$TMP/osdrive.tar.gz" -C "$TMP" osdrive
fi

mkdir -p "$PREFIX/bin"
install -m 0755 "$TMP/osdrive" "$PREFIX/bin/osdrive"
echo "osdrive: installed $("$PREFIX/bin/osdrive" --version 2>/dev/null || echo '(version flag pending)') -> $PREFIX/bin/osdrive"

case ":$PATH:" in
  *":$PREFIX/bin:"*) ;;
  *) echo "osdrive: add $PREFIX/bin to PATH to run it as 'osdrive'" ;;
esac

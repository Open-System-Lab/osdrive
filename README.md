# osdrive

A **provider-agnostic cloud drive client** in Rust + [GPUI](https://gpui.rs).
Google Drive is the first backend; Dropbox, OneDrive, S3 and WebDAV are meant to
slot in behind the same `Provider` trait without touching the UI.

Design and phasing: [`docs/PLAN.md`](docs/PLAN.md).

## Install (compiled binary)

One line, no Rust toolchain needed — picks the right build for your machine,
verifies the checksum, installs to `~/.local/bin`:

```bash
curl -fsSL https://raw.githubusercontent.com/Open-System-Lab/osdrive/main/install.sh | bash
```

Pin a version or change the target directory:

```bash
OSDRIVE_VERSION=v0.1.0 curl -fsSL .../install.sh | bash
OSDRIVE_PREFIX=/usr/local curl -fsSL .../install.sh | bash   # needs write access
```

Manual download (GitHub Releases):

| platform | asset |
|---|---|
| Linux x86_64 | `osdrive-linux-x86_64.tar.gz` |
| Linux aarch64 (arm64) | `osdrive-linux-aarch64.tar.gz` |

Each release ships a matching `.sha256`. Builds are produced by
[`.github/workflows/release.yml`](.github/workflows/release.yml) on every `v*`
tag, on native x86_64 and native arm64 runners (GPUI's native deps make real
cross-compilation a lie).

## Inline installer (for review before piping)

The `curl | bash` above runs `install.sh` from this repository. It is short enough
to read first:

```bash
#!/usr/bin/env bash
set -euo pipefail
REPO="Open-System-Lab/osdrive"
PREFIX="${OSDRIVE_PREFIX:-$HOME/.local}"

case "$(uname -m)" in
  x86_64|amd64)  ASSET="osdrive-linux-x86_64" ;;
  aarch64|arm64) ASSET="osdrive-linux-aarch64" ;;
  *) echo "unsupported arch $(uname -m)" >&2; exit 1 ;;
esac

BASE="https://github.com/$REPO/releases/latest/download"
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
curl -fsSL "$BASE/$ASSET.tar.gz"   -o "$TMP/osdrive.tar.gz"
curl -fsSL "$BASE/$ASSET.sha256"   -o "$TMP/osdrive.sha256"
tar -xzf "$TMP/osdrive.tar.gz" -C "$TMP" osdrive
[ "$(cut -d' ' -f1 < "$TMP/osdrive.sha256")" = "$(sha256sum "$TMP/osdrive" | cut -d' ' -f1)" ] \
  || { echo "checksum mismatch" >&2; exit 1; }
mkdir -p "$PREFIX/bin"
install -m 0755 "$TMP/osdrive" "$PREFIX/bin/osdrive"
echo "installed $PREFIX/bin/osdrive"
```

## Sign in

```bash
# first time: put the OAuth client JSON anywhere, then log in
osdrive auth login --client-secret ~/Downloads/client_secret.json
# tokens are stored in the OS keyring; on a headless box pass an explicit file
osdrive auth login --client-secret ./client.json --token-file ~/.config/osdrive/token.json
osdrive list
osdrive download <FILE_ID> ~/Downloads/out.pdf
```

The client file needs a `scope` key. Use the **full URI** — Google rejects the
short name with `400 invalid_scope`:

```json
{ "client_id": "…", "client_secret": "…", "token_uri": "https://oauth2.googleapis.com/token",
  "scope": "https://www.googleapis.com/auth/drive" }
```

Short names (`drive`, `drive.readonly`, `drive.file`) are expanded for you, so a
hand-written file keeps working; only the `scope` value changes.

`auth login` also mirrors that client JSON into the OS keyring, so a later
`osdrive list` / `browse` / `search` works from any directory even if the JSON file
itself is gone (a `./google.com` in a temp dir, for example).

`--client-secret` (alias `--client-file`) or `$OSDRIVE_GOOGLE_CLIENT` says where the
OAuth **client** JSON lives; `--token-file` says where the **tokens** live. Neither is
required to be the default `~/.config/osdrive/google.json` — that path is only a fallback.

## Build from source

GPUI needs the same native libraries Zed does (Wayland/X11, Vulkan, fontconfig,
xkbcommon). Debian/Ubuntu:

```bash
sudo apt-get install -y build-essential cmake clang lld pkg-config libssl-dev \
  libasound2-dev libfontconfig1-dev libfreetype-dev libvulkan-dev libvulkan1 \
  libxkbcommon-dev libxkbcommon-x11-dev libxkbfile-dev libwayland-dev \
  libx11-xcb-dev libxcb1-dev libxcursor-dev libxi-dev libxrandr-dev \
  libxinerama-dev libxext-dev libxfixes-dev libxrender-dev \
  libgl1-mesa-dev libegl1-mesa-dev  libgbm-dev libseat-dev \
  libgit2-dev libglib2.0-dev libva-dev libzstd-dev libsqlite3-dev \
  libdbus-1-dev libsecret-1-dev

cargo build --release
./target/release/osdrive            # headless: list | download <ID> <DEST> | auth login [--token-file <path>]; --gui for the window
```

Requirements: stable Rust, a Wayland or X11 session, a Vulkan-capable driver.
`libxkbcommon-x11` is the dependency people most often miss — the link error is
`cannot find -lxkbcommon-x11`.

## Status

| phase | state |
|---|---|
| P0 skeleton + GPUI window | **merged** (v0.1.x) |
| P1 Drive read-only browse/download | **merged + proven** (v0.2.0) |
| P2 upload + transfer queue | **merged** (PR #4) — queue + resumable transfers |
| P3 search + local index | **merged** (PR #5) — SQLite + FTS5 cache, `poll_changes` sync, remote merge |
| P4 second backend | **merged** (PR #6) — WebDAV (PROPFIND/GET/PUT/DELETE), proven against `rclone serve webdav` |

Execution is tracked on the Paperclip board (`opensystemlab`, prefix `OPE`) —
the plan PR was #1; cards reference it.

## License

MIT (see `LICENSE` once added).

#!/usr/bin/env bash
set -euo pipefail

# Non-interactive Linux environment setup for strom-widget.
# Windows developers already have native toolchains and do not need these steps.
if [ "$(uname -s)" != "Linux" ]; then
  echo "Non-Linux OS ($(uname -s)); skipping Linux cross-compile setup."
  exit 0
fi

CARGO_DENY_VERSION="0.22.3"
CARGO_DENY_SHA256="f035cdae94653ba549241b4ef9e442b35649e9f7f5c1ee462381571763a9ff8c"
CARGO_BIN_DIR="${CARGO_HOME:-$HOME/.cargo}/bin"

# Ensure Windows Rust targets are installed for cross-checking, clippy, and GNU cross-builds.
installed_targets="$(rustup target list --installed)"
for target in x86_64-pc-windows-msvc x86_64-pc-windows-gnu; do
  if ! printf '%s\n' "$installed_targets" | grep -qxF "$target"; then
    rustup target add "$target"
  fi
done

# Install cargo-deny (pinned version with SHA-256 verification) for license checks.
mkdir -p "$CARGO_BIN_DIR"
current_deny="$(cargo deny --version 2>/dev/null || true)"
if [ "$current_deny" != "cargo-deny $CARGO_DENY_VERSION" ]; then
  if [ "$(uname -m)" = "x86_64" ]; then
    tmp_dir="$(mktemp -d)"
    trap 'rm -rf "$tmp_dir"' EXIT
    url="https://github.com/EmbarkStudios/cargo-deny/releases/download/${CARGO_DENY_VERSION}/cargo-deny-${CARGO_DENY_VERSION}-x86_64-unknown-linux-musl.tar.gz"
    curl -fsSL -o "$tmp_dir/cargo-deny.tar.gz" "$url"
    actual_sha="$(sha256sum "$tmp_dir/cargo-deny.tar.gz" | awk '{print $1}')"
    if [ "$actual_sha" != "$CARGO_DENY_SHA256" ]; then
      echo "SHA-256 mismatch for cargo-deny: expected $CARGO_DENY_SHA256, got $actual_sha" >&2
      exit 1
    fi
    tar -xzf "$tmp_dir/cargo-deny.tar.gz" -C "$tmp_dir"
    install -m 0755 "$tmp_dir/cargo-deny-${CARGO_DENY_VERSION}-x86_64-unknown-linux-musl/cargo-deny" "$CARGO_BIN_DIR/cargo-deny"
    rm -rf "$tmp_dir"
    trap - EXIT
  else
    cargo install --locked cargo-deny --version "$CARGO_DENY_VERSION"
  fi
fi

# Install mingw-w64 and wine64 so Windows GNU binaries and unit tests can build and run on Linux.
if ! command -v x86_64-w64-mingw32-gcc >/dev/null 2>&1 || { ! command -v wine64 >/dev/null 2>&1 && [ ! -x /usr/lib/wine/wine64 ]; }; then
  SUDO=""
  if [ "$(id -u)" -ne 0 ] && command -v sudo >/dev/null 2>&1; then
    SUDO="sudo"
  fi
  $SUDO apt-get update -qq
  $SUDO env DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends gcc-mingw-w64-x86-64 wine64
fi

# Resolve wine64 path and persist runner/Wine env vars for non-interactive shells.
WINE_BIN="$(command -v wine64 || true)"
if [ -z "$WINE_BIN" ]; then
  WINE_BIN="/usr/lib/wine/wine64"
fi

BASHRC="$HOME/.bashrc"
touch "$BASHRC"
sed -i '/case \$- in/,/esac/d' "$BASHRC" 2>/dev/null || true

if ! printf '%s' ":$PATH:" | grep -q ":$CARGO_BIN_DIR:"; then
  path_line="export PATH=\"$CARGO_BIN_DIR:\$PATH\""
  grep -qxF "$path_line" "$BASHRC" || echo "$path_line" >> "$BASHRC"
fi

for export_line in \
  "export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUNNER=$WINE_BIN" \
  "export WINEDEBUG=-all" \
  'export WINEDLLOVERRIDES="mscoree,mshtml="'; do
  grep -qxF "$export_line" "$BASHRC" || echo "$export_line" >> "$BASHRC"
done

# Pre-fetch locked dependencies for both Windows targets.
cargo fetch --locked --target x86_64-pc-windows-msvc --target x86_64-pc-windows-gnu

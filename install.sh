#!/usr/bin/env sh
# Primatha (prmth) installer for Linux and macOS
# Usage: curl -fsSL https://raw.githubusercontent.com/primathaa/PRIMATHA-CLI/main/install.sh | sh
set -eu

REPO="${PRMTH_REPO:-primathaa/PRIMATHA-CLI}"
INSTALL_DIR="${PRMTH_INSTALL_DIR:-$HOME/.local/bin}"
VERSION="${PRMTH_VERSION:-latest}"

OS="$(uname -s)"
ARCH="$(uname -m)"

case "$OS" in
  Linux)  OS_KEY="linux" ;;
  Darwin) OS_KEY="darwin" ;;
  *)
    echo "Unsupported OS: $OS (use install.ps1 on Windows)" >&2
    exit 1
    ;;
esac

case "$ARCH" in
  x86_64|amd64)  ARCH_KEY="x64" ;;
  arm64|aarch64) ARCH_KEY="arm64" ;;
  *)
    echo "Unsupported architecture: $ARCH" >&2
    exit 1
    ;;
esac

ASSET="prmth-${OS_KEY}-${ARCH_KEY}.tar.gz"

if [ "$VERSION" = "latest" ]; then
  URL="https://github.com/${REPO}/releases/latest/download/${ASSET}"
else
  URL="https://github.com/${REPO}/releases/download/${VERSION}/${ASSET}"
fi

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

echo "◆ Installing prmth (${OS_KEY}/${ARCH_KEY})..."
echo "  Downloading ${URL}"
curl -fsSL "$URL" -o "${TMP_DIR}/${ASSET}"

tar -xzf "${TMP_DIR}/${ASSET}" -C "$TMP_DIR"

mkdir -p "$INSTALL_DIR"
BIN_SRC=""
if [ -f "${TMP_DIR}/prmth" ]; then
  BIN_SRC="${TMP_DIR}/prmth"
elif [ -f "${TMP_DIR}/primatha" ]; then
  BIN_SRC="${TMP_DIR}/primatha"
else
  echo "Error: binary not found inside ${ASSET}" >&2
  exit 1
fi

install -m 755 "$BIN_SRC" "${INSTALL_DIR}/prmth"
ln -sf "${INSTALL_DIR}/prmth" "${INSTALL_DIR}/primatha"

# Install bundled skills if included in the release archive
if [ -d "${TMP_DIR}/skills" ]; then
  PRIMATHA_HOME="${PRIMATHA_HOME:-$HOME/.primatha}"
  mkdir -p "${PRIMATHA_HOME}/skills"
  cp -rn "${TMP_DIR}/skills/." "${PRIMATHA_HOME}/skills/" 2>/dev/null || cp -r "${TMP_DIR}/skills/." "${PRIMATHA_HOME}/skills/"
fi

echo "✓ Installed prmth & primatha to ${INSTALL_DIR}"

case ":$PATH:" in
  *":${INSTALL_DIR}:"*)
    echo "  Run: prmth --help"
    ;;
  *)
    echo ""
    echo "  Add ${INSTALL_DIR} to your PATH:"
    echo "    export PATH=\"${INSTALL_DIR}:\$PATH\""
    ;;
esac

#!/usr/bin/env bash
set -euo pipefail

# Tetusic installer — supports one-line remote install from GitHub Releases
# as well as local builds (--from-source) and uninstallation (--uninstall).
#
# Quick install:
#   curl -fsSL https://raw.githubusercontent.com/exikun00/tetusic/main/install.sh | bash

REPO="${TETUSIC_REPO:-exikun00/tetusic}"
VERSION="${TETUSIC_VERSION:-latest}"
SYSTEM_INSTALL=0
UNINSTALL=0
FROM_SOURCE=0
NO_DESKTOP=0
CUSTOM_BIN_DIR=""

if [[ -t 1 && -z "${NO_COLOR:-}" ]]; then
  C_PURPLE='\033[1;35m'
  C_GREEN='\033[1;32m'
  C_YELLOW='\033[1;33m'
  C_RED='\033[1;31m'
  C_MUTED='\033[0;90m'
  C_RESET='\033[0m'
else
  C_PURPLE='' C_GREEN='' C_YELLOW='' C_RED='' C_MUTED='' C_RESET=''
fi

info()  { printf "%b==>%b %s\n" "$C_PURPLE" "$C_RESET" "$*"; }
ok()    { printf "%b[OK]%b %s\n" "$C_GREEN" "$C_RESET" "$*"; }
warn()  { printf "%b[WARN]%b %s\n" "$C_YELLOW" "$C_RESET" "$*" >&2; }
err()   { printf "%b[ERROR]%b %s\n" "$C_RED" "$C_RESET" "$*" >&2; exit 1; }

usage() {
  cat <<'EOF'
Tetusic Installer

Usage:
  curl -fsSL https://raw.githubusercontent.com/exikun00/tetusic/main/install.sh | bash
  curl -fsSL https://raw.githubusercontent.com/exikun00/tetusic/main/install.sh | bash -s -- [OPTIONS]
  ./install.sh [OPTIONS]

Options:
  --system             Install system-wide to /usr/local/bin and /usr/local/share (requires sudo/root)
  --version <TAG>      Install a specific release tag (e.g. v1.0.0). Default: latest
  --bin-dir <DIR>      Custom directory for the tetusic binary
  --no-desktop         Skip .desktop entry and hicolor icons installation (useful on servers)
  --from-source        Compile locally with 'cargo build --release' instead of downloading a release
  --uninstall          Remove the tetusic binary, .desktop entry, and installed icons
  -h, --help           Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --system)
      SYSTEM_INSTALL=1
      shift
      ;;
    --version)
      [[ $# -ge 2 ]] || err "--version requires a value (e.g. v1.0.0)"
      VERSION="$2"
      shift 2
      ;;
    --version=*)
      VERSION="${1#*=}"
      shift
      ;;
    --bin-dir)
      [[ $# -ge 2 ]] || err "--bin-dir requires a directory path"
      CUSTOM_BIN_DIR="$2"
      shift 2
      ;;
    --bin-dir=*)
      CUSTOM_BIN_DIR="${1#*=}"
      shift
      ;;
    --no-desktop)
      NO_DESKTOP=1
      shift
      ;;
    --from-source)
      FROM_SOURCE=1
      shift
      ;;
    --uninstall)
      UNINSTALL=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      err "Unknown option: $1 (use --help for usage)"
      ;;
  esac
done

if [[ -n "$CUSTOM_BIN_DIR" ]]; then
  BIN_DIR="$CUSTOM_BIN_DIR"
elif [[ "$SYSTEM_INSTALL" -eq 1 ]]; then
  BIN_DIR="/usr/local/bin"
else
  BIN_DIR="${HOME}/.local/bin"
fi

if [[ "$SYSTEM_INSTALL" -eq 1 ]]; then
  DESKTOP_FLAGS=("--system")
else
  DESKTOP_FLAGS=()
fi

BIN_PATH="${BIN_DIR}/tetusic"

if [[ "$SYSTEM_INSTALL" -eq 1 && "$(id -u)" -ne 0 ]]; then
  err "--system requires root privileges. Run again with sudo."
fi

# Uninstall flow
if [[ "$UNINSTALL" -eq 1 ]]; then
  if [[ -x "$BIN_PATH" ]]; then
    "$BIN_PATH" desktop uninstall ${DESKTOP_FLAGS[@]+"${DESKTOP_FLAGS[@]}"} || true
    rm -f "$BIN_PATH"
    ok "Removed binary and desktop integration: $BIN_PATH"
  else
    warn "Binary not found at $BIN_PATH"
  fi
  exit 0
fi

detect_arch() {
  local os arch
  os="$(uname -s)"
  [[ "$os" == "Linux" ]] || err "Unsupported OS '$os'. Tetusic prebuilt releases currently target Linux."

  arch="$(uname -m)"
  case "$arch" in
    x86_64|amd64)  echo "x86_64" ;;
    aarch64|arm64) echo "aarch64" ;;
    *) err "Unsupported architecture '$arch'. Supported: x86_64, aarch64 (or build with --from-source)." ;;
  esac
}

download_file() {
  local url="$1"
  local dest="$2"
  if command -v curl >/dev/null 2>&1; then
    curl -fL --retry 3 --retry-delay 2 --progress-bar "$url" -o "$dest"
  elif command -v wget >/dev/null 2>&1; then
    wget -q --show-progress -O "$dest" "$url"
  else
    err "Neither 'curl' nor 'wget' was found. Please install one of them first."
  fi
}

verify_checksum() {
  local archive="$1"
  local sums_file="$2"
  local archive_name expected actual
  archive_name="$(basename "$archive")"
  expected="$(awk -v name="$archive_name" '$2 == name || $2 == ("*" name) { print $1; exit }' "$sums_file")"
  if [[ -z "$expected" ]]; then
    warn "Checksum entry for '$archive_name' not found in SHA256SUMS.txt; skipping verification."
    return 0
  fi

  if command -v sha256sum >/dev/null 2>&1; then
    actual="$(sha256sum "$archive" | awk '{print $1}')"
  elif command -v shasum >/dev/null 2>&1; then
    actual="$(shasum -a 256 "$archive" | awk '{print $1}')"
  else
    warn "No sha256sum/shasum tool found; skipping checksum verification."
    return 0
  fi

  if [[ "$actual" != "$expected" ]]; then
    err "SHA-256 checksum mismatch for $archive_name! Expected $expected, got $actual."
  fi
  ok "SHA-256 checksum verified."
}

mkdir -p "$BIN_DIR"

if [[ "$FROM_SOURCE" -eq 1 ]]; then
  command -v cargo >/dev/null 2>&1 || err "'cargo' is required for --from-source."
  [[ -f "Cargo.toml" ]] || err "Run --from-source from the root of the tetusic repository."
  info "Building Tetusic from source (release)..."
  cargo build --release
  info "Installing binary to ${BIN_PATH}..."
  install -m 0755 "target/release/tetusic" "$BIN_PATH"
else
  ARCH="$(detect_arch)"
  ASSET="tetusic-linux-${ARCH}.tar.gz"

  if [[ "$VERSION" == "latest" ]]; then
    BASE_URL="https://github.com/${REPO}/releases/latest/download"
  else
    TAG="$VERSION"
    [[ "$TAG" == v* ]] || TAG="v${TAG}"
    BASE_URL="https://github.com/${REPO}/releases/download/${TAG}"
  fi

  TMP_DIR="$(mktemp -d)"
  trap 'rm -rf "$TMP_DIR"' EXIT

  info "Downloading Tetusic (${VERSION}, linux/${ARCH})..."
  download_file "${BASE_URL}/${ASSET}" "${TMP_DIR}/${ASSET}"

  if download_file "${BASE_URL}/SHA256SUMS.txt" "${TMP_DIR}/SHA256SUMS.txt" 2>/dev/null; then
    verify_checksum "${TMP_DIR}/${ASSET}" "${TMP_DIR}/SHA256SUMS.txt"
  else
    warn "Could not download SHA256SUMS.txt; continuing without checksum verification."
  fi

  info "Extracting and installing binary to ${BIN_PATH}..."
  tar -xzf "${TMP_DIR}/${ASSET}" -C "$TMP_DIR"
  [[ -f "${TMP_DIR}/tetusic" ]] || err "Release archive did not contain the 'tetusic' binary."
  install -m 0755 "${TMP_DIR}/tetusic" "$BIN_PATH"
fi

if [[ "$NO_DESKTOP" -eq 0 ]]; then
  info "Installing hicolor icons and tetusic.desktop..."
  "$BIN_PATH" desktop install ${DESKTOP_FLAGS[@]+"${DESKTOP_FLAGS[@]}"} --exec "$BIN_PATH"
fi

echo ""
ok "Tetusic installed successfully!"
printf "   %bBinary:%b  %s\n" "$C_MUTED" "$C_RESET" "$BIN_PATH"
printf "   %bVersion:%b %s\n" "$C_MUTED" "$C_RESET" "$("$BIN_PATH" --version | head -n 1)"

if [[ ":$PATH:" != *":$BIN_DIR:"* ]]; then
  echo ""
  warn "'$BIN_DIR' is not currently in your PATH."
  echo "   Add this line to your ~/.bashrc or ~/.zshrc:"
  echo "     export PATH=\"$BIN_DIR:\$PATH\""
fi

if ! command -v yt-dlp >/dev/null 2>&1; then
  echo ""
  warn "'yt-dlp' was not found in PATH. Install it with: pip install --user -U yt-dlp"
fi
if ! command -v ffmpeg >/dev/null 2>&1; then
  warn "'ffmpeg' was not found in PATH. Install it via your distribution package manager."
fi

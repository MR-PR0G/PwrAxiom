#!/usr/bin/env bash
# Power Axiom one-line installer/uninstaller bootstrap.
# Downloads the latest release archive (no git required) and runs its installer.
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/MR-PR0G/PwrAxiom/main/install.sh | sudo bash
#   curl -fsSL https://raw.githubusercontent.com/MR-PR0G/PwrAxiom/main/install.sh | sudo bash -s -- --uninstall
set -euo pipefail

REPO="MR-PR0G/PwrAxiom"
API_URL="${PWR_AXIOM_RELEASE_API:-https://api.github.com/repos/${REPO}/releases/latest}"

if [ "${EUID:-$(id -u)}" -ne 0 ]; then
    if [ -f "$0" ] && command -v sudo >/dev/null 2>&1; then
        exec sudo bash "$0" "$@"
    fi
    echo "Error: run this installer as root, for example:" >&2
    echo "  curl -fsSL https://raw.githubusercontent.com/${REPO}/main/install.sh | sudo bash" >&2
    exit 1
fi

if ! command -v curl >/dev/null 2>&1 && ! command -v wget >/dev/null 2>&1; then
    echo "Error: curl or wget is required to download Power Axiom." >&2
    exit 1
fi

ARCH="$(uname -m)"
case "$ARCH" in
    x86_64|amd64) ;;
    *)
        echo "Error: this release only provides x86_64 binaries (detected: $ARCH)." >&2
        echo "Build from source instead: https://github.com/${REPO}#-build-from-source" >&2
        exit 1
        ;;
esac

fetch() {
    local url="$1"
    if command -v curl >/dev/null 2>&1; then
        curl -fsSL --connect-timeout 20 "$url"
    else
        wget -qO- --timeout=20 "$url"
    fi
}

download() {
    local url="$1"
    local dest="$2"
    if command -v curl >/dev/null 2>&1; then
        curl -fL --retry 3 --connect-timeout 20 -o "$dest" "$url"
    else
        wget -q --timeout=20 -O "$dest" "$url"
    fi
}

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

echo "Resolving latest Power Axiom release..."
JSON="$(fetch "$API_URL" 2>/dev/null || true)"
TAG="$(printf '%s\n' "$JSON" | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n1 || true)"
ASSET_URL="$(printf '%s\n' "$JSON" | grep -oE '"browser_download_url"[[:space:]]*:[[:space:]]*"[^"]+"' | sed -E 's|.*"(https?://[^"]+)"|\1|' | grep -E '/pwraxiom-v[^/]+-x86_64\.tar\.gz$' | head -n1 || true)"
SHA_URL="$(printf '%s\n' "$JSON" | grep -oE '"browser_download_url"[[:space:]]*:[[:space:]]*"[^"]+"' | sed -E 's|.*"(https?://[^"]+)"|\1|' | grep -E '/pwraxiom-v[^/]+-x86_64\.tar\.gz\.sha256$' | head -n1 || true)"

if [ -z "$TAG" ]; then
    if command -v curl >/dev/null 2>&1; then
        FINAL_URL="$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/${REPO}/releases/latest" 2>/dev/null || true)"
        TAG="${FINAL_URL##*/}"
    elif command -v wget >/dev/null 2>&1; then
        LOCATION="$(wget -q --spider --server-response "https://github.com/${REPO}/releases/latest" 2>&1 | awk '/^[[:space:]]*Location:/{print $2}' | tr -d '\r' | head -n1 || true)"
        TAG="${LOCATION##*/}"
    fi
fi

if [ -z "$ASSET_URL" ] && [ -n "$TAG" ] && [ "$TAG" != "latest" ]; then
    ASSET_NAME="pwraxiom-${TAG}-x86_64.tar.gz"
    BASE_URL="https://github.com/${REPO}/releases/download/${TAG}"
    ASSET_URL="${BASE_URL}/${ASSET_NAME}"
    SHA_URL="${BASE_URL}/${ASSET_NAME}.sha256"
fi

if [ -z "$ASSET_URL" ] || [ -z "$TAG" ] || [ "$TAG" = "latest" ]; then
    echo "Error: could not resolve the latest Power Axiom release from GitHub." >&2
    echo "Check your network connection or install from a source checkout:" >&2
    echo "  git clone https://github.com/${REPO}.git" >&2
    exit 1
fi

TARBALL_NAME="$(basename "$ASSET_URL")"
TARBALL_PATH="${TMP_DIR}/${TARBALL_NAME}"
echo "Downloading ${TAG} (${TARBALL_NAME})..."
download "$ASSET_URL" "$TARBALL_PATH"

if [ -n "$SHA_URL" ]; then
    SHA_PATH="${TARBALL_PATH}.sha256"
    if download "$SHA_URL" "$SHA_PATH" 2>/dev/null; then
        if command -v sha256sum >/dev/null 2>&1; then
            echo "Verifying SHA-256 checksum..."
            if ! (cd "$TMP_DIR" && sha256sum -c "$(basename "$SHA_PATH")"); then
                echo "Error: checksum verification failed; aborting." >&2
                exit 1
            fi
        else
            echo "Warning: sha256sum not found; skipping checksum verification." >&2
        fi
    else
        echo "Warning: checksum file could not be downloaded; continuing without verification." >&2
    fi
fi

echo "Extracting..."
tar -xzf "$TARBALL_PATH" -C "$TMP_DIR"
EXTRACT_DIR="${TMP_DIR}/${TARBALL_NAME%.tar.gz}"
if [ ! -f "${EXTRACT_DIR}/installer.sh" ]; then
    echo "Error: installer.sh not found inside ${TARBALL_NAME}." >&2
    exit 1
fi

cd "$EXTRACT_DIR"
chmod +x installer.sh 2>/dev/null || true
echo "Running Power Axiom installer ${TAG}..."
if [ -t 0 ]; then
    bash ./installer.sh "$@"
elif ( : < /dev/tty ) 2>/dev/null; then
    bash ./installer.sh "$@" < /dev/tty
else
    bash ./installer.sh "$@" < /dev/null
fi

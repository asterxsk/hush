#!/usr/bin/env bash
set -euo pipefail

# Build & package Hush for Linux:
#   - Portable archive: dist/hush-<version>-linux-<arch>.tar.gz (with Vulkan+CPU libs, Silero VAD, install.sh)
#   - Debian package:   dist/hush_<version>_<deb_arch>.deb (when dpkg-deb is available)
#
# System build prerequisites (Ubuntu/Debian):
#   sudo apt-get install -y build-essential pkg-config libgtk-3-dev libwebkit2gtk-4.1-dev \
#       libayatana-appindicator3-dev libasound2-dev libx11-dev libxdo-dev curl tar

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$SCRIPT_DIR"

HOST_ARCH="$(uname -m)"
CHECK_ONLY=false

while [[ $# -gt 0 ]]; do
    case "$1" in
        --check)
            CHECK_ONLY=true
            shift
            ;;
        *)
            echo "Unknown option: $1" >&2
            exit 1
            ;;
    esac
done

case "$HOST_ARCH" in
    x86_64|amd64)
        LINUX_ARCH="x86_64"
        DEB_ARCH="amd64"
        NATIVE_TAR="transcribe-native-0.5.2-linux-x86_64-cpu-vulkan.tar.gz"
        NATIVE_SHA="f1180f3f4f533cceb2771931c6c4183f0f4e45443988892c9163dcfe656ac439"
        ;;
    aarch64|arm64)
        LINUX_ARCH="aarch64"
        DEB_ARCH="arm64"
        NATIVE_TAR="transcribe-native-0.5.2-linux-aarch64-cpu-vulkan.tar.gz"
        NATIVE_SHA="76ed08e7625a3d677e30249714af50be9297c78761bcc5f247a7f11ad03a061f"
        ;;
    *)
        echo "Unsupported Linux arch: $HOST_ARCH" >&2
        exit 1
        ;;
esac

APP_VERSION="$(sed -nE 's/^version[[:space:]]*=[[:space:]]*"([^"]+)"/\1/p' Cargo.toml | head -n 1)"
APP_VERSION="${APP_VERSION:-0.2.3}"

echo "==> Building Hush v${APP_VERSION} for Linux (${LINUX_ARCH})"

# 1. Build Coss UI frontend
echo "==> Building frontend..."
(
    cd frontend
    if [[ ! -d node_modules ]]; then
        npm ci --no-audit --no-fund 2>/dev/null || npm install --no-audit --no-fund
    fi
    npm run build
)

# 2. Prepare transcribe.cpp v0.5.2 Linux Vulkan + CPU dynamic-backends prefix
VK_PREFIX="${SCRIPT_DIR}/target/native/linux-vulkan"
VK_LIB="${VK_PREFIX}/lib"
VK_MANIFEST="${VK_LIB}/transcribe-link.json"

if [[ ! -f "$VK_MANIFEST" ]]; then
    mkdir -p "${SCRIPT_DIR}/target"
    TAR_PATH="${SCRIPT_DIR}/target/${NATIVE_TAR}"
    if [[ ! -f "$TAR_PATH" ]]; then
        echo "==> Downloading ${NATIVE_TAR}..."
        curl -fsSL "https://github.com/handy-computer/transcribe.cpp/releases/download/v0.5.2/${NATIVE_TAR}" -o "$TAR_PATH"
    fi
    ACTUAL_SHA="$(sha256sum "$TAR_PATH" | awk '{print $1}')"
    if [[ "$ACTUAL_SHA" != "$NATIVE_SHA" ]]; then
        rm -f "$TAR_PATH"
        echo "transcribe.cpp Linux package SHA-256 mismatch!" >&2
        exit 1
    fi

    RAW_EXTRACT="${SCRIPT_DIR}/target/native/linux-vulkan-raw"
    rm -rf "$RAW_EXTRACT"
    mkdir -p "$RAW_EXTRACT"
    tar -xzf "$TAR_PATH" -C "$RAW_EXTRACT"

    RAW_DIR="$(find "$RAW_EXTRACT" -maxdepth 2 -name 'libtranscribe.so*' -printf '%h\n' | head -n 1)"
    if [[ -z "$RAW_DIR" ]]; then
        echo "Extracted archive is missing libtranscribe.so" >&2
        exit 1
    fi

    cargo fetch --locked >/dev/null 2>&1 || cargo fetch >/dev/null 2>&1 || true
    CARGO_HOME_DIR="${CARGO_HOME:-$HOME/.cargo}"
    CACHED_HEADER="$(find "${CARGO_HOME_DIR}/registry/src" -path '*transcribe-cpp-sys-0.5.2*/include/transcribe.h' 2>/dev/null | head -n 1)"
    if [[ -z "$CACHED_HEADER" ]]; then
        echo "transcribe-cpp-sys-0.5.2 headers were not found in Cargo registry cache." >&2
        exit 1
    fi
    INCLUDE_SRC="$(dirname "$CACHED_HEADER")"

    mkdir -p "${VK_LIB}" "${VK_PREFIX}/include" "${VK_PREFIX}/licenses"
    cp -a "${RAW_DIR}"/lib*.so* "${VK_LIB}/"
    cp -a "${INCLUDE_SRC}/." "${VK_PREFIX}/include/"
    if [[ -d "${RAW_DIR}/licenses" ]]; then
        cp -a "${RAW_DIR}/licenses/." "${VK_PREFIX}/licenses/"
    fi

    # Ensure unversioned libtranscribe.so symlink exists for linker
    if [[ ! -e "${VK_LIB}/libtranscribe.so" ]]; then
        SO_TARGET="$(basename "$(ls "${VK_LIB}"/libtranscribe.so.* | head -n 1)")"
        ln -sf "$SO_TARGET" "${VK_LIB}/libtranscribe.so"
    fi

    cat > "$VK_MANIFEST" <<EOF
{
  "version": "0.5.2",
  "commit": "unknown",
  "shared": true,
  "backend_dl": true,
  "module_dir": "lib",
  "backends": ["vulkan", "cpu"],
  "metal_embed": false,
  "include_dir": "include",
  "lib_dir": "lib",
  "libraries": ["transcribe"],
  "library_paths": [],
  "system_libs": [],
  "frameworks": [],
  "link_flags": []
}
EOF
fi

# 3. Download & verify Silero VAD v6.2 GGUF
VAD_DIR="assets/models"
VAD_PATH="${VAD_DIR}/silero-vad-v6.2-F32.gguf"
VAD_SHA="0d871a800c420fdd5d1b17a3aea4296d1c39608f0ff4a9295eb76457eb1c88e6"
mkdir -p "$VAD_DIR"
if [[ ! -f "$VAD_PATH" ]]; then
    echo "==> Downloading Silero VAD v6.2 GGUF..."
    curl -fsSL "https://huggingface.co/handy-computer/silero-vad-v6.2-gguf/resolve/main/silero-vad-v6.2-F32.gguf" -o "$VAD_PATH"
fi
ACTUAL_VAD_SHA="$(sha256sum "$VAD_PATH" | awk '{print $1}')"
if [[ "$ACTUAL_VAD_SHA" != "$VAD_SHA" ]]; then
    rm -f "$VAD_PATH"
    echo "Silero VAD v6.2 SHA-256 verification failed!" >&2
    exit 1
fi

export TRANSCRIBE_DIR="$VK_PREFIX"

if [[ "$CHECK_ONLY" == "true" ]]; then
    cargo check --features dynamic-backends
    echo "Check completed cleanly."
    exit 0
fi

echo "==> Compiling stripped hush-cleanup worker..."
LLAMA_COMMIT="4c1a0af40d88c7fbb3b15c85bf2e8016d1d5b64c"
LLAMA_DIR="${SCRIPT_DIR}/target/native"
LLAMA_TAR="${LLAMA_DIR}/llama-${LLAMA_COMMIT}.tar.gz"
LLAMA_SRC="${LLAMA_DIR}/llama.cpp-${LLAMA_COMMIT}"
mkdir -p "$LLAMA_DIR"
if [[ ! -d "$LLAMA_SRC" ]]; then
    if [[ ! -f "$LLAMA_TAR" ]]; then
        curl -fsSL "https://github.com/ggml-org/llama.cpp/archive/${LLAMA_COMMIT}.tar.gz" -o "$LLAMA_TAR"
    fi
    tar -xzf "$LLAMA_TAR" -C "$LLAMA_DIR"
fi
CLEANUP_BUILD="${LLAMA_DIR}/cleanup-linux-build"
cmake -S "${SCRIPT_DIR}/native/hush-cleanup" -B "$CLEANUP_BUILD" \
    -DCMAKE_BUILD_TYPE=Release \
    "-DLLAMA_SRC_DIR=${LLAMA_SRC}"
cmake --build "$CLEANUP_BUILD" --parallel "$(nproc 2>/dev/null || echo 4)"
CLEANUP_BIN="${CLEANUP_BUILD}/hush-cleanup"

# 4. Build release binary
echo "==> Compiling Rust release binary..."
cargo build --release --features dynamic-backends -p hush

# 5. Assemble portable bundle
DIST_DIR="dist"
STAGE_DIR="${DIST_DIR}/hush-${APP_VERSION}-linux-${LINUX_ARCH}"
rm -rf "$STAGE_DIR"
mkdir -p "${STAGE_DIR}/models" "${STAGE_DIR}/licenses"

cp "target/release/hush" "${STAGE_DIR}/hush"
chmod +x "${STAGE_DIR}/hush"
cp "$CLEANUP_BIN" "${STAGE_DIR}/hush-cleanup"
chmod +x "${STAGE_DIR}/hush-cleanup"
cp -a "${VK_LIB}"/lib*.so* "${STAGE_DIR}/"
cp "$VAD_PATH" "${STAGE_DIR}/models/silero-vad-v6.2-F32.gguf"
cp "assets/hush-256.png" "${STAGE_DIR}/hush.png"
cp "LICENSE" "${STAGE_DIR}/LICENSE"
if [[ -d "${VK_PREFIX}/licenses" ]]; then
    cp -a "${VK_PREFIX}/licenses/." "${STAGE_DIR}/licenses/"
fi

cat > "${STAGE_DIR}/install.sh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PREFIX="${HOME}/.local"
APP_DIR="${PREFIX}/lib/hush"
mkdir -p "${PREFIX}/bin" "${APP_DIR}" "${PREFIX}/share/applications" "${PREFIX}/share/icons/hicolor/256x256/apps"
cp -a "${SCRIPT_DIR}/hush" "${SCRIPT_DIR}/hush-cleanup" "${SCRIPT_DIR}"/lib*.so* "${SCRIPT_DIR}/models" "${APP_DIR}/"
ln -sf "${APP_DIR}/hush" "${PREFIX}/bin/hush"
cp "${SCRIPT_DIR}/hush.png" "${PREFIX}/share/icons/hicolor/256x256/apps/hush.png"
cat > "${PREFIX}/share/applications/hush.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Hush
Comment=Private local speech-to-text dictation
Exec=${PREFIX}/bin/hush --show
Icon=hush
Terminal=false
Categories=AudioVideo;Utility;
DESKTOP
echo "Installed Hush to ${PREFIX}/bin/hush"
EOF
chmod +x "${STAGE_DIR}/install.sh"

TARBALL="${DIST_DIR}/hush-${APP_VERSION}-linux-${LINUX_ARCH}.tar.gz"
rm -f "$TARBALL"
tar -C "$DIST_DIR" -czf "$TARBALL" "$(basename "$STAGE_DIR")"

# 6. Build .deb package when dpkg-deb is available
DEB_OUT="${DIST_DIR}/hush_${APP_VERSION}_${DEB_ARCH}.deb"
if command -v dpkg-deb >/dev/null 2>&1; then
    echo "==> Building Debian package (.deb)..."
    DEB_ROOT="target/linux-deb"
    rm -rf "$DEB_ROOT"
    mkdir -p \
        "${DEB_ROOT}/DEBIAN" \
        "${DEB_ROOT}/usr/bin" \
        "${DEB_ROOT}/usr/lib/hush" \
        "${DEB_ROOT}/usr/share/hush/models" \
        "${DEB_ROOT}/usr/share/applications" \
        "${DEB_ROOT}/usr/share/icons/hicolor/256x256/apps"

    cp "target/release/hush" "${DEB_ROOT}/usr/bin/hush"
    chmod 0755 "${DEB_ROOT}/usr/bin/hush"
    cp "$CLEANUP_BIN" "${DEB_ROOT}/usr/lib/hush/hush-cleanup"
    chmod 0755 "${DEB_ROOT}/usr/lib/hush/hush-cleanup"
    cp -a "${VK_LIB}"/lib*.so* "${DEB_ROOT}/usr/lib/hush/"
    cp "$VAD_PATH" "${DEB_ROOT}/usr/share/hush/models/silero-vad-v6.2-F32.gguf"
    cp "assets/hush-256.png" "${DEB_ROOT}/usr/share/icons/hicolor/256x256/apps/hush.png"

    cat > "${DEB_ROOT}/usr/share/applications/hush.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Hush
Comment=Private local speech-to-text dictation
Exec=/usr/bin/hush --show
Icon=hush
Terminal=false
Categories=AudioVideo;Utility;
EOF

    cat > "${DEB_ROOT}/DEBIAN/control" <<EOF
Package: hush
Version: ${APP_VERSION}
Section: utils
Priority: optional
Architecture: ${DEB_ARCH}
Depends: libgtk-3-0, libwebkit2gtk-4.1-0 | libwebkit2gtk-4.0-37, libasound2 | libasound2t64, libx11-6
Recommends: xdotool | wtype, libvulkan1
Maintainer: Hush Contributors
Description: Private local speech-to-text dictation app
 Local speech-to-text dictation powered by ggml and transcribe.cpp
 with Vulkan GPU acceleration and CPU fallback.
EOF

    dpkg-deb --build --root-owner-group "$DEB_ROOT" "$DEB_OUT"
fi

echo ""
echo "Linux build complete:"
echo "  Tarball : ${TARBALL}"
if [[ -f "$DEB_OUT" ]]; then
    echo "  Debian  : ${DEB_OUT}"
fi

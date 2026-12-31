#!/usr/bin/env bash
set -euo pipefail

# Build & package Hush (Blood Edition) for Linux x86_64:
#   - Portable archive: dist/hush-<version>-linux-x86_64.tar.gz
#   - Debian package:   dist/hush_<version>_amd64.deb (with desktop entry + 256px Hush icon)

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$SCRIPT_DIR"

APP_VERSION="$(sed -nE 's/^[[:space:]]*version[[:space:]]*:[[:space:]]*"([^"]+)"/\1/p' package.blood | head -n 1)"
APP_VERSION="${APP_VERSION:-0.2.8}"
LINUX_ARCH="x86_64"
DEB_ARCH="amd64"

echo "==> Building Hush v${APP_VERSION} (Blood Edition) for Linux (${LINUX_ARCH})"

# 1. Stage Silero VAD v6.2 GGUF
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

# 2. Download & stage transcribe.cpp v0.6.0 Linux Vulkan + CPU libraries
TRANSCRIBE_LIB_DIR="third_party/transcribe/transcribe/lib"
if [[ ! -f "${TRANSCRIBE_LIB_DIR}/libtranscribe.so" ]]; then
    mkdir -p "$TRANSCRIBE_LIB_DIR"
    TAR_PATH="/tmp/transcribe-native-0.6.0-linux-x86_64-cpu-vulkan.tar.gz"
    if [[ ! -f "$TAR_PATH" ]]; then
        echo "==> Downloading transcribe.cpp v0.6.0 (Linux Vulkan + CPU)..."
        curl -fsSL "https://github.com/handy-computer/transcribe.cpp/releases/download/v0.6.0/transcribe-native-0.6.0-linux-x86_64-cpu-vulkan.tar.gz" -o "$TAR_PATH"
    fi
    RAW_DIR="/tmp/transcribe-linux-extract"
    rm -rf "$RAW_DIR"
    mkdir -p "$RAW_DIR"
    tar -xzf "$TAR_PATH" -C "$RAW_DIR"
    SO_SRC="$(find "$RAW_DIR" -maxdepth 2 -name 'libtranscribe.so' -printf '%h\n' | head -n 1)"
    cp -a "${SO_SRC}"/*.so* "$TRANSCRIBE_LIB_DIR/"
fi

# Register libtranscribe.so with ldconfig when possible so sanitized `blood test` subprocesses find it
if [[ -w /usr/local/lib ]]; then
    cp -a "${TRANSCRIBE_LIB_DIR}"/*.so* /usr/local/lib/
    ldconfig || true
elif command -v sudo >/dev/null 2>&1 && sudo -n true 2>/dev/null; then
    sudo cp -a "${TRANSCRIBE_LIB_DIR}"/*.so* /usr/local/lib/
    sudo ldconfig
fi

# 2b. Build DPDFNet capture engine & stage verified offline noise suppression assets
NOISE_CACHE="target/dpdf-assets"
NOISE_STAGE="target/dpdf-stage-linux"
mkdir -p "$NOISE_CACHE" "$NOISE_STAGE"
get_noise_asset() {
    local name="$1" url="$2" sha="$3"
    local path="${NOISE_CACHE}/${name}"
    if [[ ! -f "$path" ]] || [[ "$(sha256sum "$path" | awk '{print $1}')" != "$sha" ]]; then
        echo "==> Downloading DPDFNet asset: ${name}..."
        curl -fsSL --retry 3 "$url" -o "${path}.part"
        if [[ "$(sha256sum "${path}.part" | awk '{print $1}')" != "$sha" ]]; then
            rm -f "${path}.part"
            echo "SHA-256 verification failed for ${name}" >&2
            exit 1
        fi
        mv -f "${path}.part" "$path"
    fi
}
DPDF_BASE="https://huggingface.co/Ceva-IP/DPDFNet/resolve/main/onnx"
get_noise_asset "dpdfnet2.onnx" "${DPDF_BASE}/dpdfnet2.onnx" "4f0ee28935b4a32abecc717d745416976565834d839601acf43031094b4dc94c"
get_noise_asset "dpdfnet8.onnx" "${DPDF_BASE}/dpdfnet8.onnx" "899d4f23f3ff86edbffa8c537e4bcbdc49da1b4e84e0ef390611e0604a3b26cb"
get_noise_asset "ort.zip" "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/1.22.0/microsoft.ml.onnxruntime.1.22.0.nupkg" "d571e63a2329baacb713f441e65ad75284de354db6e1ac435fe4bebbb417986a"

unzip -o -j "${NOISE_CACHE}/ort.zip" "runtimes/linux-x64/native/libonnxruntime.so" -d "$NOISE_STAGE" >/dev/null
unzip -o -j "${NOISE_CACHE}/ort.zip" "LICENSE" -d "$NOISE_STAGE" >/dev/null
mv -f "${NOISE_STAGE}/LICENSE" "${NOISE_STAGE}/ONNX-LICENSE"
unzip -o -j "${NOISE_CACHE}/ort.zip" "ThirdPartyNotices.txt" -d "$NOISE_STAGE" >/dev/null
cp -f "${NOISE_CACHE}/dpdfnet2.onnx" "${NOISE_CACHE}/dpdfnet8.onnx" "third_party/dpdfnet/LICENSE" "third_party/dpdfnet/NOTICE" "$NOISE_STAGE/"

echo "==> Building DPDFNet noise suppression library (Linux ${LINUX_ARCH})..."
cargo build --manifest-path third_party/dpdfnet/Cargo.toml --target-dir third_party/dpdfnet/target --locked --release --lib -p engine
cp -f "third_party/dpdfnet/target/release/libengine.so" "${NOISE_STAGE}/libengine.so"
echo "==> Testing DPDFNet capture models on Linux..."
HUSH_TEST_NOISE="${SCRIPT_DIR}/${NOISE_STAGE}" cargo test --manifest-path third_party/dpdfnet/Cargo.toml --target-dir third_party/dpdfnet/target --locked --release --lib -p engine

# 3. Run Blood tests & build release binary
echo "==> Running Blood tests..."
export LD_LIBRARY_PATH="${SCRIPT_DIR}/${TRANSCRIBE_LIB_DIR}:/usr/local/lib:${LD_LIBRARY_PATH:-}"
blood test hush

OUT_STAGE="dist/hush-${APP_VERSION}-linux-${LINUX_ARCH}"
rm -rf "$OUT_STAGE"
mkdir -p "${OUT_STAGE}/lib" "${OUT_STAGE}/assets"

echo "==> Building Hush binary with Blood..."
blood build hush.main.main --release -o "${OUT_STAGE}/hush"

# Bundle runtime shared libs beside the binary and patch RPATH
cp -a "${TRANSCRIBE_LIB_DIR}"/*.so* "${OUT_STAGE}/lib/"
if [[ -f /usr/local/lib/libwgpu_native.so ]]; then
    cp -a /usr/local/lib/libwgpu_native.so "${OUT_STAGE}/lib/"
fi
if command -v patchelf >/dev/null 2>&1; then
    patchelf --set-rpath '$ORIGIN/lib:/usr/local/lib' "${OUT_STAGE}/hush"
fi

cp -a assets/. "${OUT_STAGE}/assets/"
rm -f "${OUT_STAGE}/assets/hush.rc"
mkdir -p "${OUT_STAGE}/noise"
cp -a "${NOISE_STAGE}/." "${OUT_STAGE}/noise/"
cp -f LICENSE "${OUT_STAGE}/"

# 4. Create portable .tar.gz
TAR_OUT="dist/hush-${APP_VERSION}-linux-${LINUX_ARCH}.tar.gz"
tar -C dist -czf "$TAR_OUT" "hush-${APP_VERSION}-linux-${LINUX_ARCH}"
echo "==> Created ${TAR_OUT}"

# 5. Create .deb package with Hush icon and desktop entry
if command -v dpkg-deb >/dev/null 2>&1; then
    DEB_ROOT="dist/deb-stage"
    rm -rf "$DEB_ROOT"
    mkdir -p \
        "${DEB_ROOT}/DEBIAN" \
        "${DEB_ROOT}/usr/lib/hush/lib" \
        "${DEB_ROOT}/usr/share/hush/assets" \
        "${DEB_ROOT}/usr/bin" \
        "${DEB_ROOT}/usr/share/applications" \
        "${DEB_ROOT}/usr/share/icons/hicolor/256x256/apps"

    cp -f "${OUT_STAGE}/hush" "${DEB_ROOT}/usr/lib/hush/hush"
    chmod 0755 "${DEB_ROOT}/usr/lib/hush/hush"
    cp -a "${OUT_STAGE}/lib/." "${DEB_ROOT}/usr/lib/hush/lib/"
    cp -a "${OUT_STAGE}/assets/." "${DEB_ROOT}/usr/share/hush/assets/"
    mkdir -p "${DEB_ROOT}/usr/share/hush/noise"
    cp -a "${OUT_STAGE}/noise/." "${DEB_ROOT}/usr/share/hush/noise/"
    ln -sf /usr/lib/hush/hush "${DEB_ROOT}/usr/bin/hush"
    cp -f assets/hush-256.png "${DEB_ROOT}/usr/share/icons/hicolor/256x256/apps/hush.png"

    cat > "${DEB_ROOT}/usr/share/applications/hush.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Hush
Comment=Private local speech-to-text dictation powered by Blood and transcribe.cpp
Exec=/usr/bin/hush
Icon=hush
Terminal=false
Categories=AudioVideo;Utility;Accessibility;
EOF

    cat > "${DEB_ROOT}/DEBIAN/control" <<EOF
Package: hush
Version: ${APP_VERSION}
Section: sound
Priority: optional
Architecture: ${DEB_ARCH}
Maintainer: Hush <https://github.com/asterxsk/hush>
Depends: libc6, libasound2t64 | libasound2, libcurl4t64 | libcurl4, libssl3t64 | libssl3, libvulkan1
Description: Private local speech-to-text dictation powered by Blood
 Hush is a native local dictation app powered by Blood, GPU-rendered waveforms,
 and transcribe.cpp.
EOF

    DEB_OUT="dist/hush_${APP_VERSION}_${DEB_ARCH}.deb"
    dpkg-deb --build --root-owner-group "$DEB_ROOT" "$DEB_OUT"
    rm -rf "$DEB_ROOT"
    echo "==> Created ${DEB_OUT}"
fi

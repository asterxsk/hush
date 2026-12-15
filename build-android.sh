#!/usr/bin/env bash
set -euo pipefail

# Build & package Hush for Android (arm64-v8a):
#   - Compiles transcribe.cpp v0.5.2 + crates/hush-android to libhush_android.so (16 KB aligned)
#   - Bundles Silero VAD v6.2 + sound assets + libhush_android.so into release APK
#   - Stages dist/Hush-<version>-android-arm64.apk
#
# Usage:
#   ./build-android.sh [--native-only] [--assemble-release]

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$SCRIPT_DIR"

NATIVE_ONLY=false
ASSEMBLE_RELEASE=false

while [[ $# -gt 0 ]]; do
    case "$1" in
        --native-only)
            NATIVE_ONLY=true
            shift
            ;;
        --assemble-release)
            ASSEMBLE_RELEASE=true
            shift
            ;;
        *)
            echo "Unknown option: $1" >&2
            exit 1
            ;;
    esac
done

APP_VERSION="$(sed -nE 's/^version[[:space:]]*=[[:space:]]*"([^"]+)"/\1/p' Cargo.toml | head -n 1)"
APP_VERSION="${APP_VERSION:-0.1.6}"
echo "==> Building Hush v${APP_VERSION} for Android (arm64-v8a)"

# 1. Ensure bundled Silero VAD v6.2 GGUF exists and verify SHA-256
VAD_DIR="${SCRIPT_DIR}/assets/models"
VAD_PATH="${VAD_DIR}/silero-vad-v6.2-F32.gguf"
EXPECTED_VAD_SHA="0d871a800c420fdd5d1b17a3aea4296d1c39608f0ff4a9295eb76457eb1c88e6"
mkdir -p "$VAD_DIR"
if [[ ! -f "$VAD_PATH" ]]; then
    echo "==> Downloading Silero VAD v6.2 GGUF..."
    curl -fsSL "https://huggingface.co/handy-computer/silero-vad-v6.2-gguf/resolve/main/silero-vad-v6.2-F32.gguf" -o "$VAD_PATH"
fi
if command -v sha256sum >/dev/null 2>&1; then
    ACTUAL_VAD_SHA="$(sha256sum "$VAD_PATH" | awk '{print $1}')"
else
    ACTUAL_VAD_SHA="$(shasum -a 256 "$VAD_PATH" | awk '{print $1}')"
fi
if [[ "$ACTUAL_VAD_SHA" != "$EXPECTED_VAD_SHA" ]]; then
    rm -f "$VAD_PATH"
    echo "Silero VAD v6.2 SHA-256 mismatch! Expected ${EXPECTED_VAD_SHA}, got ${ACTUAL_VAD_SHA}" >&2
    exit 1
fi

# 2. Locate Android NDK
NDK="${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-}}"
if [[ -z "$NDK" ]]; then
    SDK="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
    if [[ -z "$SDK" ]]; then
        echo "Set ANDROID_HOME, ANDROID_SDK_ROOT, or ANDROID_NDK_HOME." >&2
        exit 1
    fi
    if [[ -d "${SDK}/ndk" ]]; then
        NDK="$(ls -1d "${SDK}/ndk/"* 2>/dev/null | sort -V | tail -n 1 || true)"
    fi
fi
if [[ -z "$NDK" || ! -d "$NDK" ]]; then
    echo "No Android NDK found." >&2
    exit 1
fi

HOST_OS="$(uname -s)"
HOST_ARCH="$(uname -m)"
case "${HOST_OS}" in
    Linux)  PREBUILT_HOST="linux-x86_64" ;;
    Darwin) PREBUILT_HOST="darwin-x86_64" ;;
    *)
        echo "Unsupported host OS for build-android.sh: ${HOST_OS} (${HOST_ARCH})" >&2
        exit 1
        ;;
esac

NDK_BIN="${NDK}/toolchains/llvm/prebuilt/${PREBUILT_HOST}/bin"
NDK_SYSROOT="${NDK}/toolchains/llvm/prebuilt/${PREBUILT_HOST}/sysroot"
if [[ ! -x "${NDK_BIN}/aarch64-linux-android26-clang" ]]; then
    echo "NDK clang toolchain not found at ${NDK_BIN}" >&2
    exit 1
fi

export ANDROID_NDK_HOME="$NDK"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="${NDK_BIN}/aarch64-linux-android26-clang"
export CC_aarch64_linux_android="${NDK_BIN}/aarch64-linux-android26-clang"
export CXX_aarch64_linux_android="${NDK_BIN}/aarch64-linux-android26-clang++"
export AR_aarch64_linux_android="${NDK_BIN}/llvm-ar"
export CXXSTDLIB_aarch64_linux_android="c++_shared"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384"

# 3. Build static transcribe.cpp v0.5.2 prefix for Android arm64-v8a
rustup target add aarch64-linux-android >/dev/null 2>&1 || true
cargo fetch

CARGO_HOME_DIR="${CARGO_HOME:-$HOME/.cargo}"
TRANSCRIBE_SRC="$(find "${CARGO_HOME_DIR}/registry/src" -maxdepth 2 -type d -name 'transcribe-cpp-sys-0.5.2' 2>/dev/null | head -n 1)"
if [[ -z "$TRANSCRIBE_SRC" ]]; then
    echo "transcribe-cpp-sys 0.5.2 source not found after cargo fetch." >&2
    exit 1
fi

PREFIX="${SCRIPT_DIR}/target/native/android-arm64"
NATIVE_BUILD="${SCRIPT_DIR}/target/native/android-arm64-build"
JOBS="$(nproc 2>/dev/null || sysctl -n hw.ncpu 2>/dev/null || echo 4)"

CMAKE_GEN_ARGS=()
if command -v ninja >/dev/null 2>&1; then
    CMAKE_GEN_ARGS=(-G Ninja)
fi

echo "==> Configuring transcribe.cpp for Android arm64-v8a..."
cmake -S "$TRANSCRIBE_SRC" -B "$NATIVE_BUILD" "${CMAKE_GEN_ARGS[@]}" \
    "-DCMAKE_TOOLCHAIN_FILE=${NDK}/build/cmake/android.toolchain.cmake" \
    -DANDROID_ABI=arm64-v8a \
    -DANDROID_PLATFORM=android-26 \
    -DANDROID_STL=c++_shared \
    -DCMAKE_BUILD_TYPE=Release \
    "-DCMAKE_INSTALL_PREFIX=${PREFIX}" \
    -DTRANSCRIBE_INSTALL=ON \
    -DTRANSCRIBE_BUILD_SHARED=OFF \
    -DTRANSCRIBE_BUILD_TESTS=OFF \
    -DTRANSCRIBE_BUILD_EXAMPLES=OFF \
    -DTRANSCRIBE_BUILD_TOOLS=OFF \
    -DGGML_NATIVE=OFF \
    -DTRANSCRIBE_USE_OPENMP=OFF \
    -DTRANSCRIBE_USE_SYSTEM_BLAS=OFF \
    -DTRANSCRIBE_VULKAN=OFF \
    "-DCMAKE_SHARED_LINKER_FLAGS=-Wl,-z,max-page-size=16384"

cmake --build "$NATIVE_BUILD" --parallel "$JOBS"
cmake --install "$NATIVE_BUILD"

# Fix upstream transcribe.cpp v0.5.2 Android link manifest system_libs
MANIFEST_PATH="${PREFIX}/lib/transcribe-link.json"
python3 - "$MANIFEST_PATH" <<'PY'
import json, sys
p = sys.argv[1]
with open(p, "r", encoding="utf-8") as f:
    data = json.load(f)
data["system_libs"] = ["c++_shared", "m", "dl"]
with open(p, "w", encoding="utf-8") as f:
    json.dump(data, f, indent=2)
PY

export TRANSCRIBE_DIR="$PREFIX"

# 4. Compile hush-android JNI library for aarch64-linux-android
echo "==> Compiling hush-android JNI library..."
cargo build -p hush-android --target aarch64-linux-android --release

OUTPUT_DIR="${SCRIPT_DIR}/android/app/src/main/jniLibs/arm64-v8a"
mkdir -p "$OUTPUT_DIR"
cp -f "target/aarch64-linux-android/release/libhush_android.so" "${OUTPUT_DIR}/libhush_android.so"

echo "==> Compiling stripped hush_cleanup_jni library for Android arm64-v8a..."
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
CLEANUP_ANDROID_BUILD="${LLAMA_DIR}/cleanup-android-arm64-build"
cmake -S "${SCRIPT_DIR}/native/hush-cleanup" -B "$CLEANUP_ANDROID_BUILD" "${CMAKE_GEN_ARGS[@]}" \
    "-DCMAKE_TOOLCHAIN_FILE=${NDK}/build/cmake/android.toolchain.cmake" \
    -DANDROID_ABI=arm64-v8a \
    -DANDROID_PLATFORM=android-26 \
    -DANDROID_STL=c++_shared \
    -DCMAKE_BUILD_TYPE=Release \
    "-DLLAMA_SRC_DIR=${LLAMA_SRC}"
cmake --build "$CLEANUP_ANDROID_BUILD" --parallel "$JOBS"
cp -f "${CLEANUP_ANDROID_BUILD}/libhush_cleanup_jni.so" "${OUTPUT_DIR}/libhush_cleanup_jni.so"
echo "==> Cleanup native library ready: ${OUTPUT_DIR}/libhush_cleanup_jni.so"

NEEDED="$("${NDK_BIN}/llvm-readobj" --needed-libs "${OUTPUT_DIR}/libhush_android.so")"
if echo "$NEEDED" | grep -q 'libc++_shared.so'; then
    cp -f "${NDK_SYSROOT}/usr/lib/aarch64-linux-android/libc++_shared.so" "${OUTPUT_DIR}/libc++_shared.so"
fi
if [[ -x "${NDK_BIN}/llvm-strip" ]]; then
    for so_file in "${OUTPUT_DIR}"/*.so; do
        "${NDK_BIN}/llvm-strip" --strip-unneeded "$so_file"
    done
fi

echo "==> Verified runtime shared library dependencies:"
echo "$NEEDED"

while IFS= read -r line; do
    lib="$(echo "$line" | xargs)"
    if [[ "$lib" =~ ^lib.*\.so$ ]]; then
        case "$lib" in
            libc.so|libm.so|libdl.so|liblog.so|libandroid.so) ;;
            *)
                if [[ ! -f "${OUTPUT_DIR}/${lib}" ]]; then
                    echo "Missing runtime dependency: ${lib}" >&2
                    exit 1
                fi
                ;;
        esac
    fi
done <<< "$NEEDED"

echo "==> Native library ready: ${OUTPUT_DIR}/libhush_android.so"

# 5. Assemble release APK and stage to dist/
if [[ "$NATIVE_ONLY" != "true" || "$ASSEMBLE_RELEASE" == "true" ]]; then
    echo "==> Building Android release APK..."
    (
        cd "${SCRIPT_DIR}/android"
        chmod +x ./gradlew
        ./gradlew assembleRelease
    )
    APK_SRC="${SCRIPT_DIR}/android/app/build/outputs/apk/release/app-release.apk"
    if [[ ! -f "$APK_SRC" ]]; then
        APK_SRC="${SCRIPT_DIR}/android/app/build/outputs/apk/release/app-release-unsigned.apk"
    fi
    if [[ ! -f "$APK_SRC" ]]; then
        echo "Release APK output not found after Gradle build." >&2
        exit 1
    fi
    mkdir -p "${SCRIPT_DIR}/dist"
    APK_DST="${SCRIPT_DIR}/dist/Hush-${APP_VERSION}-android.apk"
    cp -f "$APK_SRC" "$APK_DST"
    echo "==> Release APK staged: ${APK_DST}"
fi

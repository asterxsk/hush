[CmdletBinding()]
param(
    [Alias('native-only')][switch]$NativeOnly,
    [switch]$AssembleRelease
)

$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot

$names = @(
    'TRANSCRIBE_DIR',
    'ANDROID_NDK_HOME',
    'CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER',
    'CC_aarch64_linux_android',
    'CXX_aarch64_linux_android',
    'AR_aarch64_linux_android',
    'CXXSTDLIB_aarch64_linux_android',
    'TRANSCRIBE_CMAKE_ARGS',
    'CMAKE_GENERATOR',
    'CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS',
    'HUSH_KEYSTORE_PATH',
    'HUSH_KEYSTORE_PASSWORD',
    'HUSH_KEY_ALIAS',
    'HUSH_KEY_PASSWORD'
)
$previous = @{}
foreach ($name in $names) {
    $previous[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
}

try {
    $cargoToml = Get-Content -LiteralPath 'Cargo.toml' -Raw
    $appVersion = if ($cargoToml -match '(?m)^version\s*=\s*"([^"]+)"') { $Matches[1] } else { '0.1.6' }
    Write-Output "==> Building Hush v$appVersion for Android (arm64-v8a)"

    # 1. Ensure bundled Silero VAD v6.2 GGUF exists and verify SHA-256
    $vadDir = Join-Path $PSScriptRoot 'assets\models'
    $vadPath = Join-Path $vadDir 'silero-vad-v6.2-F32.gguf'
    $expectedVadSha = '0D871A800C420FDD5D1B17A3AEA4296D1C39608F0FF4A9295EB76457EB1C88E6'
    New-Item -ItemType Directory -Force -Path $vadDir | Out-Null
    if (-not (Test-Path -LiteralPath $vadPath)) {
        Write-Output '==> Downloading Silero VAD v6.2 GGUF...'
        Invoke-WebRequest 'https://huggingface.co/handy-computer/silero-vad-v6.2-gguf/resolve/main/silero-vad-v6.2-F32.gguf' -OutFile $vadPath
    }
    $actualVadSha = (Get-FileHash -LiteralPath $vadPath -Algorithm SHA256).Hash
    if ($actualVadSha -ne $expectedVadSha) {
        Remove-Item -LiteralPath $vadPath -Force -ErrorAction SilentlyContinue
        throw "Silero VAD v6.2 SHA-256 verification failed! Expected $expectedVadSha, got $actualVadSha"
    }

    # 2. Locate Android NDK
    $ndk = $env:ANDROID_NDK_HOME
    if (-not $ndk) {
        $sdk = if ($env:ANDROID_HOME) { $env:ANDROID_HOME } else { $env:ANDROID_SDK_ROOT }
        if (-not $sdk) { throw 'Set ANDROID_HOME, ANDROID_SDK_ROOT, or ANDROID_NDK_HOME.' }
        $ndk = (Get-ChildItem -LiteralPath (Join-Path $sdk 'ndk') -Directory |
            Sort-Object { [version]$_.Name } -Descending |
            Select-Object -First 1).FullName
    }
    if (-not $ndk) { throw 'No Android NDK found.' }
    $ndk = (Resolve-Path -LiteralPath $ndk).Path.Replace('\', '/')
    $bin = "$ndk/toolchains/llvm/prebuilt/windows-x86_64/bin"

    $env:ANDROID_NDK_HOME = $ndk
    $env:CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER = "$bin/aarch64-linux-android26-clang.cmd"
    $env:CC_aarch64_linux_android = "$bin/aarch64-linux-android26-clang.cmd"
    $env:CXX_aarch64_linux_android = "$bin/aarch64-linux-android26-clang++.cmd"
    $env:AR_aarch64_linux_android = "$bin/llvm-ar.exe"
    $env:CXXSTDLIB_aarch64_linux_android = 'c++_shared'
    $env:CMAKE_GENERATOR = 'Ninja'
    $env:TRANSCRIBE_CMAKE_ARGS = ('-DCMAKE_TOOLCHAIN_FILE="{0}/build/cmake/android.toolchain.cmake" -DANDROID_ABI=arm64-v8a -DANDROID_PLATFORM=android-26 -DANDROID_STL=c++_shared -DGGML_NATIVE=OFF -DTRANSCRIBE_USE_OPENMP=OFF -DTRANSCRIBE_VULKAN=OFF -DCMAKE_SHARED_LINKER_FLAGS=-Wl,-z,max-page-size=16384' -f $ndk)
    $env:CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS = '-C link-arg=-Wl,-z,max-page-size=16384'

    # 3. Build static transcribe.cpp v0.5.2 prefix for Android arm64-v8a via NDK
    cargo fetch
    if ($LASTEXITCODE -ne 0) { throw 'Cargo dependency fetch failed.' }

    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
    $source = Get-ChildItem "$cargoHome/registry/src/*/transcribe-cpp-sys-0.5.2" -Directory | Select-Object -First 1
    if (-not $source) { throw 'transcribe-cpp-sys 0.5.2 source not found after cargo fetch.' }

    $prefix = Join-Path $PSScriptRoot 'target/native/android-arm64'
    $nativeBuild = Join-Path $PSScriptRoot 'target/native/android-arm64-build'
    & cmake -S $source.FullName -B $nativeBuild -G Ninja `
        "-DCMAKE_TOOLCHAIN_FILE=$ndk/build/cmake/android.toolchain.cmake" `
        -DANDROID_ABI=arm64-v8a `
        -DANDROID_PLATFORM=android-26 `
        -DANDROID_STL=c++_shared `
        -DCMAKE_BUILD_TYPE=Release `
        "-DCMAKE_INSTALL_PREFIX=$prefix" `
        -DTRANSCRIBE_INSTALL=ON `
        -DTRANSCRIBE_BUILD_SHARED=OFF `
        -DTRANSCRIBE_BUILD_TESTS=OFF `
        -DTRANSCRIBE_BUILD_EXAMPLES=OFF `
        -DTRANSCRIBE_BUILD_TOOLS=OFF `
        -DGGML_NATIVE=OFF `
        -DTRANSCRIBE_USE_OPENMP=OFF `
        -DTRANSCRIBE_USE_SYSTEM_BLAS=OFF `
        -DTRANSCRIBE_VULKAN=OFF `
        '-DCMAKE_SHARED_LINKER_FLAGS=-Wl,-z,max-page-size=16384'
    if ($LASTEXITCODE -ne 0) { throw 'NDK CMake configure failed.' }

    & cmake --build $nativeBuild --parallel 4
    if ($LASTEXITCODE -ne 0) { throw 'NDK native build failed.' }

    & cmake --install $nativeBuild
    if ($LASTEXITCODE -ne 0) { throw 'NDK native install failed.' }

    $manifestPath = Join-Path $prefix 'lib/transcribe-link.json'
    $manifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json
    $manifest.system_libs = @('c++_shared', 'm', 'dl')
    $manifestJson = $manifest | ConvertTo-Json -Depth 10
    [System.IO.File]::WriteAllText($manifestPath, $manifestJson, (New-Object System.Text.UTF8Encoding($false)))
    $env:TRANSCRIBE_DIR = $prefix

    # 4. Compile hush-android JNI library for aarch64-linux-android
    $cargoArgs = @()
    if (-not (Get-Command link.exe -ErrorAction SilentlyContinue) -and ((rustup toolchain list) -match 'stable-x86_64-pc-windows-gnu')) {
        $cargoArgs += '+stable-x86_64-pc-windows-gnu'
        rustup target add aarch64-linux-android --toolchain stable-x86_64-pc-windows-gnu
        if ($LASTEXITCODE -ne 0) { throw 'Could not install Android Rust target.' }
    }
    cargo @cargoArgs build -j 4 -p hush-android --target aarch64-linux-android --release
    if ($LASTEXITCODE -ne 0) { throw 'Android native build failed.' }

    $output = Join-Path $PSScriptRoot 'android/app/src/main/jniLibs/arm64-v8a'
    New-Item -ItemType Directory -Force -Path $output | Out-Null
    Copy-Item -LiteralPath 'target/aarch64-linux-android/release/libhush_android.so' -Destination $output -Force

    # 4b. Compile stripped local llama.cpp cleanup JNI library (libhush_cleanup_jni.so)
    $llamaCommit = '4c1a0af40d88c7fbb3b15c85bf2e8016d1d5b64c'
    $llamaNativeDir = Join-Path $PSScriptRoot 'target/native'
    New-Item -ItemType Directory -Force -Path $llamaNativeDir | Out-Null
    $llamaTar = Join-Path $llamaNativeDir "llama-$llamaCommit.tar.gz"
    $llamaSrc = Join-Path $llamaNativeDir "llama.cpp-$llamaCommit"
    if (-not (Test-Path -LiteralPath $llamaSrc)) {
        if (-not (Test-Path -LiteralPath $llamaTar)) {
            Write-Output '==> Downloading pinned llama.cpp source for Android cleanup...'
            Invoke-WebRequest "https://github.com/ggml-org/llama.cpp/archive/$llamaCommit.tar.gz" -OutFile $llamaTar
        }
        & tar -xzf $llamaTar -C $llamaNativeDir
        if ($LASTEXITCODE -ne 0) { throw 'Failed extracting llama.cpp archive.' }
    }
    $cleanupAndroidBuild = Join-Path $llamaNativeDir 'cleanup-android-arm64-build'
    & cmake -S (Join-Path $PSScriptRoot 'native/hush-cleanup') -B $cleanupAndroidBuild -G Ninja `
        "-DCMAKE_TOOLCHAIN_FILE=$ndk/build/cmake/android.toolchain.cmake" `
        -DANDROID_ABI=arm64-v8a `
        -DANDROID_PLATFORM=android-26 `
        -DANDROID_STL=c++_shared `
        -DCMAKE_BUILD_TYPE=Release `
        "-DLLAMA_SRC_DIR=$llamaSrc"
    if ($LASTEXITCODE -ne 0) { throw 'NDK CMake configure failed for hush_cleanup_jni.' }
    & cmake --build $cleanupAndroidBuild --parallel 4
    if ($LASTEXITCODE -ne 0) { throw 'NDK build failed for hush_cleanup_jni.' }
    Copy-Item -LiteralPath (Join-Path $cleanupAndroidBuild 'libhush_cleanup_jni.so') -Destination $output -Force
    Write-Output "Cleanup native library ready: $output/libhush_cleanup_jni.so"

    $needed = & "$bin/llvm-readobj.exe" --needed-libs "$output/libhush_android.so"
    if ($LASTEXITCODE -ne 0) { throw 'Could not inspect native dependencies.' }
    if ($needed -match 'libc\+\+_shared\.so') {
        Copy-Item -LiteralPath "$ndk/toolchains/llvm/prebuilt/windows-x86_64/sysroot/usr/lib/aarch64-linux-android/libc++_shared.so" -Destination $output -Force
    }
    $stripExe = "$bin/llvm-strip.exe"
    if (Test-Path -LiteralPath $stripExe) {
        Get-ChildItem -LiteralPath $output -Filter '*.so' | ForEach-Object {
            & $stripExe --strip-unneeded $_.FullName
            if ($LASTEXITCODE -ne 0) { throw "llvm-strip failed for $($_.Name)" }
        }
    }
    $allowed = @('libc.so', 'libm.so', 'libdl.so', 'liblog.so', 'libandroid.so')
    foreach ($line in $needed) {
        $lib = $line.Trim()
        if ($lib -match '^lib.*\.so$' -and $lib -notin $allowed -and -not (Test-Path -LiteralPath "$output/$lib")) {
            throw "Missing runtime dependency: $lib"
        }
    }
    Write-Output "Native library ready: $output/libhush_android.so"

    # 5. Assemble release APK and stage to dist/
    if (-not $NativeOnly -or $AssembleRelease) {
        if (-not $env:HUSH_KEYSTORE_PATH) {
            $localKs = 'D:\Apps\Android\hush-release.jks'
            $localPass = 'D:\Apps\Android\hush-release.pass.txt'
            if ((Test-Path -LiteralPath $localKs) -and (Test-Path -LiteralPath $localPass)) {
                $pw = (Get-Content -LiteralPath $localPass -Raw).Trim()
                $env:HUSH_KEYSTORE_PATH = $localKs
                $env:HUSH_KEYSTORE_PASSWORD = $pw
                $env:HUSH_KEY_ALIAS = 'hush'
                $env:HUSH_KEY_PASSWORD = $pw
            }
        }
        Push-Location (Join-Path $PSScriptRoot 'android')
        try {
            & .\gradlew.bat assembleRelease
            if ($LASTEXITCODE -ne 0) { throw 'Gradle assembleRelease failed.' }
        } finally {
            Pop-Location
        }
        $apkSrc = Join-Path $PSScriptRoot 'android/app/build/outputs/apk/release/app-release.apk'
        if (-not (Test-Path -LiteralPath $apkSrc)) {
            $apkSrc = Join-Path $PSScriptRoot 'android/app/build/outputs/apk/release/app-release-unsigned.apk'
        }
        if (-not (Test-Path -LiteralPath $apkSrc)) {
            throw 'Release APK output not found after Gradle build.'
        }
        New-Item -ItemType Directory -Force -Path (Join-Path $PSScriptRoot 'dist') | Out-Null
        $apkDst = Join-Path $PSScriptRoot "dist/Hush-$appVersion-android.apk"
        Copy-Item -LiteralPath $apkSrc -Destination $apkDst -Force
        Write-Output "Release APK staged: $apkDst"
    }
} finally {
    foreach ($name in $names) {
        [Environment]::SetEnvironmentVariable($name, $previous[$name], 'Process')
    }
    Pop-Location
}

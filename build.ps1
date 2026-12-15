param(
    [switch]$Check
)

$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot
try {
    # 1. Locate MinGW-w64 UCRT toolchain
    $compilerBin = $null
    $gccCmd = Get-Command 'gcc.exe' -ErrorAction SilentlyContinue
    if ($gccCmd) {
        $candidate = Split-Path -Parent $gccCmd.Source
        if (Test-Path (Join-Path $candidate 'gendef.exe')) {
            $compilerBin = $candidate
        }
    }
    if (-not $compilerBin) {
        $winLibsCandidate = Join-Path $env:LOCALAPPDATA 'Microsoft\WinGet\Packages\BrechtSanders.WinLibs.POSIX.UCRT_Microsoft.Winget.Source_8wekyb3d8bbwe\mingw64\bin'
        if (Test-Path (Join-Path $winLibsCandidate 'g++.exe')) {
            $compilerBin = $winLibsCandidate
        }
    }
    if (-not $compilerBin) {
        throw 'MinGW-w64 UCRT toolchain (gcc, g++, gendef, dlltool, windres) was not found.'
    }

    $env:PATH = "$compilerBin;$env:PATH"
    $env:CC = Join-Path $compilerBin 'gcc.exe'
    $env:CXX = Join-Path $compilerBin 'g++.exe'
    $env:WINDRES = Join-Path $compilerBin 'windres.exe'
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = $env:CC
    $env:CARGO_BUILD_JOBS = '4'

    # 2. Build Coss UI frontend
    Push-Location (Join-Path $PSScriptRoot 'frontend')
    try {
        if (-not (Test-Path 'node_modules')) {
            & npm install --no-audit --no-fund
            if ($LASTEXITCODE -ne 0) { throw 'Frontend dependency installation failed.' }
        }
        & npm run build
        if ($LASTEXITCODE -ne 0) { throw 'Coss UI build failed.' }
    } finally {
        Pop-Location
    }

    # 3. Prepare transcribe.cpp native Vulkan + CPU ISA dynamic-backends prefix
    $vkPrefix = Join-Path $PSScriptRoot 'target\native\vulkan'
    $vkLib = Join-Path $vkPrefix 'lib'
    $vkManifest = Join-Path $vkLib 'transcribe-link.json'
    $vkImpLib = Join-Path $vkLib 'libtranscribe.dll.a'
    if (-not ((Test-Path -LiteralPath $vkManifest) -and (Test-Path -LiteralPath $vkImpLib))) {
        $tarPath = Join-Path $PSScriptRoot 'target\native-vulkan.tar.gz'
        $expectedSha = '1A6E671B2CBF12020772583B14AAD0EE0B23B8264CD5FEC376FEE1112EB028AE'
        New-Item -ItemType Directory -Force (Join-Path $PSScriptRoot 'target') | Out-Null
        if (-not (Test-Path -LiteralPath $tarPath)) {
            Write-Output 'Downloading transcribe.cpp v0.5.2 Windows Vulkan+CPU native package...'
            Invoke-WebRequest 'https://github.com/handy-computer/transcribe.cpp/releases/download/v0.5.2/transcribe-native-0.5.2-windows-x86_64-cpu-vulkan.tar.gz' -OutFile $tarPath
        }
        if ((Get-FileHash -LiteralPath $tarPath -Algorithm SHA256).Hash -ne $expectedSha) {
            Remove-Item -LiteralPath $tarPath -Force -ErrorAction SilentlyContinue
            throw 'transcribe.cpp native package SHA-256 verification failed.'
        }

        $rawExtract = Join-Path $PSScriptRoot 'target\native\vulkan-raw'
        if (Test-Path -LiteralPath $rawExtract) {
            Remove-Item -LiteralPath $rawExtract -Recurse -Force
        }
        New-Item -ItemType Directory -Path $rawExtract -Force | Out-Null
        & tar -xzf $tarPath -C $rawExtract
        if ($LASTEXITCODE -ne 0) { throw 'Failed extracting transcribe.cpp native archive.' }

        $rawDir = Join-Path $rawExtract 'transcribe-native-windows-x86_64-cpu-vulkan'
        if (-not (Test-Path (Join-Path $rawDir 'transcribe.dll'))) {
            throw 'Extracted archive is missing transcribe.dll.'
        }

        $cachedHeader = Get-ChildItem (Join-Path $env:USERPROFILE '.cargo\registry\src') -Filter 'transcribe.h' -Recurse -ErrorAction SilentlyContinue |
            Where-Object { $_.Directory.Name -eq 'include' -and $_.FullName -like '*transcribe-cpp-sys-0.5.2*' } |
            Select-Object -First 1
        if (-not $cachedHeader) {
            throw 'transcribe-cpp-sys-0.5.2 headers were not found in Cargo registry cache. Run cargo fetch first.'
        }
        $cpuInclude = $cachedHeader.Directory.FullName

        New-Item -ItemType Directory -Force (Join-Path $vkPrefix 'bin'), $vkLib, (Join-Path $vkPrefix 'include'), (Join-Path $vkPrefix 'licenses') | Out-Null
        Copy-Item "$rawDir\*.dll" -Destination (Join-Path $vkPrefix 'bin') -Force
        Copy-Item "$cpuInclude\*" -Destination (Join-Path $vkPrefix 'include') -Recurse -Force
        if (Test-Path (Join-Path $rawDir 'licenses')) {
            Copy-Item "$rawDir\licenses\*" -Destination (Join-Path $vkPrefix 'licenses') -Recurse -Force
        }

        Push-Location $vkLib
        try {
            & gendef (Join-Path $vkPrefix 'bin\transcribe.dll')
            if ($LASTEXITCODE -ne 0) { throw 'gendef failed for transcribe.dll' }
            & dlltool -d transcribe.def -l libtranscribe.dll.a -D transcribe.dll
            if ($LASTEXITCODE -ne 0) { throw 'dlltool failed for libtranscribe.dll.a' }
        } finally {
            Pop-Location
        }

        $manifestObj = [ordered]@{
            version = '0.5.2'
            commit = 'unknown'
            shared = $true
            backend_dl = $true
            module_dir = 'bin'
            backends = @('vulkan', 'cpu')
            metal_embed = $false
            include_dir = 'include'
            lib_dir = 'lib'
            libraries = @('transcribe')
            library_paths = @()
            system_libs = @()
            frameworks = @()
            link_flags = @()
        }
        [System.IO.File]::WriteAllText(
            $vkManifest,
            ($manifestObj | ConvertTo-Json -Depth 10),
            [System.Text.UTF8Encoding]::new($false)
        )
    }

    # 4. Download & verify Silero VAD v6.2 GGUF
    $vadDir = Join-Path $PSScriptRoot 'assets\models'
    $vadPath = Join-Path $vadDir 'silero-vad-v6.2-F32.gguf'
    $vadSha = '0D871A800C420FDD5D1B17A3AEA4296D1C39608F0FF4A9295EB76457EB1C88E6'
    New-Item -ItemType Directory -Force $vadDir | Out-Null
    if (-not (Test-Path -LiteralPath $vadPath)) {
        Write-Output 'Downloading Silero VAD v6.2 GGUF...'
        Invoke-WebRequest 'https://huggingface.co/handy-computer/silero-vad-v6.2-gguf/resolve/main/silero-vad-v6.2-F32.gguf' -OutFile $vadPath
    }
    if ((Get-FileHash -LiteralPath $vadPath -Algorithm SHA256).Hash -ne $vadSha) {
        Remove-Item -LiteralPath $vadPath -Force -ErrorAction SilentlyContinue
        throw 'Silero VAD v6.2 GGUF SHA-256 verification failed.'
    }

    # 5. Locate x64 WebView2Loader.dll from Cargo cache
    $wv2Loader = Get-ChildItem (Join-Path $env:USERPROFILE '.cargo\registry\src') -Filter 'WebView2Loader.dll' -Recurse -ErrorAction SilentlyContinue |
        Where-Object { $_.Directory.Name -eq 'x64' -and $_.FullName -like '*webview2-com-sys*' } |
        Select-Object -First 1
    if (-not $wv2Loader) {
        throw 'x64 WebView2Loader.dll was not found in Cargo registry cache.'
    }

    $env:TRANSCRIBE_DIR = $vkPrefix

    if ($Check) {
        & cargo +stable-x86_64-pc-windows-gnu check --features dynamic-backends
        if ($LASTEXITCODE -ne 0) { throw "cargo check failed ($LASTEXITCODE)" }
        Write-Output 'Check completed cleanly.'
        return
    }

    # 6. Build stripped local llama.cpp cleanup worker (hush-cleanup.exe)
    $llamaCommit = '4c1a0af40d88c7fbb3b15c85bf2e8016d1d5b64c'
    $llamaNativeDir = Join-Path $PSScriptRoot 'target\native'
    New-Item -ItemType Directory -Force $llamaNativeDir | Out-Null
    $llamaTar = Join-Path $llamaNativeDir "llama-$llamaCommit.tar.gz"
    $llamaSrc = Join-Path $llamaNativeDir "llama.cpp-$llamaCommit"
    if (-not (Test-Path -LiteralPath $llamaSrc)) {
        if (-not (Test-Path -LiteralPath $llamaTar)) {
            Write-Output 'Downloading pinned llama.cpp source for hush-cleanup...'
            Invoke-WebRequest "https://github.com/ggml-org/llama.cpp/archive/$llamaCommit.tar.gz" -OutFile $llamaTar
        }
        & tar -xzf $llamaTar -C $llamaNativeDir
        if ($LASTEXITCODE -ne 0) { throw 'Failed extracting llama.cpp archive.' }
    }
    $cleanupBuildDir = Join-Path $llamaNativeDir 'cleanup-win-build'
    $cleanupExe = Join-Path $cleanupBuildDir 'hush-cleanup.exe'
    & cmake -S (Join-Path $PSScriptRoot 'native\hush-cleanup') -B $cleanupBuildDir -G Ninja `
        -DCMAKE_BUILD_TYPE=Release `
        "-DLLAMA_SRC_DIR=$llamaSrc" `
        -DCMAKE_C_COMPILER=gcc `
        -DCMAKE_CXX_COMPILER=g++
    if ($LASTEXITCODE -ne 0) { throw 'CMake configure failed for hush-cleanup.' }
    & cmake --build $cleanupBuildDir --parallel 4
    if ($LASTEXITCODE -ne 0) { throw 'Build failed for hush-cleanup.' }

    # 7. Build Hush release executable
    & cargo +stable-x86_64-pc-windows-gnu build --release --features dynamic-backends -p hush
    if ($LASTEXITCODE -ne 0) { throw "hush build failed ($LASTEXITCODE)" }

    $portableDir = Join-Path $PSScriptRoot 'dist\Hush-Portable'
    if (Test-Path -LiteralPath $portableDir) {
        Remove-Item -LiteralPath $portableDir -Recurse -Force
    }
    New-Item -ItemType Directory -Force $portableDir, (Join-Path $portableDir 'models'), (Join-Path $portableDir 'licenses') | Out-Null

    Copy-Item (Join-Path $PSScriptRoot 'target\release\hush.exe') -Destination $portableDir -Force
    Copy-Item -LiteralPath $cleanupExe -Destination $portableDir -Force
    Copy-Item (Join-Path $vkPrefix 'bin\*.dll') -Destination $portableDir -Force
    Copy-Item -LiteralPath $wv2Loader.FullName -Destination (Join-Path $portableDir 'WebView2Loader.dll') -Force
    Copy-Item -LiteralPath $vadPath -Destination (Join-Path $portableDir 'models\silero-vad-v6.2-F32.gguf') -Force
    if (Test-Path (Join-Path $vkPrefix 'licenses')) {
        Copy-Item (Join-Path $vkPrefix 'licenses\*') -Destination (Join-Path $portableDir 'licenses') -Recurse -Force
    }

    # Also stage runtime DLLs next to target\release\hush.exe for direct local inspection
    Copy-Item -LiteralPath $cleanupExe -Destination (Join-Path $PSScriptRoot 'target\release') -Force
    Copy-Item (Join-Path $vkPrefix 'bin\*.dll') -Destination (Join-Path $PSScriptRoot 'target\release') -Force
    Copy-Item -LiteralPath $wv2Loader.FullName -Destination (Join-Path $PSScriptRoot 'target\release\WebView2Loader.dll') -Force

    # 7. Compile single-file Inno Setup installer
    $cargoToml = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'Cargo.toml') -Raw
    $appVersion = '0.1.0'
    if ($cargoToml -match '(?m)^version\s*=\s*"([^"]+)"') {
        $appVersion = $Matches[1]
    }

    $isccCandidates = New-Object System.Collections.Generic.List[string]
    $isccCmd = Get-Command 'iscc.exe' -ErrorAction SilentlyContinue
    if ($isccCmd) { $isccCandidates.Add($isccCmd.Source) }
    if ($env:LOCALAPPDATA) { $isccCandidates.Add((Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe')) }
    if (${env:ProgramFiles(x86)}) { $isccCandidates.Add((Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe')) }
    if ($env:ProgramFiles) { $isccCandidates.Add((Join-Path $env:ProgramFiles 'Inno Setup 6\ISCC.exe')) }
    $iscc = $isccCandidates | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
    if (-not $iscc) {
        throw 'Inno Setup 6 compiler (ISCC.exe) was not found.'
    }

    $issPath = Join-Path $PSScriptRoot 'installer\hush.iss'
    & $iscc "/DAppVersion=$appVersion" $issPath
    if ($LASTEXITCODE -ne 0) { throw "ISCC failed ($LASTEXITCODE)" }

    $setupExe = Join-Path $PSScriptRoot "dist\Hush-Setup-$appVersion.exe"
    if (-not (Test-Path -LiteralPath $setupExe)) {
        throw "Expected Inno Setup output not found: $setupExe"
    }

    Write-Output "Build complete:"
    Write-Output "  Portable : $portableDir\hush.exe"
    Write-Output "  Installer: $setupExe"
} finally {
    Pop-Location
}

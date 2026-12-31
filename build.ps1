param(
    [switch]$Check,
    [switch]$Test,
    [switch]$SkipInstaller,
    [switch]$InstallerOnly
)

$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot
try {
    $pkgManifest = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'package.blood') -Raw
    $appVersion = '0.2.8'
    if ($pkgManifest -match '(?m)^\s*version\s*:\s*"([^"]+)"') {
        $appVersion = $Matches[1]
    }

    $outDir = Join-Path $PSScriptRoot 'dist\Hush-Blood'
    $exeOut = Join-Path $outDir 'hush.exe'

    if (-not $InstallerOnly) {
        $bloodRoot = Join-Path $env:LOCALAPPDATA 'Programs\Blood'
        $tc        = Join-Path $bloodRoot 'toolchain'
        $llvmBin   = Join-Path $tc 'llvm\bin'
        $winsdk    = Join-Path $tc 'winsdk'

        if (Test-Path (Join-Path $bloodRoot 'bin\blood.exe')) {
            $env:PATH = "$bloodRoot\bin;$env:PATH"
        }
        if (Test-Path (Join-Path $llvmBin 'clang.exe')) {
            $env:PATH = "$llvmBin;$env:PATH"
            if (-not $env:BLOOD_CC) { $env:BLOOD_CC = Join-Path $llvmBin 'clang.exe' }
            if (-not $env:BLOOD_LLVM_DLL) { $env:BLOOD_LLVM_DLL = Join-Path $llvmBin 'LLVM-C.dll' }
        }
        if (Test-Path (Join-Path $winsdk 'crt\include')) {
            $env:INCLUDE = "$winsdk\crt\include;$winsdk\sdk\include\ucrt;$winsdk\sdk\include\um;$winsdk\sdk\include\shared"
            $env:LIB     = "$winsdk\crt\lib\x64;$winsdk\sdk\lib\ucrt\x64;$winsdk\sdk\lib\um\x64"
        }

        if (-not (Get-Command 'blood.exe' -ErrorAction SilentlyContinue)) {
            throw "Blood compiler not found on PATH or at $bloodRoot\bin\blood.exe"
        }

        # Ensure Silero VAD v6.2 GGUF exists
        $vadDir = Join-Path $PSScriptRoot 'assets\models'
        $vadPath = Join-Path $vadDir 'silero-vad-v6.2-F32.gguf'
        $expectedVadSha = '0D871A800C420FDD5D1B17A3AEA4296D1C39608F0FF4A9295EB76457EB1C88E6'
        New-Item -ItemType Directory -Force -Path $vadDir | Out-Null
        if (-not (Test-Path -LiteralPath $vadPath)) {
            Write-Output 'Downloading Silero VAD v6.2 GGUF...'
            Invoke-WebRequest 'https://huggingface.co/handy-computer/silero-vad-v6.2-gguf/resolve/main/silero-vad-v6.2-F32.gguf' -OutFile $vadPath
        }
        $actualVadSha = (Get-FileHash -LiteralPath $vadPath -Algorithm SHA256).Hash
        if ($actualVadSha -ne $expectedVadSha) {
            Remove-Item -LiteralPath $vadPath -Force -ErrorAction SilentlyContinue
            throw "Silero VAD v6.2 SHA-256 verification failed!"
        }

        if ($Check) {
            & blood check hush --all-errors
            if ($LASTEXITCODE -ne 0) { throw "blood check failed ($LASTEXITCODE)" }
            return
        }

        if ($Test) {
            & blood test hush
            if ($LASTEXITCODE -ne 0) { throw "blood test failed ($LASTEXITCODE)" }
            return
        }

        New-Item -ItemType Directory -Force $outDir | Out-Null

        Write-Output "Building Hush $appVersion (Blood Edition)..."
        & blood build hush.main.main --release -o $exeOut
        if ($LASTEXITCODE -ne 0) { throw "blood build failed ($LASTEXITCODE)" }

        & (Join-Path $PSScriptRoot 'build-noise.ps1') -OutDir $outDir
        $assetsDest = Join-Path $outDir 'assets'
        if (Test-Path $assetsDest) { Remove-Item $assetsDest -Recurse -Force }
        Copy-Item (Join-Path $PSScriptRoot 'assets') -Destination $assetsDest -Recurse -Force
        Remove-Item (Join-Path $assetsDest 'hush.rc') -Force -ErrorAction SilentlyContinue
    } elseif (-not (Test-Path -LiteralPath $exeOut)) {
        throw "Built binary not found at $exeOut. Run .\build.ps1 first."
    }

    $sizeMb = [math]::Round((Get-Item -LiteralPath $exeOut).Length / 1MB, 2)
    $setupExe = $null

    if (-not $SkipInstaller) {
        $isccCandidates = New-Object System.Collections.Generic.List[string]
        $isccCmd = Get-Command 'iscc.exe' -ErrorAction SilentlyContinue
        if ($isccCmd) { $isccCandidates.Add($isccCmd.Source) }
        if ($env:LOCALAPPDATA) { $isccCandidates.Add((Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe')) }
        if (${env:ProgramFiles(x86)}) { $isccCandidates.Add((Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe')) }
        if ($env:ProgramFiles) { $isccCandidates.Add((Join-Path $env:ProgramFiles 'Inno Setup 6\ISCC.exe')) }
        $iscc = $isccCandidates | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
        if (-not $iscc) {
            throw 'Inno Setup 6 compiler (ISCC.exe) was not found. Re-run with -SkipInstaller to build only dist\Hush-Blood.'
        }

        $issPath = Join-Path $PSScriptRoot 'installer\hush.iss'
        Write-Output "Building Windows installer (Hush-Setup-$appVersion.exe)..."
        & $iscc "/DAppVersion=$appVersion" $issPath
        if ($LASTEXITCODE -ne 0) { throw "ISCC failed ($LASTEXITCODE)" }

        $setupExe = Join-Path $PSScriptRoot "dist\Hush-Setup-$appVersion.exe"
        if (-not (Test-Path -LiteralPath $setupExe)) {
            throw "Expected Inno Setup output not found: $setupExe"
        }
    }

    Write-Output 'Build complete:'
    Write-Output "  Binary   : $exeOut ($sizeMb MB)"
    if ($setupExe) {
        $setupMb = [math]::Round((Get-Item -LiteralPath $setupExe).Length / 1MB, 2)
        Write-Output "  Installer: $setupExe ($setupMb MB)"
    }
} finally {
    Pop-Location
}

# Build the native Windows DPDFNet components and stage verified offline assets.
param([Parameter(Mandatory)][string]$OutDir)
$ErrorActionPreference = 'Stop'
$source = Join-Path $PSScriptRoot 'third_party\dpdfnet'
$cache = Join-Path $PSScriptRoot 'target\dpdf-assets'
$dest = Join-Path $OutDir 'noise'
New-Item -ItemType Directory -Force -Path $cache,$dest | Out-Null

function Get-NoiseAsset([string]$Name, [string]$Url, [string]$Sha) {
    $path = Join-Path $cache $Name
    if (!(Test-Path -LiteralPath $path) -or (Get-FileHash -LiteralPath $path).Hash -ne $Sha) {
        & curl.exe -fsSL --retry 3 $Url -o "$path.part"
        if ($LASTEXITCODE -ne 0 -or (Get-FileHash -LiteralPath "$path.part").Hash -ne $Sha) {
            throw "DPDFNet dependency download or SHA-256 check failed for $Name"
        }
        Move-Item -LiteralPath "$path.part" -Destination $path -Force
    }
}
$base = 'https://huggingface.co/Ceva-IP/DPDFNet/resolve/main/onnx'
Get-NoiseAsset 'dpdfnet2_48khz_hr.onnx' "$base/dpdfnet2_48khz_hr.onnx" '7F0575A5CEC0BA4FFD8F8BD657E06D007E4CCDD955D76FAAB922B9D3291DC14B'
Get-NoiseAsset 'dpdfnet8_48khz_hr.onnx' "$base/dpdfnet8_48khz_hr.onnx" '7B3AFBB260A08FE9AF3D16E3BDA992971BE1E7E951D1DEE7C2D235F5C43F5631'
Get-NoiseAsset 'ort.zip' 'https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/1.22.0/microsoft.ml.onnxruntime.1.22.0.nupkg' 'D571E63A2329BAACB713F441E65AD75284DE354DB6E1AC435FE4BEBBB417986A'
Add-Type -AssemblyName System.IO.Compression.FileSystem
$archive = [IO.Compression.ZipFile]::OpenRead("$cache\ort.zip")
try {
    foreach ($entry in 'runtimes/win-x64/native/onnxruntime.dll','LICENSE','ThirdPartyNotices.txt') {
        $name = if ($entry -eq 'LICENSE') { 'ONNX-LICENSE' } else { Split-Path $entry -Leaf }
        [IO.Compression.ZipFileExtensions]::ExtractToFile($archive.GetEntry($entry), "$dest\$name", $true)
    }
} finally { $archive.Dispose() }

& cargo build --manifest-path "$source\Cargo.toml" --target-dir "$source\target" --locked --release -p hush-noise -p denoiser-apo -p apo-ctl
if ($LASTEXITCODE -ne 0) { throw 'Failed to build Hush noise suppression' }
foreach ($name in 'apo-ctl.exe','denoiser_apo.dll','hush_noise.dll') {
    Copy-Item -LiteralPath "$source\target\release\$name" -Destination $dest -Force
}
Copy-Item -LiteralPath "$source\LICENSE","$source\NOTICE","$cache\dpdfnet2_48khz_hr.onnx","$cache\dpdfnet8_48khz_hr.onnx" -Destination $dest -Force

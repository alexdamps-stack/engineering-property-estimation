param(
    [string]$Version = '0.0.0',
    [string]$OutDir = ''
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
if (-not $OutDir) { $OutDir = Join-Path $root 'target\block-flow-windows' }
$OutDir = [IO.Path]::GetFullPath($OutDir)
$target = 'x86_64-pc-windows-msvc'
$previousRustFlags = $env:RUSTFLAGS
Push-Location $root
try {
    # Apply static CRT linkage to the application target only.
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    cargo build --profile dist --target $target -p block-balance-desktop --locked
    if ($LASTEXITCODE -ne 0) { throw "Cargo build failed ($LASTEXITCODE)" }
} finally {
    $env:RUSTFLAGS = $previousRustFlags
    Pop-Location
}

$stage = Join-Path $OutDir 'stage'
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item -LiteralPath (Join-Path $root "target\$target\dist\block-balance-desktop.exe") -Destination $stage
python (Join-Path $PSScriptRoot '..\block-flow\stage.py') $stage $target
if ($LASTEXITCODE -ne 0) { throw 'Could not stage Block Flow package files' }

$iscc = (Get-Command ISCC.exe -ErrorAction SilentlyContinue).Source
if (-not $iscc) { $iscc = Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe' }
if (-not (Test-Path $iscc)) { throw 'Inno Setup 6 (ISCC.exe) not found' }
& $iscc /Q "/DAppVersion=$Version" "/DStageDir=$stage" "/DOutputDir=$OutDir" (Join-Path $PSScriptRoot 'block-flow.iss')
if ($LASTEXITCODE -ne 0) { throw "ISCC failed ($LASTEXITCODE)" }

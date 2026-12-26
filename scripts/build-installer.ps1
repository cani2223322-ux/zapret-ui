param(
    [switch]$SkipCargoBuild
)

$ErrorActionPreference = "Stop"

$ProjectRoot = Split-Path -Parent $PSScriptRoot
$CargoToml = Join-Path $ProjectRoot "Cargo.toml"

$VersionLine = Select-String -Path $CargoToml -Pattern '^\s*version\s*=\s*"([^"]+)"' | Select-Object -First 1
if (-not $VersionLine) {
    Write-Error "Не удалось прочитать version из Cargo.toml"
    exit 1
}
$Version = $VersionLine.Matches[0].Groups[1].Value

function Find-MakeNsis {
    $cmd = Get-Command makensis -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }

    $candidates = @(
        "$env:LOCALAPPDATA\tauri\NSIS*\makensis.exe",
        "$env:ProgramFiles\NSIS\makensis.exe",
        "${env:ProgramFiles(x86)}\NSIS\makensis.exe"
    )
    foreach ($pattern in $candidates) {
        $found = Get-Item -Path $pattern -ErrorAction SilentlyContinue | Sort-Object FullName -Descending | Select-Object -First 1
        if ($found) { return $found.FullName }
    }
    return $null
}

$MakeNsis = Find-MakeNsis
if (-not $MakeNsis) {
    Write-Error "Не найден makensis.exe (NSIS). Установите NSIS или проверьте %LOCALAPPDATA%\tauri\NSIS*."
    exit 1
}

Push-Location $ProjectRoot
try {
    if (-not $SkipCargoBuild) {
        Write-Host "Сборка release-бинарника zapret-ui v$Version (Native Rust, без Edge/WebView2)..." -ForegroundColor Cyan
        & cargo build --release --bin zapret-ui
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    }

    $OutDir = Join-Path $ProjectRoot "target\release\bundle\nsis"
    New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
    $OutFile = Join-Path $OutDir "Zapret UI_${Version}_x64-setup.exe"
    $NsiScript = Join-Path $ProjectRoot "installer\zapret-ui.nsi"

    Write-Host "Сборка NSIS-установщика через $MakeNsis..." -ForegroundColor Cyan
    & $MakeNsis "/INPUTCHARSET" "UTF8" "/DAPP_VERSION=$Version" "/DOUT_FILE=$OutFile" $NsiScript
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    $sizeMb = [math]::Round((Get-Item $OutFile).Length / 1MB, 2)
    Write-Host "`nГотово! Установщик собран: $OutFile ($sizeMb MiB)" -ForegroundColor Green
} finally {
    Pop-Location
}

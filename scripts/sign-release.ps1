param(
    [string]$KeyPath = $(if ($env:ZAPRET_UI_SIGNING_KEY) { $env:ZAPRET_UI_SIGNING_KEY } else { "$env:USERPROFILE\.zapret-ui-signing\ed25519-private.key" }),
    [string[]]$Files = @()
)

$ErrorActionPreference = "Stop"

$ProjectRoot = Split-Path -Parent $PSScriptRoot
$TauriDir = Join-Path $ProjectRoot "src-tauri"

if (-not (Test-Path $KeyPath)) {
    Write-Error "Приватный ключ Ed25519 не найден: $KeyPath`nУкажите путь через -KeyPath или переменную окружения ZAPRET_UI_SIGNING_KEY."
    exit 1
}

if ($Files.Count -eq 0) {
    $NsisDir = Join-Path $TauriDir "target\release\bundle\nsis"
    $MsiDir = Join-Path $TauriDir "target\release\bundle\msi"

    $Found = @()
    if (Test-Path $NsisDir) {
        $Found += Get-ChildItem -Path $NsisDir -Filter "*.exe" -File | Select-Object -ExpandProperty FullName
    }
    if (Test-Path $MsiDir) {
        $Found += Get-ChildItem -Path $MsiDir -Filter "*.msi" -File | Select-Object -ExpandProperty FullName
    }

    if ($Found.Count -eq 0) {
        Write-Error "Не найдены собранные установщики в target\release\bundle\{nsis,msi}. Сначала выполните npm.cmd run build."
        exit 1
    }
    $Files = $Found
}

Write-Host "Подписываем артефакты релиза ключом $KeyPath..." -ForegroundColor Cyan

Push-Location $TauriDir
try {
    $ArgsList = @("run", "--release", "--bin", "sign_release", "--", "sign", $KeyPath) + $Files
    & cargo @ArgsList
    if ($LASTEXITCODE -ne 0) {
        exit $LASTEXITCODE
    }
} finally {
    Pop-Location
}

Write-Host "`nГотово! Загрузите в GitHub Release сами установщики И их файлы .sig (+ SHA256SUMS.txt и SHA256SUMS.txt.sig)." -ForegroundColor Green

<#
.SYNOPSIS
    构建 Sanctuary Core Windows 统一安装程序（支持 x86_64 与 aarch64）。
.PARAMETER Arch
    目标架构：all（默认，同时构建 x86_64 与 aarch64）、x86_64、aarch64。
.PARAMETER Version
    版本号（默认从 Cargo.toml 自动读取）。
#>
param(
    [ValidateSet("all", "x86_64", "aarch64")]
    [string]$Arch = "all",
    [string]$Version = ""
)

$ErrorActionPreference = "Stop"

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$RepoRoot = Resolve-Path (Join-Path $ScriptDir "..\..")
$InstallerDir = Join-Path $ScriptDir "sanctuary-installer"

if ([string]::IsNullOrWhiteSpace($Version)) {
    $cargoToml = Get-Content (Join-Path $RepoRoot "Cargo.toml") -Raw
    if ($cargoToml -match 'version\s*=\s*"([^"]+)"') {
        $Version = $Matches[1]
    } else {
        $Version = "2.0.0-alpha.2"
    }
}

$Targets = @()
switch ($Arch) {
    "all"     { $Targets = @(@{ Name = "x86_64"; Triple = "x86_64-pc-windows-msvc" }, @{ Name = "aarch64"; Triple = "aarch64-pc-windows-msvc" }) }
    "x86_64"  { $Targets = @(@{ Name = "x86_64"; Triple = "x86_64-pc-windows-msvc" }) }
    "aarch64" { $Targets = @(@{ Name = "aarch64"; Triple = "aarch64-pc-windows-msvc" }) }
}

$OutDir = Join-Path $RepoRoot "dist\windows"
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

foreach ($t in $Targets) {
    $name = $t.Name
    $triple = $t.Triple
    Write-Host "[$name] 1/2 编译 sanctuary-core ($triple)..." -ForegroundColor Cyan
    Push-Location $RepoRoot
    try {
        cargo build --release --target $triple
        if ($LASTEXITCODE -ne 0) { throw "编译 sanctuary-core ($triple) 失败" }
    } finally {
        Pop-Location
    }

    $coreBin = Join-Path $RepoRoot "target\$triple\release\sanctuary-core.exe"
    if (-not (Test-Path $coreBin)) {
        throw "未找到编译产物: $coreBin"
    }

    Write-Host "[$name] 2/2 编译内嵌载荷的 sanctuary-installer ($triple)..." -ForegroundColor Cyan
    $env:SANCTUARY_CORE_BIN = $coreBin
    Push-Location $InstallerDir
    try {
        cargo build --release --target $triple
        if ($LASTEXITCODE -ne 0) { throw "编译 sanctuary-installer ($triple) 失败" }
    } finally {
        Pop-Location
        Remove-Item Env:SANCTUARY_CORE_BIN -ErrorAction SilentlyContinue
    }

    $instBin = Join-Path $InstallerDir "target\$triple\release\sanctuary-installer.exe"
    $destExe = Join-Path $OutDir "Sanctuary-Core-$Version-windows-$name-setup.exe"
    Copy-Item -Force $instBin $destExe
    Write-Host "[$name] 构建完成: $destExe" -ForegroundColor Green
}

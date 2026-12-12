# Primatha (prmth) installer for Windows PowerShell
# Usage: irm https://raw.githubusercontent.com/primathaa/PRIMATHA-CLI/main/install.ps1 | iex
$ErrorActionPreference = "Stop"

$Repo = if ($env:PRMTH_REPO) { $env:PRMTH_REPO } else { "primathaa/PRIMATHA-CLI" }
$Version = if ($env:PRMTH_VERSION) { $env:PRMTH_VERSION } else { "latest" }
$InstallDir = if ($env:PRMTH_INSTALL_DIR) { $env:PRMTH_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA "prmth\bin" }

$Asset = "prmth-win32-x64.zip"
$Url = if ($Version -eq "latest") {
    "https://github.com/$Repo/releases/latest/download/$Asset"
} else {
    "https://github.com/$Repo/releases/download/$Version/$Asset"
}

$TmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("prmth-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $TmpDir -Force | Out-Null

try {
    Write-Host "Installing prmth for Windows (x64)..." -ForegroundColor Magenta
    $ZipPath = Join-Path $TmpDir $Asset
    Invoke-WebRequest -Uri $Url -OutFile $ZipPath -UseBasicParsing
    Expand-Archive -Path $ZipPath -DestinationPath $TmpDir -Force

    New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
    $BinSrc = if (Test-Path (Join-Path $TmpDir "prmth.exe")) {
        Join-Path $TmpDir "prmth.exe"
    } else {
        Join-Path $TmpDir "primatha.exe"
    }

    Copy-Item -Path $BinSrc -Destination (Join-Path $InstallDir "prmth.exe") -Force
    Copy-Item -Path $BinSrc -Destination (Join-Path $InstallDir "primatha.exe") -Force

    $SkillsSrc = Join-Path $TmpDir "skills"
    if (Test-Path $SkillsSrc) {
        $PrimathaHome = if ($env:PRIMATHA_HOME) { $env:PRIMATHA_HOME } else { Join-Path $env:USERPROFILE ".primatha" }
        $SkillsDst = Join-Path $PrimathaHome "skills"
        New-Item -ItemType Directory -Path $SkillsDst -Force | Out-Null
        Copy-Item -Path (Join-Path $SkillsSrc "*") -Destination $SkillsDst -Recurse -Force
    }

    $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
    if (-not $UserPath -or ($UserPath -notlike "*$InstallDir*")) {
        [Environment]::SetEnvironmentVariable("Path", "$InstallDir;$UserPath", "User")
        Write-Host "Added $InstallDir to your User PATH. Restart your terminal to use `prmth`." -ForegroundColor Yellow
    }

    Write-Host "Installed prmth & primatha to $InstallDir" -ForegroundColor Green
    Write-Host "Run: prmth --help"
} finally {
    Remove-Item -Path $TmpDir -Recurse -Force -ErrorAction SilentlyContinue
}

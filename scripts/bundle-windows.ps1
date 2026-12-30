param(
    [switch]$Install
)

$ErrorActionPreference = "Stop"

$RootDir = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Set-Location $RootDir

cargo build --release

$Arch = if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { "arm64" } else { "x64" }
$StageRoot = Join-Path $RootDir "target\release\bundle-windows"
$StageDir = Join-Path $StageRoot "Termite"
$ZipPath = Join-Path $RootDir "target\release\termite-windows-$Arch.zip"

if (Test-Path $StageRoot) {
    Remove-Item -Recurse -Force $StageRoot
}
New-Item -ItemType Directory -Force -Path $StageDir | Out-Null

Copy-Item (Join-Path $RootDir "target\release\termite.exe") (Join-Path $StageDir "termite.exe")
Copy-Item (Join-Path $RootDir "README.md") (Join-Path $StageDir "README.md")
Copy-Item (Join-Path $RootDir "assets\Termite.ico") (Join-Path $StageDir "Termite.ico")

$InstallScript = @'
$ErrorActionPreference = "Stop"
$SrcDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$DestDir = Join-Path $env:LOCALAPPDATA "Programs\Termite"

New-Item -ItemType Directory -Force -Path $DestDir | Out-Null
Copy-Item -Force (Join-Path $SrcDir "termite.exe") (Join-Path $DestDir "termite.exe")
Copy-Item -Force (Join-Path $SrcDir "Termite.ico") (Join-Path $DestDir "Termite.ico")

$StartMenuDir = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"
$ShortcutPath = Join-Path $StartMenuDir "Termite.lnk"
$WshShell = New-Object -ComObject WScript.Shell
$Shortcut = $WshShell.CreateShortcut($ShortcutPath)
$Shortcut.TargetPath = Join-Path $DestDir "termite.exe"
$Shortcut.WorkingDirectory = $env:USERPROFILE
$Shortcut.IconLocation = (Join-Path $DestDir "Termite.ico")
$Shortcut.Description = "Termite GPU-accelerated terminal"
$Shortcut.Save()

Write-Host "Installed Termite to $DestDir"
Write-Host "Start Menu shortcut created at $ShortcutPath"
'@

Set-Content -Path (Join-Path $StageDir "install.ps1") -Value $InstallScript -Encoding UTF8

if (Test-Path $ZipPath) {
    Remove-Item -Force $ZipPath
}
Compress-Archive -Path $StageDir -DestinationPath $ZipPath -CompressionLevel Optimal
Write-Host "Packaged zip: $ZipPath"

if ($Install) {
    & (Join-Path $StageDir "install.ps1")
}

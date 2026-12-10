# Install Kit for the current Windows user and add it to the Start menu.
[CmdletBinding()]
param(
    [ValidateSet('release', 'debug')]
    [string]$Configuration = 'release'
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$cargoArgs = @('build', '--locked', '-p', 'kit-app', '--bin', 'kit')
if ($Configuration -eq 'release') { $cargoArgs += '--release' }

Push-Location -LiteralPath $root
try {
    & cargo @cargoArgs
    if ($LASTEXITCODE -ne 0) { throw 'Bouwen van Kit is mislukt.' }
    $metadata = & cargo metadata --format-version 1 --no-deps --locked
    if ($LASTEXITCODE -ne 0) { throw 'De Cargo-uitvoermap kon niet worden bepaald.' }
    $target = ($metadata | ConvertFrom-Json).target_directory
    $binary = Join-Path $target "$Configuration\kit.exe"
    $directory = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Programs\Kit'
    [IO.Directory]::CreateDirectory($directory) | Out-Null
    $installed = Join-Path $directory 'kit.exe'
    Copy-Item -LiteralPath $binary -Destination $installed -Force

    $programs = [Environment]::GetFolderPath('Programs')
    $shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut((Join-Path $programs 'Kit.lnk'))
    $shortcut.TargetPath = $installed
    $shortcut.WorkingDirectory = $directory
    $shortcut.IconLocation = "$installed,0"
    $shortcut.Save()
    Write-Output "Kit staat in het Startmenu en in $installed"
} finally {
    Pop-Location
}

# Assemble a Windows x64 candidate without distributing third-party engines.
# This script only builds locally; it does not install or upload anything.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$ThirdPartyNotices,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [Parameter(Mandatory)][string]$TargetDirectory
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = (Get-Item -LiteralPath (Split-Path -Parent $PSScriptRoot)).FullName
$output = [IO.Path]::GetFullPath($OutputDirectory)
if (Test-Path -LiteralPath $output) { throw 'Output must not already exist.' }
$notices = Get-Item -LiteralPath $ThirdPartyNotices
if ($notices.PSIsContainer -or $notices.Length -eq 0 -or
    ($notices.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
    throw 'Provide the reviewed notices for the actual application dependencies.'
}
$target = (Get-Item -LiteralPath $TargetDirectory).FullName
$oldTarget = $env:CARGO_TARGET_DIR
$env:CARGO_TARGET_DIR = $target
$names = @('Inter-OFL.txt', 'Third-Party-Notices.txt', 'windows-components.md')
$triple = 'x86_64-pc-windows-msvc'
$release = Join-Path $target "$triple\release"
$cli = Join-Path $root 'node_modules\.bin\tauri.cmd'
$manifest = Join-Path $root 'src-tauri\Cargo.toml'
$version = (Get-Content -Raw -LiteralPath (Join-Path $root 'src-tauri\tauri.conf.json') | ConvertFrom-Json).version
$resources = Join-Path $root 'src-tauri\resources'
$config = Join-Path $target ('flow-external-'+[guid]::NewGuid().ToString('N')+'.json')
$verify = Join-Path $PSScriptRoot 'assert-release-binaries.ps1'
Push-Location -LiteralPath $root
try {
    & $verify -ManifestPath $manifest
    $dir = New-Item -ItemType Directory -Path $resources -Force
    if ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Unexpected resource link.' }
    Copy-Item -LiteralPath 'src\assets\fonts\OFL.txt' -Destination (Join-Path $resources $names[0])
    Copy-Item -LiteralPath $notices.FullName -Destination (Join-Path $resources $names[1])
    Copy-Item -LiteralPath 'docs\windows-components.md' -Destination (Join-Path $resources $names[2])
    @{
        bundle = @{
            active = $true
            targets = @('nsis')
            useLocalToolsDir = $true
            resources = @($names | ForEach-Object { "resources/$_" })
            windows = @{ webviewInstallMode = @{ type = 'skip' } }
        }
    } | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $config -Encoding utf8NoBOM
    & $cli build --ci --target $triple --config $config --no-sign --no-bundle --features windows-external-engines -- --locked
    if ($LASTEXITCODE -ne 0) { throw 'Windows protected build failed.' }
    $app = Join-Path $release 'potok.exe'
    $before = (Get-FileHash -LiteralPath $app -Algorithm SHA256).Hash
    & $cli bundle --ci --target $triple --bundles nsis --config $config --no-sign --no-binary-patching
    if ($LASTEXITCODE -ne 0) { throw 'Windows NSIS bundle failed.' }
    $script = Join-Path $release 'nsis\x64\installer.nsi'
    & $verify -InstallerScript $script -ApplicationPath $app -ResourceDirectory $resources -ResourceNames $names
    foreach ($symbol in 'WEBVIEW2BOOTSTRAPPERPATH', 'WEBVIEW2INSTALLERPATH') {
        $defines = @(Select-String -LiteralPath $script -Pattern ('^\s*!define\s+' + $symbol + '\b'))
        if ($defines.Count -ne 1 -or $defines[0].Line -notmatch ('^\s*!define\s+' + $symbol + '\s+""\s*$')) {
            throw 'Unexpected embedded Microsoft WebView package.'
        }
    }
    if ((Get-FileHash -LiteralPath $app -Algorithm SHA256).Hash -cne $before) {
        throw 'Packaging changed the checked app executable.'
    }
    $match = @(Get-ChildItem -LiteralPath (Join-Path $release 'bundle\nsis') -File -Filter "Flow_${version}_x64-setup.exe")
    if ($match.Count -ne 1) { throw 'Expected exactly one matching Windows x64 installer.' }
    $out = New-Item -ItemType Directory -Path $output
    Copy-Item -LiteralPath $match[0].FullName -Destination $out.FullName
    $copy = Join-Path $out.FullName $match[0].Name
    $hash = (Get-FileHash -LiteralPath $copy -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($hash -cne (Get-FileHash -LiteralPath $match[0].FullName -Algorithm SHA256).Hash.ToLowerInvariant()) {
        throw 'Output checksum mismatch.'
    }
    "$hash  $($match[0].Name)" | Set-Content -LiteralPath (Join-Path $out.FullName 'SHA256SUMS.txt') -Encoding Ascii
    Write-Output $out.FullName
} finally {
    $env:CARGO_TARGET_DIR = $oldTarget
    Pop-Location
}

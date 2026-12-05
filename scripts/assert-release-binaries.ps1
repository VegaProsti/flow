# Fail closed if Cargo or the generated NSIS script includes unapproved payloads.
[CmdletBinding(DefaultParameterSetName='Cargo')]
param(
    [Parameter(Mandatory,ParameterSetName='Cargo')][string]$ManifestPath,
    [Parameter(Mandatory,ParameterSetName='Nsis')][string]$InstallerScript,
    [Parameter(Mandatory,ParameterSetName='Nsis')][string]$ApplicationPath,
    [Parameter(Mandatory,ParameterSetName='Nsis')][string]$ResourceDirectory,
    [Parameter(ParameterSetName='Nsis')][string[]]$ResourceNames
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ($PSCmdlet.ParameterSetName -eq 'Cargo') {
    $expectedManifest = (Get-Item -LiteralPath $ManifestPath).FullName
    $raw = & cargo metadata --format-version 1 --no-deps --locked --manifest-path $expectedManifest
    if ($LASTEXITCODE -ne 0) { throw 'Cannot obtain locked Cargo binary metadata.' }
    $metadata = $raw | ConvertFrom-Json
    $packages = @($metadata.packages | Where-Object { [IO.Path]::GetFullPath($_.manifest_path) -ieq $expectedManifest })
    if ($packages.Count -ne 1) { throw 'Cannot identify the exact Flow Cargo package.' }
    $binaries = @($packages[0].targets | Where-Object { $_.kind -contains 'bin' } | ForEach-Object { $_.name })
    if ($binaries.Count -ne 1 -or $binaries[0] -cne 'potok') {
        throw "Unexpected production Cargo binaries: $($binaries -join ', '). Expected only potok."
    }
    return
}
$app = (Get-Item -LiteralPath $ApplicationPath).FullName
if ([IO.Path]::GetFileName($app) -ine 'potok.exe') { throw 'Expected the signed or private-QA potok.exe input.' }
$resources = @{}
$listedResources = if ($ResourceNames) {
    foreach ($name in $ResourceNames) {
        if ($name -notmatch '^[A-Za-z0-9._-]+$') { throw 'Invalid resource basename.' }
        Get-Item -LiteralPath (Join-Path $ResourceDirectory $name)
    }
} else { Get-ChildItem -LiteralPath $ResourceDirectory -Force }
$listedResources | ForEach-Object {
    if ($_.PSIsContainer -or ($_.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Only reviewed, ordinary root resource files are allowed.'
    }
    $resources.Add(('resources\'+$_.Name),$_.FullName)
}
$mainDefines = 0
$mainFiles = 0
foreach ($line in (Get-Content -LiteralPath $InstallerScript)) {
    if ($line -match '^\s*!define\s+MAINBINARYSRCPATH\b') {
        if ($line -notmatch '^\s*!define\s+MAINBINARYSRCPATH\s+"(?<source>[^"]+)"\s*$' -or
            $Matches.source -ine $app) {
            throw 'Unexpected NSIS main binary location.'
        }
        $mainDefines++
        continue
    }
    if ($line -notmatch '^\s*File(?:\s|$)') { continue }
    switch -Regex ($line.Trim()) {
        '^File "\$\{MAINBINARYSRCPATH\}"$' { $mainFiles++; break }
        # The fixed Tauri template has these conditional install-mode branches.
        '^File "/oname=\$TEMP\\MicrosoftEdgeWebview2Setup\.exe" "\$\{WEBVIEW2BOOTSTRAPPERPATH\}"$' { break }
        '^File "/oname=\$TEMP\\MicrosoftEdgeWebView2RuntimeInstaller\.exe" "\$\{WEBVIEW2INSTALLERPATH\}"$' { break }
        '^File /a "/oname=(?<destination>[^"]+)" "(?<source>[^"]+)"$' {
            $to = $Matches.destination; $from = $Matches.source
            if (!$resources.ContainsKey($to) -or $resources[$to] -ine $from) {
                throw "Unexpected NSIS payload destination: $to"
            }
            $resources.Remove($to)
            break
        }
        default { throw 'Unrecognized NSIS File directive. Review the generated template before publishing.' }
    }
}
if ($mainDefines -ne 1 -or $mainFiles -ne 1 -or $resources.Count -ne 0) {
    throw 'NSIS output failed to include exactly the approved application and resources.'
}

param([switch]$Verify, [switch]$Routes)

$ErrorActionPreference = 'Stop'
Push-Location -LiteralPath $PSScriptRoot
try {
    $previousCargoCache = $env:CARGO_HOME
    $previousTemp = $env:TEMP
    $previousTmp = $env:TMP
    $tempDirectory = Join-Path $PSScriptRoot '.runtime/tmp'
    New-Item -ItemType Directory -Path $tempDirectory -Force | Out-Null
    $env:TEMP = $tempDirectory
    $env:TMP = $tempDirectory
    if (!$env:CARGO_HOME) {
        $env:CARGO_HOME = Join-Path $PSScriptRoot '.runtime/cargo'
    }
    $appArgs = @()
    if ($Routes) { $appArgs += 'route:list' }
    elseif ($Verify) { $appArgs += '--verify' }
    & cargo run --locked --manifest-path machine/Cargo.toml -- @appArgs
    $result = $LASTEXITCODE
} finally {
    $env:CARGO_HOME = $previousCargoCache
    $env:TEMP = $previousTemp
    $env:TMP = $previousTmp
    Pop-Location
}
exit $result



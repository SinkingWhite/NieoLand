param(
    [ValidateSet('Normal','Loading','Low','Exhausted','Error','Stale','Missing','ResetSoon','LongText','Native')]
    [string]$Scenario = 'Normal',
    [ValidateRange(0,100)][double]$Percent = 64,
    [ValidateRange(1,120)][int]$ValidMinutes = 30,
    [switch]$Demo,
    [ValidateRange(1,60)][int]$IntervalSeconds = 4,
    [string]$DataDirectory = $(if ($env:NIEOLAND_DATA_DIR) { $env:NIEOLAND_DATA_DIR } else { Join-Path $PSScriptRoot '../target/debug/data' })
)

$ErrorActionPreference = 'Stop'
$simulationDirectory = [IO.Path]::GetFullPath($DataDirectory)
$simulationPath = Join-Path $simulationDirectory 'usage-simulation.json'
$simulationSession = [Guid]::NewGuid().ToString()

if ($Scenario -eq 'Native' -and -not $Demo) {
    if (Test-Path -LiteralPath $simulationPath) { Remove-Item -LiteralPath $simulationPath -Force }
    Write-Output 'Usage simulation stopped. Real account queries resume when the Usage page is open.'
    return
}

[IO.Directory]::CreateDirectory($simulationDirectory) | Out-Null

function Write-UsageSimulation([string]$Mode) {
    $names = @{
        Normal='normal'; Loading='loading'; Low='low'; Exhausted='exhausted'
        Error='error'; Stale='stale'; Missing='missing'; ResetSoon='reset_soon'; LongText='long_text'
    }
    $sample = [ordered]@{
        version = 1
        session = $simulationSession
        scenario = $names[$Mode]
        percent = $Percent
        captured_at = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
        expires_at = [DateTimeOffset]::UtcNow.AddMinutes($ValidMinutes).ToUnixTimeSeconds()
    }
    $temporaryPath = $simulationPath + '.' + $simulationSession + '.tmp'
    try {
        [IO.File]::WriteAllText($temporaryPath, ($sample | ConvertTo-Json), [Text.UTF8Encoding]::new($false))
        if (Test-Path -LiteralPath $simulationPath) {
            [IO.File]::Replace($temporaryPath, $simulationPath, [NullString]::Value)
        } else {
            [IO.File]::Move($temporaryPath, $simulationPath)
        }
    } finally {
        if (Test-Path -LiteralPath $temporaryPath) { Remove-Item -LiteralPath $temporaryPath -Force }
    }
    Write-Output ('Usage scenario: {0}; valid for {1} minutes. Open the Usage page; no restart needed.' -f $Mode, $ValidMinutes)
}

if (-not $Demo) {
    Write-UsageSimulation $Scenario
    Write-Output 'Only UI fixtures are active. Credentials, saved settings and account balances are unchanged.'
    Write-Output 'Use -Scenario Native to stop. The mock also expires automatically.'
    return
}

try {
    foreach ($mode in @('Loading','Normal','Low','Exhausted','Error','Stale','Missing','ResetSoon','LongText','Normal')) {
        Write-UsageSimulation $mode
        Start-Sleep -Seconds $IntervalSeconds
    }
} finally {
    if (Test-Path -LiteralPath $simulationPath) {
        $current = Get-Content -LiteralPath $simulationPath -Raw | ConvertFrom-Json
        if ($current.session -eq $simulationSession) { Remove-Item -LiteralPath $simulationPath -Force }
    }
    Write-Output 'Demo finished; this simulation session was removed.'
}

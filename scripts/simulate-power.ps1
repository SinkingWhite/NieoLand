param(
    [ValidateSet('Charging','Discharging','PluggedIn','Full','NoBattery','Native')]
    [string]$State = 'Charging',
    [ValidateRange(0,100)][int]$Percent = 48,
    [switch]$Saver,
    [switch]$Demo,
    [ValidateRange(1,30)][int]$IntervalSeconds = 2,
    [ValidateRange(1,120)][int]$ValidMinutes = 30,
    [string]$DataDirectory = $(if ($env:NIEOLAND_DATA_DIR) { $env:NIEOLAND_DATA_DIR } else { Join-Path $PSScriptRoot '../target/debug/data' })
)

$ErrorActionPreference = 'Stop'
$simulationDirectory = [IO.Path]::GetFullPath($DataDirectory)
$simulationPath = Join-Path $simulationDirectory 'power-simulation.json'
$simulationSession = [Guid]::NewGuid().ToString()

if ($State -eq 'Native' -and -not $Demo) {
    if (Test-Path -LiteralPath $simulationPath) { Remove-Item -LiteralPath $simulationPath -Force }
    Write-Output 'Restored native Windows power status.'
    return
}

[IO.Directory]::CreateDirectory($simulationDirectory) | Out-Null

function Write-PowerSimulation([string]$Mode, [int]$Level) {
    $present = $Mode -ne 'NoBattery'
    $online = $Mode -ne 'Discharging'
    $sample = [ordered]@{
        session = $simulationSession
        expires_at = [DateTimeOffset]::UtcNow.AddMinutes($ValidMinutes).ToUnixTimeSeconds()
        present = $present
        percent = $(if ($present) { if ($Mode -eq 'Full') { 100 } else { $Level } } else { $null })
        online = $online
        charging = $Mode -eq 'Charging'
        saver = [bool]$Saver
    }
    $temporaryPath = $simulationPath + '.' + $simulationSession + '.tmp'
    [IO.File]::WriteAllText($temporaryPath, ($sample | ConvertTo-Json), [Text.UTF8Encoding]::new($false))
    if (Test-Path -LiteralPath $simulationPath) {
        [IO.File]::Replace($temporaryPath, $simulationPath, [NullString]::Value)
    } else {
        [IO.File]::Move($temporaryPath, $simulationPath)
    }
    Write-Output ('Simulated {0}: {1}% (expires in {2} minutes)' -f $Mode, $sample.percent, $ValidMinutes)
}

if (-not $Demo) {
    Write-PowerSimulation $State $Percent
    Write-Output 'Use -State Native to stop simulation. Windows power settings are unchanged.'
    return
}

try {
    foreach ($level in @(10,25,48,70,90,99)) {
        Write-PowerSimulation 'Charging' $level
        Start-Sleep -Seconds $IntervalSeconds
    }
    foreach ($mode in @('Full','PluggedIn','Discharging','NoBattery')) {
        Write-PowerSimulation $mode 80
        Start-Sleep -Seconds $IntervalSeconds
    }
} finally {
    if (Test-Path -LiteralPath $simulationPath) {
        $current = Get-Content -LiteralPath $simulationPath -Raw | ConvertFrom-Json
        if ($current.session -eq $simulationSession) { Remove-Item -LiteralPath $simulationPath -Force }
    }
    Write-Output 'Demo finished; restored native power status.'
}

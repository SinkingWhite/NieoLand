param(
    [Parameter(Mandatory = $true)][string]$InstallDirectory,
    [switch]$PurgeData
)

$ErrorActionPreference = 'Stop'
$installationRoot = [IO.Path]::GetFullPath($InstallDirectory).TrimEnd('\')
$installedExecutable = Join-Path $installationRoot 'nieoland.exe'
if (-not [IO.File]::Exists($installedExecutable)) { throw 'NieoLand installation not found.' }

# Stop only this installation, including its same-executable background workers.
$ownedProcesses = @(Get-CimInstance Win32_Process -Filter "Name = 'nieoland.exe'" | Where-Object {
    $_.ExecutablePath -and [IO.Path]::GetFullPath($_.ExecutablePath) -eq $installedExecutable
})
foreach ($owned in $ownedProcesses) {
    $process = Get-Process -Id $owned.ProcessId -ErrorAction SilentlyContinue
    if ($null -ne $process) {
        if ($process.CloseMainWindow()) { [void]$process.WaitForExit(3000) }
        if (-not $process.HasExited) { $process.Kill(); $process.WaitForExit() }
    }
}

$startupKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$startupItem = Get-Item -LiteralPath $startupKey -ErrorAction SilentlyContinue
if ($null -ne $startupItem) {
    $startupCommand = $startupItem.GetValue('NieoLand')
    $escapedExecutable = [regex]::Escape($installedExecutable)
    if ($startupCommand -and $startupCommand -match ('^(?:"' + $escapedExecutable + '"|' + $escapedExecutable + ')(?:\s|$)')) {
        Remove-ItemProperty -LiteralPath $startupKey -Name NieoLand
    }
}

if ($PurgeData) {
    $ownedDataRoot = [IO.Path]::GetFullPath((Join-Path $installationRoot 'data'))
    if ((Split-Path -Parent $ownedDataRoot) -ne $installationRoot -or (Split-Path -Leaf $ownedDataRoot) -ne 'data') {
        throw 'Invalid installation data path.'
    }
    function Remove-OwnedData([string]$Path) {
        $resolvedDataPath = [IO.Path]::GetFullPath($Path)
        if ($resolvedDataPath -ne $ownedDataRoot -and -not $resolvedDataPath.StartsWith($ownedDataRoot + '\', [StringComparison]::OrdinalIgnoreCase)) {
            throw 'Refusing to remove data outside this installation.'
        }
        $item = Get-Item -LiteralPath $resolvedDataPath -Force -ErrorAction SilentlyContinue
        if ($null -eq $item) { return }
        if ($item.PSIsContainer) {
            # Treat junctions/symlinks as leaves; never enumerate their targets.
            if (-not ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
                foreach ($child in Get-ChildItem -LiteralPath $resolvedDataPath -Force) {
                    Remove-OwnedData $child.FullName
                }
            }
            [IO.Directory]::Delete($resolvedDataPath, $false)
        } else {
            [IO.File]::Delete($resolvedDataPath)
        }
    }
    Remove-OwnedData $ownedDataRoot
}

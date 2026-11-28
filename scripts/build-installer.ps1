param(
    [string]$IsccPath,
    [switch]$SkipBuild
)

$ErrorActionPreference = 'Stop'
$repositoryRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
Push-Location $repositoryRoot
try {
    if (-not $IsccPath) {
        $compilerCommand = Get-Command ISCC.exe -ErrorAction SilentlyContinue
        $compilerCandidates = @(
            $(if ($compilerCommand) { $compilerCommand.Source }),
            (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6/ISCC.exe'),
            (Join-Path $env:LOCALAPPDATA 'Programs/Inno Setup 6/ISCC.exe'),
            (Join-Path $repositoryRoot 'verification/tools/InnoSetup/ISCC.exe')
        )
        $IsccPath = $compilerCandidates | Where-Object { $_ -and (Test-Path -LiteralPath $_ -PathType Leaf) } | Select-Object -First 1
    }
    if (-not $IsccPath) { throw 'Install Inno Setup 6, or provide -IsccPath.' }
    if (-not $SkipBuild) {
        & (Join-Path $PSScriptRoot 'build-release.ps1')
    }
    $manifest = Get-Content -LiteralPath Cargo.toml -Raw
    $versionMatch = [regex]::Match($manifest, '(?m)^version\s*=\s*"([0-9]+\.[0-9]+\.[0-9]+)"')
    if (-not $versionMatch.Success) { throw 'Application version not found.' }
    & $IsccPath ('/DAppVersion=' + $versionMatch.Groups[1].Value) 'packaging/windows/nieoland.iss'
    if ($LASTEXITCODE -ne 0) { throw 'Installer compilation failed.' }
} finally {
    Pop-Location
}

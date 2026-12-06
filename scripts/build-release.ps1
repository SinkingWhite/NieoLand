param([switch]$Offline)

$ErrorActionPreference = 'Stop'
$repositoryRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$previousEncodedFlags = $env:CARGO_ENCODED_RUSTFLAGS
$previousNativeFlags = $env:AWS_LC_SYS_CFLAGS
$previousShellFlags = $env:CC_SHELL_ESCAPED_FLAGS

Push-Location $repositoryRoot
try {
    if ($previousEncodedFlags) {
        $flags = @($previousEncodedFlags.Split([char]31))
    } elseif ($env:RUSTFLAGS) {
        $flags = @([regex]::Split($env:RUSTFLAGS.Trim(), '\s+'))
    } else {
        # Preserve the configured Windows static CRT and native link options.
        $configuration = Get-Content -LiteralPath '.cargo/config.toml' -Raw
        $flagMatch = [regex]::Match($configuration, '(?m)^rustflags\s*=\s*(\[[^\r\n]+\])\s*$')
        if (-not $flagMatch.Success) { throw 'Windows Rust linker options not found.' }
        $flags = @($flagMatch.Groups[1].Value | ConvertFrom-Json)
    }

    $profileRoot = [Environment]::GetFolderPath('UserProfile')
    $cargoRoot = if ($env:CARGO_HOME) { [IO.Path]::GetFullPath($env:CARGO_HOME) } else { Join-Path $profileRoot '.cargo' }
    $toolchainRoot = if ($env:RUSTUP_HOME) { [IO.Path]::GetFullPath($env:RUSTUP_HOME) } else { Join-Path $profileRoot '.rustup' }
    $mappings = @(
        @($profileRoot, '/build/user'),
        @($cargoRoot, '/build/cargo'),
        @($toolchainRoot, '/build/rustup'),
        @($repositoryRoot, '/src/nieoland')
    )
    foreach ($mapping in $mappings) {
        foreach ($prefix in @($mapping[0], $mapping[0].Replace('\', '/')) | Select-Object -Unique) {
            $flags += '--remap-path-prefix=' + $prefix + '=' + $mapping[1]
        }
    }
    $env:CARGO_ENCODED_RUSTFLAGS = [string]::Join([char]31, $flags)
    # Rust remapping does not reach AWS-LC's C __FILE__/wide-file literals.
    $nativeFlags = if ($previousNativeFlags) { $previousNativeFlags } else { $env:CFLAGS }
    $nativeCompiler = @($env:AWS_LC_SYS_CC, $env:CC) | Where-Object { $_ } | Select-Object -First 1
    $useClang = $nativeCompiler -match 'clang'
    if (-not $useClang) {
        $nativeFlags += ' /experimental:deterministic'
    }
    foreach ($mapping in $mappings) {
        $nativePrefix = $mapping[0].Replace('\', '/')
        $pathMap = if ($useClang) {
            '-ffile-prefix-map=' + $nativePrefix + '=' + $mapping[1]
        } else {
            '/pathmap:' + $nativePrefix + '=' + $mapping[1]
        }
        if ($pathMap.Contains(' ')) {
            $env:CC_SHELL_ESCAPED_FLAGS = '1'
            $pathMap = '"' + $pathMap + '"'
        }
        $nativeFlags += ' ' + $pathMap
    }
    $env:AWS_LC_SYS_CFLAGS = $nativeFlags.Trim()
    $buildArguments = @('build', '--release', '--locked')
    if ($Offline) { $buildArguments += '--offline' }
    & cargo @buildArguments
    if ($LASTEXITCODE -ne 0) { throw 'Release build failed.' }

    $executable = Join-Path $repositoryRoot 'target/release/nieoland.exe'
    $bytes = [IO.File]::ReadAllBytes($executable)
    $utf8 = [Text.Encoding]::UTF8.GetString($bytes)
    $utf16 = [Text.Encoding]::Unicode.GetString($bytes)
    foreach ($prefix in @($profileRoot, $cargoRoot, $toolchainRoot, $repositoryRoot)) {
        foreach ($variant in @($prefix, $prefix.Replace('\', '/')) | Select-Object -Unique) {
            if ($utf8.IndexOf($variant, [StringComparison]::OrdinalIgnoreCase) -ge 0 -or
                $utf16.IndexOf($variant, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
                throw 'Release still contains a local developer path.'
            }
        }
    }
    foreach ($marker in @('usage-simulation.json', 'power-simulation.json', 'NIEOLAND_ACTIVITY_DEMO', '--legacy-resident')) {
        if ($utf8.Contains($marker) -or $utf16.Contains($marker)) { throw 'Development-only entry found in release.' }
    }
    Write-Output 'Release verified: no local developer paths or development-only entries.'
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $previousEncodedFlags
    $env:AWS_LC_SYS_CFLAGS = $previousNativeFlags
    $env:CC_SHELL_ESCAPED_FLAGS = $previousShellFlags
    Pop-Location
}
